//! Block structure parsing (first phase).
//!
//! The algorithm follows the CommonMark reference implementations: each line
//! is matched against the open blocks, then new block starts are tried, and
//! the rest of the line is added to the innermost block that accepts text.
//! Inline content is parsed in a second phase, once every link reference
//! definition is known.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::{Index, IndexMut, Range};

use crate::ast::{self, Alignment, Block, Inline};
use crate::inline::{self, FootnoteDef, FootnoteDefs, LinkDef, RefMap};
use crate::slug::HeadingIds;
use crate::text::{is_space_or_tab, unescape};
use crate::Options;

const CODE_INDENT: usize = 4;

/// Maximum nesting of container blocks. Deeper block quotes and list items
/// are parsed as text, which keeps recursion bounded on hostile input.
pub(crate) const MAX_BLOCK_DEPTH: u16 = 100;

/// Maximum number of empty cells added to complete short table rows, to
/// avoid output amplification. Further rows end the table.
const MAX_AUTOCOMPLETED_CELLS: usize = 1 << 16;
const NONE: usize = usize::MAX;

/// Bypasses the block arena for a short line that cannot start a block.
pub(crate) fn parse_short_paragraph<'a>(src: &'a str, opts: &Options) -> Option<ast::Document<'a>> {
    if src.len() > 128
        || !src.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        || src.bytes().any(|b| matches!(b, 0 | b'\r' | b'\n'))
    {
        return None;
    }
    let text = src.trim_end_matches([' ', '\t']);
    let (children, attrs) = inline::parse_block_with_preview(
        src,
        text,
        &RefMap::default(),
        opts,
        &mut inline::Scratch::default(),
        false,
    );
    let mut doc = ast::Document {
        children: vec![Block::Paragraph(ast::Paragraph { attrs, children })],
        ..ast::Document::default()
    };
    if opts.html && src.contains('<') {
        crate::html_tree::transform(&mut doc);
    }
    Some(doc)
}

/// Returns `sub` as a slice of `src` when it points into `src`.
#[inline]
pub(crate) fn reborrow<'a>(src: &'a str, sub: &str) -> Option<&'a str> {
    let start = (sub.as_ptr() as usize).wrapping_sub(src.as_ptr() as usize);
    if start <= src.len() && sub.len() <= src.len() - start {
        src.get(start..start + sub.len())
    } else {
        None
    }
}

/// Borrows `sub` from `src` when possible, copies it otherwise.
#[inline]
pub(crate) fn to_cow<'a>(src: &'a str, sub: &str) -> Cow<'a, str> {
    match reborrow(src, sub) {
        Some(s) => Cow::Borrowed(s),
        None => Cow::Owned(sub.to_owned()),
    }
}

/// Re-borrows a `Cow` computed from a slice of `src` (or from a temporary).
#[inline]
pub(crate) fn lift<'a>(src: &'a str, c: Cow<'_, str>) -> Cow<'a, str> {
    match c {
        Cow::Borrowed(s) => to_cow(src, s),
        Cow::Owned(s) => Cow::Owned(s),
    }
}

/// The accumulated text of a block. Lines that are contiguous in the source
/// are kept as a single borrowed range; anything else switches to an owned
/// buffer.
#[derive(Debug, Clone, Default)]
struct Content {
    start: usize,
    end: usize,
    has: bool,
    /// The last borrowed line has no `\n` in the source (end of input or
    /// `\r\n` ending); a virtual `\n` follows `end`.
    virtual_nl: bool,
    owned: Option<String>,
}

impl Content {
    /// Appends `spaces` spaces, `text` (a slice of `src`) and a line ending.
    fn push_line(&mut self, src: &str, text: &str, spaces: usize) {
        if self.owned.is_none() && spaces == 0 {
            if let Some(s) = reborrow(src, text) {
                let abs = s.as_ptr() as usize - src.as_ptr() as usize;
                if !self.has || (abs == self.end && !self.virtual_nl) {
                    if !self.has {
                        self.start = abs;
                        self.has = true;
                    }
                    let end = abs + s.len();
                    if src.as_bytes().get(end) == Some(&b'\n') {
                        self.end = end + 1;
                        self.virtual_nl = false;
                    } else {
                        self.end = end;
                        self.virtual_nl = true;
                    }
                    return;
                }
            }
        }
        let buf = self.make_owned(src);
        for _ in 0..spaces {
            buf.push(' ');
        }
        buf.push_str(text);
        buf.push('\n');
    }

    fn make_owned(&mut self, src: &str) -> &mut String {
        if self.owned.is_none() {
            let mut s = String::new();
            if self.has {
                s.push_str(&src[self.start..self.end]);
                if self.virtual_nl {
                    s.push('\n');
                }
            }
            self.has = true;
            self.virtual_nl = false;
            self.owned = Some(s);
        }
        self.owned.as_mut().unwrap()
    }

    /// The text, without the virtual final line ending if there is one.
    fn text<'s>(&'s self, src: &'s str) -> &'s str {
        match &self.owned {
            Some(s) => s,
            None if self.has => &src[self.start..self.end],
            None => "",
        }
    }

    /// Drops the first `n` bytes.
    fn consume(&mut self, n: usize) {
        match &mut self.owned {
            Some(s) => {
                s.drain(..n);
            }
            None => self.start += n,
        }
    }

    /// Keeps only the first `n` bytes; the result ends with a line ending.
    fn truncate(&mut self, n: usize) {
        match &mut self.owned {
            Some(s) => s.truncate(n),
            None => {
                self.end = self.start + n;
                self.virtual_nl = false;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ListData {
    /// The bullet character, or 0 for an ordered list.
    bullet: u8,
    start: u32,
    delimiter: u8,
    marker_offset: usize,
    padding: usize,
    tight: bool,
}

#[derive(Debug, Clone, Copy)]
struct Fence {
    fenced: bool,
    ch: u8,
    len: usize,
    offset: usize,
}

// A stream can grow and move its source buffer between snapshots. Keep byte
// ranges in the retained tree and borrow text again when building its AST.
#[derive(Debug, Clone)]
enum SourceText {
    Range(Range<usize>),
    Owned(String),
}

impl SourceText {
    fn new(src: &str, text: Cow<'_, str>) -> Self {
        if let Cow::Borrowed(s) = &text {
            if s.is_empty() {
                return Self::Range(0..0);
            }
            if let Some(s) = reborrow(src, s) {
                let start = s.as_ptr() as usize - src.as_ptr() as usize;
                return Self::Range(start..start + s.len());
            }
        }
        Self::Owned(text.into_owned())
    }

    fn get<'a>(&self, src: &'a str) -> Cow<'a, str> {
        match self {
            Self::Range(range) => Cow::Borrowed(&src[range.clone()]),
            Self::Owned(text) => Cow::Owned(text.clone()),
        }
    }
}

#[derive(Debug, Clone)]
struct SourceAttributes(Vec<(SourceText, SourceText)>);

impl SourceAttributes {
    fn new(src: &str, attrs: ast::Attributes<'_>) -> Self {
        Self(
            attrs
                .0
                .into_iter()
                .map(|attr| {
                    (
                        SourceText::new(src, attr.name),
                        SourceText::new(src, attr.value),
                    )
                })
                .collect(),
        )
    }

    fn get<'a>(&self, src: &'a str) -> ast::Attributes<'a> {
        ast::Attributes(
            self.0
                .iter()
                .map(|(name, value)| ast::Attribute {
                    name: name.get(src),
                    value: value.get(src),
                })
                .collect(),
        )
    }
}

#[derive(Debug, Clone)]
struct ComponentData {
    /// The number of colons of the opening marker.
    count: usize,
    /// The indentation of the opening marker, in columns from the start of
    /// the content of its container. Lines inside lose up to that much.
    indent: usize,
    /// The indentation removed from the last line outside a code fence;
    /// lines inside a fence lose what its opening line lost.
    shift: usize,
    name: SourceText,
    attrs: SourceAttributes,
    /// The opener started its line, so Comark sees it when matching closers.
    own_line: bool,
}

#[derive(Debug, Clone)]
struct SlotData {
    name: SourceText,
    attrs: SourceAttributes,
}

#[derive(Debug, Clone)]
enum Kind {
    Document,
    BlockQuote,
    List(ListData),
    Item(ListData),
    Paragraph,
    Heading(u8),
    ThematicBreak,
    CodeBlock(Fence),
    HtmlBlock(u8),
    Table(Box<TableHead>),
    Component(Box<ComponentData>),
    Slot(Box<SlotData>),
    /// A YAML props block of a component, ended by this exact line.
    Props(&'static str),
}

#[derive(Debug, Clone)]
struct TableHead {
    alignments: Vec<Alignment>,
    header: Content,
    autocompleted: usize,
}

#[derive(Debug, Clone)]
struct Node {
    kind: Kind,
    depth: u16,
    parent: usize,
    children: Children,
    open: bool,
    start_line: usize,
    end_line: usize,
    content: Content,
}

thread_local! {
    /// The block arena of the last document parsed on this thread, emptied,
    /// for the next one.
    static SPARE_NODES: std::cell::Cell<Vec<Node>> = const { std::cell::Cell::new(Vec::new()) };
}

/// Hashes arena indexes. They are distinct small integers, so one multiply
/// spreads them well, where SipHash showed up in streaming profiles.
#[derive(Default)]
struct IndexHasher(u64);

impl std::hash::Hasher for IndexHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn write_usize(&mut self, n: usize) {
        self.0 = (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// A map keyed by arena index.
type IndexMap<V> = HashMap<usize, V, std::hash::BuildHasherDefault<IndexHasher>>;

#[derive(Default)]
struct Arena {
    entries: Vec<Node>,
    undo: Option<ArenaUndo>,
}

struct ArenaUndo {
    len: usize,
    edited: IndexMap<Node>,
}

impl Arena {
    fn checkpoint(&mut self) {
        debug_assert!(self.undo.is_none());
        self.undo = Some(ArenaUndo {
            len: self.entries.len(),
            edited: IndexMap::default(),
        });
    }

    fn unchanged(&self, index: usize) -> bool {
        self.undo
            .as_ref()
            .is_some_and(|undo| index < undo.len && !undo.edited.contains_key(&index))
    }

    fn rollback(&mut self) {
        let undo = self.undo.take().expect("arena checkpoint");
        self.entries.truncate(undo.len);
        for (index, node) in undo.edited {
            self.entries[index] = node;
        }
    }
}

impl Index<usize> for Arena {
    type Output = Node;

    fn index(&self, index: usize) -> &Node {
        &self.entries[index]
    }
}

impl IndexMut<usize> for Arena {
    #[inline]
    fn index_mut(&mut self, index: usize) -> &mut Node {
        if self.undo.is_some() {
            self.save(index);
        }
        &mut self.entries[index]
    }
}

impl Arena {
    /// Keeps a copy of a node from before the checkpoint, the first time it
    /// is edited. Only streaming previews take checkpoints.
    #[cold]
    #[inline(never)]
    fn save(&mut self, index: usize) {
        if let Some(undo) = &mut self.undo {
            if index < undo.len {
                let node = &self.entries[index];
                undo.edited.entry(index).or_insert_with(|| node.clone());
            }
        }
    }
}

/// Most block containers have at most one child. Keep that index in the arena.
#[derive(Debug, Clone, Default)]
enum Children {
    #[default]
    Empty,
    One(usize),
    Many(Vec<usize>),
}

impl Children {
    fn push(&mut self, index: usize) {
        match self {
            Self::Empty => *self = Self::One(index),
            Self::One(first) => {
                // A container with two children usually gets more.
                let mut indices = Vec::with_capacity(4);
                indices.extend([*first, index]);
                *self = Self::Many(indices);
            }
            Self::Many(indices) => indices.push(index),
        }
    }

    fn unlink(&mut self, index: usize) {
        match self {
            Self::One(i) if *i == index => *self = Self::Empty,
            Self::Many(indices) => {
                if let Some(pos) = indices.iter().rposition(|&i| i == index) {
                    indices.remove(pos);
                }
            }
            _ => {}
        }
    }
}

impl std::ops::Deref for Children {
    type Target = [usize];

    fn deref(&self) -> &[usize] {
        match self {
            Self::Empty => &[],
            Self::One(i) => std::slice::from_ref(i),
            Self::Many(indices) => indices,
        }
    }
}

enum Continue {
    Matched,
    Failed,
    Consumed,
}

enum Start {
    None,
    Container,
    Leaf,
}

type Inlines<'a> = (Vec<Inline<'a>>, ast::Attributes<'a>);

#[derive(Default)]
struct InlineCache {
    entries: IndexMap<Inlines<'static>>,
    refs: usize,
    /// The `Scratch::refs_spent` of the entries.
    refs_spent: usize,
}

/// State before the first line whose interpretation can still change.
#[derive(Default)]
pub(crate) struct StreamState {
    nodes: Arena,
    refs: HashMap<String, (SourceText, SourceText)>,
    footnotes: Vec<(SourceText, SourceText)>,
    offset: usize,
    tip: usize,
    line_number: usize,
    body_start: Option<usize>,
    blocked_at_lf: Option<usize>,
    inlines: InlineCache,
}

pub(crate) struct BlockParser<'a, 'o> {
    src: &'a str,
    opts: &'o Options,
    nodes: Arena,
    refs: RefMap<'a>,
    tip: usize,
    old_tip: usize,
    last_matched: usize,
    all_closed: bool,
    line: &'a str,
    line_number: usize,
    /// The closing marker of the current line, as `(line number, start,
    /// colons)`: computed once per line rather than once per open component.
    marker: (usize, usize, Option<usize>),
    offset: usize,
    column: usize,
    next_nonspace: usize,
    next_nonspace_column: usize,
    indent: usize,
    indented: bool,
    blank: bool,
    partially_consumed_tab: bool,
    /// Set by a block start that used the whole line without adding text.
    line_consumed: bool,
    /// Buffers reused by every inline parse.
    scratch: RefCell<inline::Scratch<'a>>,
    footnote_defs: FootnoteDefs<'a>,
    heading_ids: RefCell<HeadingIds>,
    /// Position from which a closing line was searched in vain, for each
    /// kind of props block, so the searches stay linear.
    props_unclosed: [usize; 3],
    /// Stable passes can look ahead only through LF-terminated physical lines.
    stable_lookahead: Option<usize>,
    pending_props: bool,
    preview: bool,
    inline_cache: RefCell<InlineCache>,
}

impl<'a, 'o> BlockParser<'a, 'o> {
    pub(crate) fn new(src: &'a str, opts: &'o Options) -> Self {
        Self::with_capacity(src, opts, src.len() / 16 + 8)
    }

    pub(crate) fn new_stream(src: &'a str, opts: &'o Options) -> Self {
        Self::with_capacity(src, opts, 4)
    }

    fn with_capacity(src: &'a str, opts: &'o Options, capacity: usize) -> Self {
        let doc = Node {
            kind: Kind::Document,
            depth: 0,
            parent: NONE,
            children: Children::default(),
            open: true,
            start_line: 1,
            end_line: 0,
            content: Content::default(),
        };
        let mut nodes = SPARE_NODES.with(|s| s.take());
        nodes.reserve(capacity);
        nodes.push(doc);
        BlockParser {
            src,
            opts,
            nodes: Arena {
                entries: nodes,
                undo: None,
            },
            refs: RefMap::default(),
            tip: 0,
            old_tip: 0,
            last_matched: 0,
            all_closed: true,
            line: "",
            line_number: 0,
            offset: 0,
            column: 0,
            next_nonspace: 0,
            next_nonspace_column: 0,
            indent: 0,
            indented: false,
            blank: false,
            partially_consumed_tab: false,
            line_consumed: false,
            marker: (0, usize::MAX, None),
            scratch: RefCell::new(inline::Scratch::new()),
            footnote_defs: FootnoteDefs::default(),
            heading_ids: RefCell::default(),
            props_unclosed: [usize::MAX; 3],
            stable_lookahead: None,
            pending_props: false,
            preview: false,
            inline_cache: RefCell::default(),
        }
    }

    pub(crate) fn parse(mut self) -> ast::Document<'a> {
        let (frontmatter, start) = self.frontmatter();
        self.incorporate_lines(start, self.src.len());
        let doc = self.document(frontmatter);
        self.scratch.get_mut().recycle();
        let mut nodes = std::mem::take(&mut self.nodes.entries);
        if nodes.capacity() * std::mem::size_of::<Node>() <= 64 * 1024 {
            nodes.clear();
            SPARE_NODES.with(|s| s.set(nodes));
        }
        doc
    }

    /// Renders the document straight to HTML: paragraphs, lists, block
    /// quotes and thematic breaks are written from the block tree, the
    /// other blocks are converted one at a time and rendered like
    /// [`crate::render_html_to`] renders them. For documents without
    /// frontmatter or footnotes, which need the whole document (see
    /// `lib.rs`).
    pub(crate) fn render_html(mut self, html: &crate::HtmlOptions<'_>, out: &mut String) {
        self.incorporate_lines(0, self.src.len());
        while self.tip != 0 {
            self.finalize(self.tip, self.line_number);
        }
        self.scratch.get_mut().footnotes.defs = std::mem::take(&mut self.footnote_defs);
        self.reserve_heading_ids();
        let comark = html.style == crate::HtmlStyle::Comark;
        let mut r = Direct {
            p: &self,
            html,
            comark,
        };
        if self.opts.html {
            // Raw HTML becomes elements that can span top-level blocks: the
            // blocks with HTML, and the ones inside elements left open, go
            // through the walk of `html_tree::transform`.
            let mut segments = crate::html_tree::Segments::default();
            for &c in self.nodes[0].children.iter() {
                if segments.idle() && !r.has_html(c) {
                    r.block(c, false, false, out);
                } else if let Some(blocks) = segments.feed(self.convert(c)) {
                    for block in &blocks {
                        r.converted(block, false, out);
                    }
                }
            }
            for block in &segments.finish() {
                r.converted(block, false, out);
            }
        } else {
            r.children(0, false, false, out);
        }
        self.recycle();
    }

    /// Keeps the buffers of this parser for the next document on the thread.
    fn recycle(&mut self) {
        self.scratch.get_mut().recycle();
        let mut nodes = std::mem::take(&mut self.nodes.entries);
        if nodes.capacity() * std::mem::size_of::<Node>() <= 64 * 1024 {
            nodes.clear();
            SPARE_NODES.with(|s| s.set(nodes));
        }
    }

    pub(crate) fn stream_preview(
        mut self,
        state: &mut StreamState,
        stable_end: usize,
        lf_end: usize,
    ) -> ast::Document<'a> {
        self.resume(state);
        if stable_end != 0 && state.body_start.is_none() {
            // A candidate closer can still change until its LF arrives.
            if !self.opts.frontmatter || frontmatter_start(&self.src[..stable_end]).is_none() {
                state.body_start = Some(0);
            } else if let Some((yaml, end)) = scan_frontmatter(&self.src[..lf_end]) {
                state.body_start = Some(if yaml.is_empty() { 0 } else { end });
            }
            if let Some(start) = state.body_start {
                state.offset = start;
            }
        }

        if state.body_start.is_some()
            && state.blocked_at_lf != Some(lf_end)
            && state.offset < stable_end
        {
            self.stable_lookahead = Some(lf_end);
            state.offset = self.incorporate_lines(state.offset, stable_end);
            self.stable_lookahead = None;
            state.blocked_at_lf = self.pending_props.then_some(lf_end);
            self.save(state);
        }

        // The stable reference map is append-only. A new definition may resolve
        // a reference in any cached block, even if the block itself is closed.
        let mut cache = std::mem::take(&mut state.inlines);
        if cache.refs != self.refs.len() {
            cache.entries.clear();
            cache.refs = self.refs.len();
            cache.refs_spent = 0;
        }
        self.scratch.get_mut().refs_spent = cache.refs_spent;
        self.inline_cache = RefCell::new(cache);

        let (frontmatter, body_start) = self.frontmatter();
        let start = if state.body_start.is_some() {
            state.offset
        } else {
            body_start
        };
        self.preview = true;
        self.props_unclosed = [usize::MAX; 3];
        // EOF and the partial line can close, unlink, or reclassify old
        // blocks. Undo only the entries that this provisional pass edits.
        self.nodes.checkpoint();
        self.incorporate_lines(start, self.src.len());
        self.preview_table();
        let doc = self.document(frontmatter);
        self.nodes.rollback();
        state.nodes = self.nodes;
        state.inlines = self.inline_cache.into_inner();
        doc
    }

    pub(crate) fn stream_finish(mut self, mut state: StreamState) -> ast::Document<'a> {
        self.resume(&mut state);
        let (frontmatter, start) = self.frontmatter();
        self.incorporate_lines(state.offset.max(start), self.src.len());
        self.document(frontmatter)
    }

    fn frontmatter(&self) -> (Option<&'a str>, usize) {
        if self.opts.frontmatter {
            if let Some((yaml, end)) =
                scan_frontmatter(self.src).filter(|(yaml, _)| !yaml.is_empty())
            {
                return (Some(yaml), end);
            }
        }
        (None, 0)
    }

    fn resume(&mut self, state: &mut StreamState) {
        if !state.nodes.entries.is_empty() {
            self.nodes = std::mem::take(&mut state.nodes);
        }
        self.tip = state.tip;
        self.line_number = state.line_number;
        self.refs = state
            .refs
            .iter()
            .map(|(key, (url, title))| {
                (
                    key.clone(),
                    LinkDef {
                        url: url.get(self.src),
                        title: title.get(self.src),
                    },
                )
            })
            .collect();
        self.footnote_defs = state
            .footnotes
            .iter()
            .map(|(key, text)| (key.get(self.src), FootnoteDef::new(text.get(self.src))))
            .collect();
    }

    fn save(&self, state: &mut StreamState) {
        state.tip = self.tip;
        state.line_number = self.line_number;
        state.refs = self
            .refs
            .iter()
            .map(|(key, def)| {
                (
                    key.clone(),
                    (
                        SourceText::new(self.src, def.url.clone()),
                        SourceText::new(self.src, def.title.clone()),
                    ),
                )
            })
            .collect();
        state.footnotes = self
            .footnote_defs
            .iter()
            .map(|(key, def)| {
                (
                    SourceText::new(self.src, key.clone()),
                    SourceText::new(self.src, def.content.clone()),
                )
            })
            .collect();
    }

    fn incorporate_lines(&mut self, mut start: usize, limit: usize) -> usize {
        let src = self.src;
        let b = src.as_bytes();
        let has_cr = b[start..limit].contains(&b'\r');
        while start < limit {
            let rest = &b[start..limit];
            let end = if has_cr {
                memchr2(b'\n', b'\r', rest)
            } else {
                find_byte(b'\n', rest)
            }
            .map_or(limit, |p| start + p);
            let line = &src[start..end];
            let may_open_props = self.stable_lookahead.is_some()
                && self.opts.components
                && (line.ends_with("---") || line.ends_with(" [props]"));
            if may_open_props {
                let previous = (
                    self.tip,
                    self.line_number,
                    self.refs.clone(),
                    self.footnote_defs.clone(),
                );
                self.nodes.checkpoint();
                self.incorporate_line(line);
                if self.pending_props {
                    self.nodes.rollback();
                    (self.tip, self.line_number, self.refs, self.footnote_defs) = previous;
                    return start;
                }
                self.nodes.undo = None;
            } else {
                self.incorporate_line(line);
            }
            start = end;
            if start < limit {
                start += if b[start] == b'\r' && b.get(start + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
            }
        }
        start
    }

    fn document(&mut self, frontmatter: Option<&'a str>) -> ast::Document<'a> {
        while self.tip != 0 {
            self.finalize(self.tip, self.line_number);
        }
        self.scratch.get_mut().footnotes.defs = std::mem::take(&mut self.footnote_defs);
        self.reserve_heading_ids();
        let children = self.convert_children(0);
        let footnotes = self.convert_footnotes();
        let mut doc = ast::Document {
            frontmatter: frontmatter.map(Cow::Borrowed),
            children,
            footnotes,
        };
        if self.opts.html && self.src.contains('<') {
            crate::html_tree::transform(&mut doc);
        }
        doc
    }

    // ----- line state -----

    #[inline]
    fn byte(&self, i: usize) -> Option<u8> {
        self.line.as_bytes().get(i).copied()
    }

    fn find_next_nonspace(&mut self) {
        let b = self.line.as_bytes();
        let mut i = self.offset;
        let mut cols = self.column;
        while i < b.len() {
            match b[i] {
                b' ' => cols += 1,
                b'\t' => cols += 4 - cols % 4,
                _ => break,
            }
            i += 1;
        }
        self.blank = i >= b.len();
        self.next_nonspace = i;
        self.next_nonspace_column = cols;
        self.indent = cols - self.column;
        self.indented = self.indent >= CODE_INDENT;
    }

    fn advance_next_nonspace(&mut self) {
        self.offset = self.next_nonspace;
        self.column = self.next_nonspace_column;
        self.partially_consumed_tab = false;
    }

    fn advance_offset(&mut self, mut count: usize, columns: bool) {
        let b = self.line.as_bytes();
        while count > 0 && self.offset < b.len() {
            if b[self.offset] == b'\t' {
                let to_tab = 4 - self.column % 4;
                if columns {
                    self.partially_consumed_tab = to_tab > count;
                    let n = to_tab.min(count);
                    self.column += n;
                    if !self.partially_consumed_tab {
                        self.offset += 1;
                    }
                    count -= n;
                } else {
                    self.partially_consumed_tab = false;
                    self.column += to_tab;
                    self.offset += 1;
                    count -= 1;
                }
            } else {
                self.partially_consumed_tab = false;
                self.offset += 1;
                self.column += 1;
                count -= 1;
            }
        }
    }

    // ----- tree -----

    fn add_line(&mut self) {
        let mut spaces = 0;
        if self.partially_consumed_tab {
            self.offset += 1;
            spaces = 4 - self.column % 4;
        }
        let text = &self.line[self.offset..];
        let tip = self.tip;
        self.nodes[tip].content.push_line(self.src, text, spaces);
    }

    fn can_contain(parent: &Kind, child: &Kind) -> bool {
        match parent {
            Kind::Document | Kind::BlockQuote | Kind::Item(_) | Kind::Slot(_) => {
                !matches!(child, Kind::Item(_) | Kind::Slot(_))
            }
            Kind::Component(_) => !matches!(child, Kind::Item(_)),
            Kind::List(_) => matches!(child, Kind::Item(_)),
            _ => false,
        }
    }

    fn add_child(&mut self, kind: Kind) -> usize {
        while !Self::can_contain(&self.nodes[self.tip].kind, &kind) {
            self.finalize(self.tip, self.line_number - 1);
        }
        let idx = self.nodes.entries.len();
        let depth = self.nodes[self.tip].depth + 1;
        self.nodes.entries.push(Node {
            kind,
            depth,
            parent: self.tip,
            children: Children::default(),
            open: true,
            start_line: self.line_number,
            end_line: 0,
            content: Content::default(),
        });
        self.nodes[self.tip].children.push(idx);
        self.tip = idx;
        idx
    }

    fn unlink(&mut self, idx: usize) {
        let parent = self.nodes[idx].parent;
        self.nodes[parent].children.unlink(idx);
    }

    fn close_unmatched_blocks(&mut self) {
        if !self.all_closed {
            while self.old_tip != self.last_matched {
                let parent = self.nodes[self.old_tip].parent;
                self.finalize(self.old_tip, self.line_number - 1);
                self.old_tip = parent;
            }
            self.all_closed = true;
        }
    }

    fn finalize(&mut self, idx: usize, line_number: usize) {
        let above = self.nodes[idx].parent;
        self.nodes[idx].open = false;
        self.nodes[idx].end_line = line_number;
        match self.nodes[idx].kind {
            Kind::Paragraph => {
                self.parse_reference_defs(idx);
                if self.nodes[idx]
                    .content
                    .text(self.src)
                    .bytes()
                    .all(|c| c.is_ascii_whitespace())
                {
                    self.unlink(idx);
                }
            }
            Kind::Item(_) => {
                let node = &self.nodes[idx];
                let end = node
                    .children
                    .last()
                    .map_or(node.start_line, |&c| self.nodes[c].end_line);
                self.nodes[idx].end_line = end;
            }
            Kind::Props(_) => self.apply_props(idx),
            Kind::List(_) => {
                let tight = self.list_is_tight(idx);
                let node = &mut self.nodes[idx];
                if let Kind::List(d) = &mut node.kind {
                    d.tight = tight;
                }
                if let Some(&last) = self.nodes[idx].children.last() {
                    self.nodes[idx].end_line = self.nodes[last].end_line;
                }
            }
            _ => {}
        }
        self.tip = above;
    }

    fn ends_with_blank_line(&self, idx: usize, next: usize) -> bool {
        self.nodes[idx].end_line + 1 != self.nodes[next].start_line
    }

    fn list_is_tight(&self, list: usize) -> bool {
        let items = &self.nodes[list].children;
        for (i, &item) in items.iter().enumerate() {
            if let Some(&next) = items.get(i + 1) {
                if self.ends_with_blank_line(item, next) {
                    return false;
                }
            }
            let sub = &self.nodes[item].children;
            for w in sub.windows(2) {
                if self.ends_with_blank_line(w[0], w[1]) {
                    return false;
                }
            }
        }
        true
    }

    /// Parses link reference definitions at the start of a paragraph.
    fn parse_reference_defs(&mut self, idx: usize) {
        let content = &mut self.nodes[idx].content;
        let text = content.text(self.src);
        let mut consumed = 0;
        while text[consumed..].starts_with('[') {
            let rest = &text[consumed..];
            let mut n = 0;
            if self.opts.footnotes {
                n = inline::parse_footnote_def(self.src, rest, &mut self.footnote_defs);
            }
            if n == 0 {
                n = inline::parse_reference(self.src, rest, &mut self.refs);
            }
            if n == 0 {
                break;
            }
            consumed += n;
        }
        if consumed != 0 {
            content.consume(consumed);
        }
    }

    // ----- line processing -----

    fn incorporate_line(&mut self, line: &'a str) {
        let mut container = 0;
        self.old_tip = self.tip;
        self.offset = 0;
        self.column = 0;
        self.blank = false;
        self.partially_consumed_tab = false;
        self.line_consumed = false;
        self.line_number += 1;
        self.line = line;

        let mut all_matched = true;
        while let Some(&last) = self.nodes[container].children.last() {
            if !self.nodes[last].open {
                break;
            }
            container = last;
            self.find_next_nonspace();
            match self.continue_block(container) {
                Continue::Matched => {}
                Continue::Failed => {
                    all_matched = false;
                }
                Continue::Consumed => return,
            }
            if !all_matched {
                container = self.nodes[container].parent;
                break;
            }
        }

        self.all_closed = container == self.old_tip;
        self.last_matched = container;

        // A table, like a paragraph, can be interrupted by other blocks.
        let mut matched_leaf =
            !matches!(self.nodes[container].kind, Kind::Paragraph | Kind::Table(_))
                && self.accepts_lines(container);

        while !matched_leaf {
            self.find_next_nonspace();
            if !self.indented && !self.maybe_special(self.byte(self.next_nonspace)) {
                self.advance_next_nonspace();
                break;
            }
            match self.try_starts(container) {
                Start::Container => container = self.tip,
                Start::Leaf => {
                    container = self.tip;
                    matched_leaf = true;
                }
                Start::None => {
                    self.advance_next_nonspace();
                    break;
                }
            }
        }

        if !self.all_closed && !self.blank && matches!(self.nodes[self.tip].kind, Kind::Paragraph) {
            // Lazy paragraph continuation.
            self.add_line();
        } else {
            self.close_unmatched_blocks();
            if self.line_consumed {
                // The line was used by a block start (a table delimiter row).
            } else if self.accepts_lines(container) {
                if let Kind::Table(head) = &mut self.nodes[container].kind {
                    let cells = split_row(&self.line[self.offset.min(self.line.len())..]).count();
                    head.autocompleted += head.alignments.len().saturating_sub(cells);
                    if head.autocompleted > MAX_AUTOCOMPLETED_CELLS {
                        self.finalize(container, self.line_number - 1);
                        container = self.add_child(Kind::Paragraph);
                        self.advance_next_nonspace();
                    }
                }
                self.add_line();
                if let Kind::HtmlBlock(t @ 1..=5) = self.nodes[container].kind {
                    if html_block_end(t, &self.line.as_bytes()[self.offset.min(self.line.len())..])
                    {
                        self.finalize(container, self.line_number);
                    }
                }
            } else if self.offset < line.len() && !self.blank {
                self.add_child(Kind::Paragraph);
                self.advance_next_nonspace();
                self.add_line();
            }
        }
    }

    fn accepts_lines(&self, idx: usize) -> bool {
        matches!(
            self.nodes[idx].kind,
            Kind::Paragraph
                | Kind::CodeBlock(_)
                | Kind::HtmlBlock(_)
                | Kind::Table(_)
                | Kind::Props(_)
        )
    }

    #[inline]
    fn maybe_special(&self, c: Option<u8>) -> bool {
        match c {
            Some(b'#' | b'`' | b'~' | b'*' | b'+' | b'_' | b'=' | b'<' | b'>' | b'-') => true,
            Some(b'0'..=b'9') => true,
            Some(b'|') => self.opts.tables,
            Some(b':') => self.opts.tables || self.opts.components,
            _ => false,
        }
    }

    fn continue_block(&mut self, idx: usize) -> Continue {
        match self.nodes[idx].kind {
            Kind::Document | Kind::List(_) | Kind::Slot(_) => Continue::Matched,
            Kind::Component(ref d) => {
                let (count, indent, shift) = (d.count, d.indent, d.shift);
                // Inside a fenced code block, only the fence can close.
                let mut in_fence =
                    matches!(self.nodes[self.tip].kind, Kind::CodeBlock(f) if f.fenced);
                // A line left of the list item holding the fence ends both.
                if in_fence && !self.blank {
                    if let Some(item) = self.first_open_item(idx) {
                        if self.indent < shift + item {
                            in_fence = false;
                        }
                    }
                }
                if !in_fence && !self.indented {
                    if let Some(n) = self.bare_marker() {
                        if n == count && !self.nested_component(idx, n) {
                            while self.tip != idx {
                                self.finalize(self.tip, self.line_number);
                            }
                            self.finalize(idx, self.line_number);
                            return Continue::Consumed;
                        }
                    }
                }
                let n = self.indent.min(if in_fence { shift } else { indent });
                if !in_fence {
                    if let Kind::Component(d) = &mut self.nodes[idx].kind {
                        d.shift = n;
                    }
                }
                self.advance_offset(n, true);
                Continue::Matched
            }
            Kind::Props(closer) => {
                if self.line.get(self.offset..) == Some(closer) {
                    self.finalize(idx, self.line_number);
                    return Continue::Consumed;
                }
                Continue::Matched
            }
            Kind::BlockQuote => {
                if !self.indented && self.byte(self.next_nonspace) == Some(b'>') {
                    self.advance_next_nonspace();
                    self.advance_offset(1, false);
                    if self.byte(self.offset).is_some_and(is_space_or_tab) {
                        self.advance_offset(1, true);
                    }
                    Continue::Matched
                } else {
                    Continue::Failed
                }
            }
            Kind::Item(d) => {
                if self.blank {
                    if self.nodes[idx].children.is_empty() {
                        return Continue::Failed;
                    }
                    self.advance_next_nonspace();
                    Continue::Matched
                } else if self.indent >= d.marker_offset + d.padding {
                    self.advance_offset(d.marker_offset + d.padding, true);
                    Continue::Matched
                } else {
                    Continue::Failed
                }
            }
            Kind::Heading(_) | Kind::ThematicBreak => Continue::Failed,
            Kind::CodeBlock(f) => {
                if f.fenced {
                    if self.indent <= 3 && self.byte(self.next_nonspace) == Some(f.ch) {
                        let rest = &self.line.as_bytes()[self.next_nonspace..];
                        let n = rest.iter().take_while(|&&c| c == f.ch).count();
                        if n >= f.len && rest[n..].iter().all(|&c| is_space_or_tab(c)) {
                            self.finalize(idx, self.line_number);
                            return Continue::Consumed;
                        }
                    }
                    let mut i = f.offset;
                    while i > 0 && self.byte(self.offset).is_some_and(is_space_or_tab) {
                        self.advance_offset(1, true);
                        i -= 1;
                    }
                    Continue::Matched
                } else if self.indent >= CODE_INDENT {
                    self.advance_offset(CODE_INDENT, true);
                    Continue::Matched
                } else if self.blank {
                    self.advance_next_nonspace();
                    Continue::Matched
                } else {
                    Continue::Failed
                }
            }
            Kind::HtmlBlock(t) => {
                if self.blank && (t == 6 || t == 7) {
                    Continue::Failed
                } else {
                    Continue::Matched
                }
            }
            Kind::Paragraph | Kind::Table(_) => {
                if self.blank {
                    Continue::Failed
                } else {
                    Continue::Matched
                }
            }
        }
    }

    fn try_starts(&mut self, container: usize) -> Start {
        let c = self.byte(self.next_nonspace);
        let too_deep = self.nodes[container].depth >= MAX_BLOCK_DEPTH;
        if !self.indented {
            // Slots and YAML props come before headings and code fences.
            if self.opts.components && matches!(c, Some(b'#' | b'-' | b'`' | b'~')) {
                if let s @ (Start::Leaf | Start::Container) =
                    self.start_component_part(container, c)
                {
                    return s;
                }
            }
            match c {
                Some(b'>') if !too_deep => return self.start_block_quote(),
                Some(b'#') => {
                    if let s @ Start::Leaf = self.start_atx_heading() {
                        return s;
                    }
                }
                Some(b'`' | b'~') => {
                    if let s @ Start::Leaf = self.start_fenced_code() {
                        return s;
                    }
                }
                Some(b'<') => {
                    if let s @ Start::Leaf = self.start_html_block(container) {
                        return s;
                    }
                }
                Some(b':') if self.opts.components => {
                    match self.start_component(container, too_deep) {
                        Start::None => {}
                        s => return s,
                    }
                }
                _ => {}
            }

            if self.opts.tables && matches!(c, Some(b'|' | b':' | b'-')) {
                if let s @ Start::Leaf = self.start_table(container) {
                    return s;
                }
            }
            if matches!(c, Some(b'=' | b'-')) {
                if let s @ Start::Leaf = self.start_setext_heading(container) {
                    return s;
                }
            }
            if matches!(c, Some(b'*' | b'-' | b'_')) {
                if let s @ Start::Leaf = self.start_thematic_break() {
                    return s;
                }
            }
        }
        if !too_deep && (!self.indented || matches!(self.nodes[container].kind, Kind::List(_))) {
            if let s @ Start::Container = self.start_list_item(container) {
                return s;
            }
        }
        if self.indented && !matches!(self.nodes[self.tip].kind, Kind::Paragraph) && !self.blank {
            self.advance_offset(CODE_INDENT, true);
            self.close_unmatched_blocks();
            self.add_child(Kind::CodeBlock(Fence {
                fenced: false,
                ch: 0,
                len: 0,
                offset: 0,
            }));
            return Start::Leaf;
        }
        Start::None
    }

    /// `::name[content]{props}` opens a block component; `:name{props}` alone
    /// on its line is a component without content.
    fn start_component(&mut self, container: usize, too_deep: bool) -> Start {
        let line = self.line;
        let rest = &line.as_bytes()[self.next_nonspace..];
        let count = rest.iter().take_while(|&&c| c == b':').count();
        let after = &line[self.next_nonspace + count..];
        let name_start = after.trim_start_matches([' ', '\t']);
        if !name_start
            .as_bytes()
            .first()
            .is_some_and(|&c| c.is_ascii_alphabetic() || c == b'$')
        {
            return Start::None;
        }
        let Some(params) = parse_block_params(self.src, after) else {
            return Start::None;
        };
        if count == 1 {
            // The shorthand neither interrupts a paragraph nor takes text after it.
            if params.remaining || matches!(self.nodes[container].kind, Kind::Paragraph) {
                return Start::None;
            }
        } else if too_deep {
            return Start::None;
        }
        let own_line = self.next_nonspace == 0
            || line.as_bytes()[..self.next_nonspace]
                .iter()
                .all(|&c| is_space_or_tab(c))
            || matches!(
                self.nodes[container].kind,
                Kind::Component(_) | Kind::Slot(_)
            );
        let indent = self.indent;
        self.advance_next_nonspace();
        self.offset = line.len();
        self.close_unmatched_blocks();
        let idx = self.add_child(Kind::Component(Box::new(ComponentData {
            count,
            indent,
            shift: 0,
            name: SourceText::new(self.src, params.name),
            attrs: SourceAttributes::new(self.src, params.attrs),
            own_line,
        })));
        if let Some(content) = params.content {
            let p = self.add_child(Kind::Paragraph);
            self.nodes[p].content.push_line(self.src, content, 0);
            self.finalize(p, self.line_number);
        }
        if count == 1 {
            self.finalize(idx, self.line_number);
            self.line_consumed = true;
            return Start::Leaf;
        }
        Start::Container
    }

    /// Starts a slot (`#name`) or a YAML props block inside a component.
    fn start_component_part(&mut self, container: usize, c: Option<u8>) -> Start {
        // The component (or slot) the line is in, through an open paragraph.
        let mut owner = container;
        if matches!(self.nodes[owner].kind, Kind::Paragraph) {
            owner = self.nodes[owner].parent;
        }
        let component = match self.nodes[owner].kind {
            Kind::Component(_) => owner,
            Kind::Slot(_) => self.nodes[owner].parent,
            _ => return Start::None,
        };
        let line = self.line;
        let rest = &line[self.next_nonspace..];
        match c {
            Some(b'#') => {
                let b = rest.as_bytes();
                if matches!(b.get(1), None | Some(b' ' | b'#')) {
                    return Start::None;
                }
                let params = &rest[1..];
                if !params
                    .trim_start()
                    .as_bytes()
                    .first()
                    .is_some_and(|&c| c.is_ascii_alphabetic() || c == b'$')
                {
                    return Start::None;
                }
                let Some(p) = parse_block_params(self.src, params) else {
                    return Start::None;
                };
                if p.remaining || p.content.is_some() {
                    return Start::None;
                }
                self.close_unmatched_blocks();
                while self.tip != component {
                    self.finalize(self.tip, self.line_number - 1);
                }
                self.add_child(Kind::Slot(Box::new(SlotData {
                    name: SourceText::new(self.src, p.name),
                    attrs: SourceAttributes::new(self.src, p.attrs),
                })));
                self.offset = line.len();
                Start::Container
            }
            Some(b'-' | b'`' | b'~') => {
                let (closer, kind) = match rest {
                    "---" => ("---", 0),
                    "```yaml [props]" | "```yml [props]" => ("```", 1),
                    "~~~yaml [props]" | "~~~yml [props]" => ("~~~", 2),
                    _ => return Start::None,
                };
                if owner != component {
                    return Start::None;
                }
                // `---` is props only right after the opening line.
                if kind == 0
                    && (self.nodes[component].start_line + 1 != self.line_number
                        || !self.nodes[component].children.is_empty())
                {
                    return Start::None;
                }
                let line_end = line.as_ptr() as usize - self.src.as_ptr() as usize + line.len();
                if line_end >= self.props_unclosed[kind] {
                    return Start::None;
                }
                let lookahead = self.stable_lookahead.unwrap_or(self.src.len());
                if line_end >= lookahead
                    || !has_closing_line(&self.src[line_end..lookahead], self.next_nonspace, closer)
                {
                    self.pending_props = self.stable_lookahead.is_some();
                    self.props_unclosed[kind] = line_end;
                    return Start::None;
                }
                self.close_unmatched_blocks();
                self.add_child(Kind::Props(closer));
                self.advance_next_nonspace();
                self.offset = line.len();
                self.line_consumed = true;
                Start::Leaf
            }
            _ => Start::None,
        }
    }

    /// The content offset of the first open list item inside component
    /// `idx`, if any.
    fn first_open_item(&self, idx: usize) -> Option<usize> {
        let mut n = idx;
        while let Some(&last) = self.nodes[n].children.last() {
            if !self.nodes[last].open {
                return None;
            }
            n = last;
            match &self.nodes[n].kind {
                Kind::Item(d) => return Some(d.marker_offset + d.padding),
                Kind::List(_) | Kind::Slot(_) => {}
                _ => return None,
            }
        }
        None
    }

    /// [`bare_marker`] of the current line from `next_nonspace`, cached.
    fn bare_marker(&mut self) -> Option<usize> {
        let key = (self.line_number, self.next_nonspace);
        if (self.marker.0, self.marker.1) != key {
            let n = bare_marker(&self.line.as_bytes()[self.next_nonspace..]);
            self.marker = (key.0, key.1, n);
        }
        self.marker.2
    }

    /// Whether an open component inside `idx` uses the same closing marker.
    fn nested_component(&self, idx: usize, count: usize) -> bool {
        let mut n = idx;
        while let Some(&last) = self.nodes[n].children.last() {
            if !self.nodes[last].open {
                break;
            }
            n = last;
            match &self.nodes[n].kind {
                Kind::Component(d) => {
                    if d.own_line && d.count == count {
                        return true;
                    }
                }
                Kind::Slot(_) | Kind::List(_) | Kind::Item(_) => {}
                _ => break,
            }
        }
        false
    }

    /// Merges a finished YAML props block into its component.
    fn apply_props(&mut self, idx: usize) {
        let parent = self.nodes[idx].parent;
        self.unlink(idx);
        let yaml = self.nodes[idx].content.text(self.src);
        let Ok(Some(crate::yaml::Value::Object(entries))) = crate::yaml::parse(yaml) else {
            return;
        };
        let Kind::Component(d) = &mut self.nodes[parent].kind else {
            return;
        };
        let mut attrs = d.attrs.get(self.src).0;
        attrs.extend(entries.into_iter().map(|(key, value)| {
            let (name, value) = match value {
                crate::yaml::Value::String(s) => (key, s),
                v if key == "class" => (key, v.to_json()),
                v => (format!(":{key}"), v.to_json()),
            };
            ast::Attribute {
                name: Cow::Owned(name),
                value: Cow::Owned(value),
            }
        }));
        d.attrs = SourceAttributes::new(self.src, ast::Attributes::from_list(attrs, true));
    }

    fn start_block_quote(&mut self) -> Start {
        self.advance_next_nonspace();
        self.advance_offset(1, false);
        if self.byte(self.offset).is_some_and(is_space_or_tab) {
            self.advance_offset(1, true);
        }
        self.close_unmatched_blocks();
        self.add_child(Kind::BlockQuote);
        Start::Container
    }

    fn start_atx_heading(&mut self) -> Start {
        let rest = &self.line.as_bytes()[self.next_nonspace..];
        let level = rest.iter().take_while(|&&c| c == b'#').count();
        if level > 6 || rest.get(level).is_some_and(|&c| !is_space_or_tab(c)) {
            return Start::None;
        }
        self.advance_next_nonspace();
        self.advance_offset(level, false);
        self.close_unmatched_blocks();
        let idx = self.add_child(Kind::Heading(level as u8));
        // Strip the optional closing sequence.
        let line = self.line;
        let content = line[self.offset..].trim_end_matches([' ', '\t']);
        let b = content.as_bytes();
        let hashes = b.iter().rev().take_while(|&&c| c == b'#').count();
        let content = if hashes == b.len() {
            ""
        } else if hashes > 0 && is_space_or_tab(b[b.len() - hashes - 1]) {
            &content[..b.len() - hashes]
        } else {
            content
        };
        let content = content.trim_matches([' ', '\t']);
        self.nodes[idx].content.push_line(self.src, content, 0);
        self.offset = line.len();
        Start::Leaf
    }

    fn start_fenced_code(&mut self) -> Start {
        let rest = &self.line.as_bytes()[self.next_nonspace..];
        let ch = rest[0];
        let len = rest.iter().take_while(|&&c| c == ch).count();
        if len < 3 || (ch == b'`' && rest[len..].contains(&b'`')) {
            return Start::None;
        }
        self.close_unmatched_blocks();
        self.add_child(Kind::CodeBlock(Fence {
            fenced: true,
            ch,
            len,
            offset: self.indent,
        }));
        self.advance_next_nonspace();
        self.advance_offset(len, false);
        Start::Leaf
    }

    fn start_html_block(&mut self, container: usize) -> Start {
        let rest = &self.line.as_bytes()[self.next_nonspace..];
        let Some(t) = html_block_start(rest) else {
            return Start::None;
        };
        // Comark only starts HTML blocks for raw-text tags and comments, and a
        // comment cannot interrupt a paragraph. Other tags start paragraphs,
        // so the Markdown inside them is parsed.
        if self.opts.html && !matches!(t, 1 | 2) {
            return Start::None;
        }
        if (t == 7 || (t == 2 && self.opts.html))
            && (matches!(self.nodes[container].kind, Kind::Paragraph)
                || (!self.all_closed
                    && !self.blank
                    && matches!(self.nodes[self.tip].kind, Kind::Paragraph)))
        {
            return Start::None;
        }
        self.close_unmatched_blocks();
        self.add_child(Kind::HtmlBlock(t));
        Start::Leaf
    }

    fn start_setext_heading(&mut self, container: usize) -> Start {
        if !matches!(self.nodes[container].kind, Kind::Paragraph) {
            return Start::None;
        }
        let rest = &self.line.as_bytes()[self.next_nonspace..];
        let ch = rest[0];
        let n = rest.iter().take_while(|&&c| c == ch).count();
        if !rest[n..].iter().all(|&c| is_space_or_tab(c)) {
            return Start::None;
        }
        self.close_unmatched_blocks();
        self.parse_reference_defs(container);
        if self.nodes[container]
            .content
            .text(self.src)
            .bytes()
            .all(|c| c.is_ascii_whitespace())
        {
            return Start::None;
        }
        self.nodes[container].kind = Kind::Heading(if ch == b'=' { 1 } else { 2 });
        self.tip = container;
        self.offset = self.line.len();
        Start::Leaf
    }

    fn start_thematic_break(&mut self) -> Start {
        let rest = &self.line.as_bytes()[self.next_nonspace..];
        let ch = rest[0];
        let mut count = 0;
        for &c in rest {
            if c == ch {
                count += 1;
            } else if !is_space_or_tab(c) {
                return Start::None;
            }
        }
        if count < 3 {
            return Start::None;
        }
        self.close_unmatched_blocks();
        self.add_child(Kind::ThematicBreak);
        self.offset = self.line.len();
        Start::Leaf
    }

    fn start_list_item(&mut self, container: usize) -> Start {
        if self.indent >= 4 {
            return Start::None;
        }
        let in_paragraph = matches!(self.nodes[container].kind, Kind::Paragraph);
        let rest = &self.line.as_bytes()[self.next_nonspace..];
        let mut data = ListData {
            bullet: 0,
            start: 1,
            delimiter: 0,
            marker_offset: self.indent,
            padding: 0,
            tight: true,
        };
        let marker_len = match rest.first() {
            Some(&c @ (b'*' | b'+' | b'-')) => {
                data.bullet = c;
                1
            }
            Some(b'0'..=b'9') => {
                let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
                if digits > 9 {
                    return Start::None;
                }
                let Some(&d @ (b'.' | b')')) = rest.get(digits) else {
                    return Start::None;
                };
                let start: u32 = std::str::from_utf8(&rest[..digits])
                    .unwrap()
                    .parse()
                    .unwrap();
                if in_paragraph && start != 1 {
                    return Start::None;
                }
                data.start = start;
                data.delimiter = d;
                digits + 1
            }
            _ => return Start::None,
        };
        match rest.get(marker_len) {
            None | Some(b' ' | b'\t') => {}
            _ => return Start::None,
        }
        if in_paragraph && rest[marker_len..].iter().all(|&c| is_space_or_tab(c)) {
            return Start::None;
        }

        self.advance_next_nonspace();
        self.advance_offset(marker_len, true);
        let spaces_start_col = self.column;
        let spaces_start_offset = self.offset;
        loop {
            self.advance_offset(1, true);
            if !(self.column - spaces_start_col < 5
                && self.byte(self.offset).is_some_and(is_space_or_tab))
            {
                break;
            }
        }
        let blank_item = self.offset >= self.line.len();
        let spaces_after = self.column - spaces_start_col;
        if !(1..5).contains(&spaces_after) || blank_item {
            data.padding = marker_len + 1;
            self.column = spaces_start_col;
            self.offset = spaces_start_offset;
            self.partially_consumed_tab = false;
            if self.byte(self.offset).is_some_and(is_space_or_tab) {
                self.advance_offset(1, true);
            }
        } else {
            data.padding = marker_len + spaces_after;
        }

        self.close_unmatched_blocks();
        let matches = match self.nodes[self.tip].kind {
            Kind::List(l) => l.bullet == data.bullet && l.delimiter == data.delimiter,
            _ => false,
        };
        if !matches {
            self.add_child(Kind::List(data));
        }
        self.add_child(Kind::Item(data));
        Start::Container
    }

    fn start_table(&mut self, container: usize) -> Start {
        if !matches!(self.nodes[container].kind, Kind::Paragraph) {
            return Start::None;
        }
        let line = &self.line[self.next_nonspace..];
        let partial = self.preview
            && self.line.as_ptr() as usize - self.src.as_ptr() as usize + self.line.len()
                == self.src.len()
            && line.starts_with('|')
            && line.contains('-');
        let Some(mut alignments) = parse_delimiter_row(line, partial) else {
            return Start::None;
        };
        let header = self.table_header(container);
        let columns = split_row(header).count();
        if partial && columns > alignments.len() && explicit_table_header(header) {
            alignments.resize(columns, Alignment::None);
        }
        if columns != alignments.len() {
            return Start::None;
        }
        self.add_table(container, alignments);
        self.offset = self.line.len();
        self.line_consumed = true;
        Start::Leaf
    }

    fn table_header(&self, container: usize) -> &str {
        let text = self.nodes[container].content.text(self.src);
        let body = text.strip_suffix('\n').unwrap_or(text);
        body.rsplit('\n').next().unwrap_or("")
    }

    fn preview_table(&mut self) {
        if !self.opts.tables || !matches!(self.nodes[self.tip].kind, Kind::Paragraph) {
            return;
        }
        let header = self.table_header(self.tip);
        if !explicit_table_header(header) {
            return;
        }
        let columns = split_row(header).count();
        if columns < 2 {
            return;
        }
        // Reuse the regular table transition as if a delimiter row followed.
        self.line_number += 1;
        self.all_closed = true;
        self.add_table(self.tip, vec![Alignment::None; columns]);
    }

    fn add_table(&mut self, container: usize, alignments: Vec<Alignment>) {
        let text = self.nodes[container].content.text(self.src);
        let body = text.strip_suffix('\n').unwrap_or(text);
        let header = self.table_header(container);
        let header_start = body.len() - header.len();
        let mut head = Box::new(TableHead {
            alignments,
            header: Content::default(),
            autocompleted: 0,
        });
        match to_cow(self.src, header) {
            Cow::Borrowed(h) => head.header.push_line(self.src, h, 0),
            Cow::Owned(h) => {
                let buf = head.header.make_owned(self.src);
                buf.push_str(&h);
                buf.push('\n');
            }
        }
        self.close_unmatched_blocks();
        let table;
        if header_start == 0 {
            table = container;
            self.nodes[container].kind = Kind::Table(head);
            self.nodes[container].content = Content::default();
        } else {
            self.nodes[container].content.truncate(header_start);
            self.tip = container;
            self.finalize(container, self.line_number - 2);
            table = self.add_child(Kind::Table(head));
            self.nodes[table].start_line = self.line_number - 1;
        }
        self.tip = table;
    }

    // ----- conversion to the public tree -----

    fn reserve_heading_ids(&self) {
        if !self.opts.heading_ids {
            return;
        }
        let headings = self
            .nodes
            .entries
            .iter()
            .filter(|node| matches!(node.kind, Kind::Heading(_)))
            .count();
        self.heading_ids.borrow_mut().reserve_capacity(headings);
        if !self.opts.attributes {
            return;
        }
        for (index, node) in self.nodes.entries.iter().enumerate() {
            if !matches!(node.kind, Kind::Heading(_)) {
                continue;
            }
            let text = node.content.text(self.src).trim_matches(is_ascii_ws_char);
            if text.ends_with('}') {
                let (_, attrs) = self.node_inlines(index, text);
                if let Some(id) = attrs.get("id") {
                    self.heading_ids.borrow_mut().reserve(id);
                }
            }
        }
        // Number footnotes only during the main conversion, in document order.
        self.scratch.borrow_mut().footnotes.clear_references();
    }

    /// Parses the referenced footnote definitions, including the ones only
    /// referenced from other footnotes.
    fn convert_footnotes(&self) -> Vec<ast::Footnote<'a>> {
        let mut out = Vec::new();
        let mut i = 0;
        loop {
            let (label, content) = {
                let scratch = self.scratch.borrow();
                let Some((label, _)) = scratch.footnotes.used.get(i) else {
                    break;
                };
                (
                    label.clone(),
                    scratch.footnotes.defs[label.as_ref()].content.clone(),
                )
            };
            let children = self.inlines(&content);
            out.push(ast::Footnote {
                label,
                index: i as u32 + 1,
                references: 0,
                children,
            });
            i += 1;
        }
        let scratch = self.scratch.borrow();
        for (f, (_, count)) in out.iter_mut().zip(&scratch.footnotes.used) {
            f.references = *count;
        }
        out
    }

    fn convert_children(&self, idx: usize) -> Vec<Block<'a>> {
        self.nodes[idx]
            .children
            .iter()
            .map(|&c| self.convert(c))
            .collect()
    }

    fn inlines(&self, text: &str) -> Vec<Inline<'a>> {
        self.block_inlines(text).0
    }

    /// Inline content of a block, with the attributes of a trailing `{...}`.
    fn block_inlines(&self, text: &str) -> Inlines<'a> {
        inline::parse_block_with_preview(
            self.src,
            text,
            &self.refs,
            self.opts,
            &mut self.scratch.borrow_mut(),
            self.preview,
        )
    }

    fn node_inlines(&self, index: usize, text: &str) -> Inlines<'a> {
        if !self.nodes.unchanged(index) {
            return self.block_inlines(text);
        }
        let mut cache = self.inline_cache.borrow_mut();
        // Provisional definitions can change on the next update. Footnote
        // references also update numbering state, even when already resolved.
        if (self.refs.len() != cache.refs || self.opts.footnotes) && text.contains('[') {
            return self.block_inlines(text);
        }
        if let Some(parsed) = cache.entries.get(&index) {
            return parsed.clone();
        }
        let before = self.scratch.borrow().refs_spent;
        let (children, attrs) = self.block_inlines(text);
        cache.refs_spent += self.scratch.borrow().refs_spent - before;
        cache.entries.insert(
            index,
            (
                children.iter().cloned().map(Inline::into_owned).collect(),
                attrs.clone().into_owned(),
            ),
        );
        (children, attrs)
    }

    fn paragraph(&self, text: &str) -> Block<'a> {
        let (children, attrs) = self.block_inlines(text);
        Block::Paragraph(ast::Paragraph { attrs, children })
    }

    fn convert(&self, idx: usize) -> Block<'a> {
        let node = &self.nodes[idx];
        let src = self.src;
        match &node.kind {
            Kind::Paragraph => {
                let text = node.content.text(src).trim_matches(is_ascii_ws_char);
                let (children, attrs) = self.node_inlines(idx, text);
                Block::Paragraph(ast::Paragraph { attrs, children })
            }
            Kind::Heading(level) => {
                let text = node.content.text(src).trim_matches(is_ascii_ws_char);
                let (children, mut attrs) = self.node_inlines(idx, text);
                let custom = match attrs.0.iter().position(|a| a.name == "id") {
                    Some(i) => Some(attrs.0.remove(i).value),
                    None => None,
                };
                let mut id = None;
                if self.opts.heading_ids {
                    let mut ids = self.heading_ids.borrow_mut();
                    id = ids
                        .next(
                            &children,
                            *level,
                            self.opts.nested_heading_ids,
                            custom.is_some(),
                        )
                        .map(Cow::Owned);
                }
                Block::Heading(ast::Heading {
                    level: *level,
                    id: custom.or(id),
                    attrs,
                    children,
                })
            }
            Kind::ThematicBreak => Block::ThematicBreak,
            Kind::BlockQuote => {
                let mut children = self.convert_children(idx);
                let alert = if self.may_be_alert(idx) {
                    take_alert(&mut children)
                } else {
                    None
                };
                Block::BlockQuote(ast::BlockQuote { alert, children })
            }
            Kind::List(d) => {
                let kind = if d.bullet != 0 {
                    ast::ListKind::Bullet(d.bullet)
                } else {
                    ast::ListKind::Ordered {
                        start: d.start,
                        delimiter: d.delimiter,
                    }
                };
                let mut items: Vec<ast::ListItem<'a>> = node
                    .children
                    .iter()
                    .map(|&item| self.convert_item(item))
                    .collect();
                if d.tight {
                    // The attributes of a tight paragraph belong to its item.
                    for item in &mut items {
                        if let Some(Block::Paragraph(p)) = item.children.first_mut() {
                            item.attrs = std::mem::take(&mut p.attrs);
                        }
                    }
                }
                Block::List(ast::List {
                    kind,
                    tight: d.tight,
                    items,
                })
            }
            Kind::Document | Kind::Item(_) => unreachable!("converted by their parent"),
            Kind::CodeBlock(f) => self.convert_code(node, f),
            Kind::HtmlBlock(_) => {
                let text = node.content.text(src);
                let mut end = text.len();
                // Drop trailing line endings (and the spaces between them).
                let b = text.as_bytes();
                loop {
                    let mut j = end;
                    while j > 0 && b[j - 1] == b' ' {
                        j -= 1;
                    }
                    if j > 0 && b[j - 1] == b'\n' {
                        end = j - 1;
                    } else {
                        break;
                    }
                }
                Block::HtmlBlock(to_cow(src, &text[..end]))
            }
            Kind::Table(head) => self.convert_table(node, head),
            Kind::Component(d) => {
                let mut children = Vec::new();
                let mut slots = Vec::new();
                for &c in node.children.iter() {
                    match &self.nodes[c].kind {
                        Kind::Slot(s) => slots.push(ast::Slot {
                            name: s.name.get(src),
                            attrs: s.attrs.get(src),
                            children: self.convert_children(c),
                        }),
                        _ => children.push(self.convert(c)),
                    }
                }
                Block::Component(ast::Component {
                    name: d.name.get(src),
                    attrs: d.attrs.get(src),
                    children,
                    slots,
                })
            }
            Kind::Slot(_) | Kind::Props(_) => unreachable!("converted by their parent"),
        }
    }

    /// Whether a block quote may be a GFM alert, which [`take_alert`]
    /// recognizes from its inline content: an escaped `\[` is text there.
    fn may_be_alert(&self, idx: usize) -> bool {
        self.opts.alerts
            && self.nodes[idx].children.iter().next().is_some_and(|&c| {
                matches!(self.nodes[c].kind, Kind::Paragraph)
                    && self.nodes[c]
                        .content
                        .text(self.src)
                        .trim_start()
                        .starts_with('[')
            })
    }

    fn convert_item(&self, idx: usize) -> ast::ListItem<'a> {
        let node = &self.nodes[idx];
        let mut task = None;
        let mut children = Vec::with_capacity(node.children.len());
        for (i, &c) in node.children.iter().enumerate() {
            if i == 0 && self.opts.tasklists && matches!(self.nodes[c].kind, Kind::Paragraph) {
                let text = self.nodes[c].content.text(self.src);
                let b = text.as_bytes();
                if b.len() >= 4
                    && b[0] == b'['
                    && matches!(b[1], b' ' | b'x' | b'X')
                    && b[2] == b']'
                    && matches!(b[3], b' ' | b'\t' | b'\n')
                {
                    task = Some(b[1] != b' ');
                    let rest = text[4..].trim_matches(is_ascii_ws_char);
                    children.push(self.paragraph(rest));
                    continue;
                }
            }
            children.push(self.convert(c));
        }
        ast::ListItem {
            task,
            attrs: ast::Attributes::default(),
            children,
        }
    }

    fn convert_code(&self, node: &Node, f: &Fence) -> Block<'a> {
        let src = self.src;
        let text = node.content.text(src);
        let virtual_nl = node.content.owned.is_none() && node.content.virtual_nl;
        if f.fenced {
            let (first, rest) = match text.find('\n') {
                Some(p) => (&text[..p], &text[p + 1..]),
                None => (text, ""),
            };
            let info = lift(src, unescape(first.trim_matches(is_ascii_ws_char)));
            let literal = if virtual_nl && !rest.is_empty() {
                Cow::Owned(format!("{rest}\n"))
            } else {
                to_cow(src, rest)
            };
            Block::CodeBlock(ast::CodeBlock {
                info,
                literal,
                fenced: true,
            })
        } else {
            // Drop trailing blank lines.
            let b = text.as_bytes();
            let mut end = b.len();
            if virtual_nl {
                // The last line has no line ending in the source.
                let line_start = text[..end].rfind('\n').map_or(0, |p| p + 1);
                if !b[line_start..end].iter().all(|&c| is_space_or_tab(c)) {
                    return Block::CodeBlock(ast::CodeBlock {
                        info: Cow::Borrowed(""),
                        literal: Cow::Owned(format!("{text}\n")),
                        fenced: false,
                    });
                }
                end = line_start;
            }
            loop {
                // `end` is just after a `\n` (or 0).
                if end == 0 {
                    break;
                }
                let line_start = text[..end - 1].rfind('\n').map_or(0, |p| p + 1);
                if b[line_start..end - 1].iter().all(|&c| is_space_or_tab(c)) {
                    end = line_start;
                } else {
                    break;
                }
            }
            Block::CodeBlock(ast::CodeBlock {
                info: Cow::Borrowed(""),
                literal: to_cow(src, &text[..end]),
                fenced: false,
            })
        }
    }

    fn convert_table(&self, node: &Node, head: &TableHead) -> Block<'a> {
        let alignments = &head.alignments;
        let text = node.content.text(self.src);
        let lines = text.split_terminator('\n');
        let header_line = head.header.text(self.src).trim_end_matches('\n');
        let cols = alignments.len();
        let row = |line: &str| -> Vec<Vec<Inline<'a>>> {
            let mut cells = Vec::with_capacity(cols);
            cells.extend(
                split_row(line)
                    .take(cols)
                    .map(|cell| self.cell_inlines(cell)),
            );
            cells.resize_with(cols, Vec::new);
            cells
        };
        let header = row(header_line);
        let rows = lines.map(row).collect();
        Block::Table(ast::Table {
            alignments: alignments.to_vec(),
            header,
            rows,
        })
    }

    fn cell_inlines(&self, cell: &str) -> Vec<Inline<'a>> {
        if cell.contains("\\|") {
            let unescaped = cell.replace("\\|", "|");
            self.inlines(&unescaped)
        } else {
            self.inlines(cell)
        }
    }
}

#[inline]
fn is_ascii_ws_char(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// Finds a byte eight bytes at a time; lines are short, so this beats the
/// setup cost of a general `memchr`.
#[inline]
fn find_byte(needle: u8, hay: &[u8]) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let pattern = LO * needle as u64;
    let mut i = 0;
    while i + 8 <= hay.len() {
        let word = u64::from_le_bytes(hay[i..i + 8].try_into().unwrap()) ^ pattern;
        let found = word.wrapping_sub(LO) & !word & HI;
        if found != 0 {
            return Some(i + (found.trailing_zeros() / 8) as usize);
        }
        i += 8;
    }
    hay[i..].iter().position(|&c| c == needle).map(|p| i + p)
}

/// The first `a` or `b` in `hay`, eight bytes at a time like [`find_byte`].
fn memchr2(a: u8, b: u8, hay: &[u8]) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let (pa, pb) = (LO * a as u64, LO * b as u64);
    let mut i = 0;
    while i + 8 <= hay.len() {
        let word = u64::from_le_bytes(hay[i..i + 8].try_into().unwrap());
        let (xa, xb) = (word ^ pa, word ^ pb);
        let found = (xa.wrapping_sub(LO) & !xa | xb.wrapping_sub(LO) & !xb) & HI;
        if found != 0 {
            return Some(i + (found.trailing_zeros() / 8) as usize);
        }
        i += 8;
    }
    hay[i..]
        .iter()
        .position(|&c| c == a || c == b)
        .map(|p| i + p)
}

/// Splits a table row into trimmed cells, honoring `\|` escapes.
fn split_row(line: &str) -> impl Iterator<Item = &str> {
    let line = line.trim_matches([' ', '\t']);
    let mut rest = Some(line.strip_prefix('|').unwrap_or(line));
    std::iter::from_fn(move || {
        let line = rest.take()?;
        let b = line.as_bytes();
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'\\' => i += 2,
                b'|' => {
                    if i + 1 < b.len() {
                        rest = Some(&line[i + 1..]);
                    }
                    return Some(line[..i].trim_matches([' ', '\t']));
                }
                _ => i += 1,
            }
        }
        Some(line.trim_matches([' ', '\t']))
    })
}

fn explicit_table_header(header: &str) -> bool {
    let header = header.trim_matches([' ', '\t']);
    header.len() > 2 && header.starts_with('|') && header.ends_with('|')
}

/// Parses a table delimiter row such as `| :-- | --: |`.
fn parse_delimiter_row(line: &str, partial: bool) -> Option<Vec<Alignment>> {
    let trimmed = line.trim_matches([' ', '\t']);
    if !trimmed.contains('|') && !trimmed.contains(':') {
        // A row like `---` is a setext underline or a thematic break.
        return None;
    }
    let mut out = Vec::new();
    let mut cells = split_row(trimmed).peekable();
    while let Some(cell) = cells.next() {
        let b = cell.as_bytes();
        let left = b.first() == Some(&b':');
        let right = b.len() > 1 && b.last() == Some(&b':');
        let dashes = &b[left as usize..b.len() - right as usize];
        if dashes.is_empty() {
            if !partial || cells.peek().is_some() {
                return None;
            }
        } else if !dashes.iter().all(|&c| c == b'-') {
            return None;
        }
        out.push(match (left, right) {
            (true, true) => Alignment::Center,
            (true, false) => Alignment::Left,
            (false, true) => Alignment::Right,
            (false, false) => Alignment::None,
        });
    }
    Some(out)
}

const BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

fn starts_with_ci(hay: &[u8], needle: &[u8]) -> bool {
    hay.len() >= needle.len() && hay[..needle.len()].eq_ignore_ascii_case(needle)
}

/// Detects the start condition of an HTML block (types 1 to 7).
fn html_block_start(s: &[u8]) -> Option<u8> {
    debug_assert_eq!(s.first(), Some(&b'<'));
    let rest = &s[1..];
    for tag in [&b"script"[..], b"pre", b"textarea", b"style"] {
        if starts_with_ci(rest, tag) {
            match rest.get(tag.len()) {
                None | Some(b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'>') => return Some(1),
                _ => {}
            }
        }
    }
    if rest.starts_with(b"!--") {
        return Some(2);
    }
    if rest.starts_with(b"?") {
        return Some(3);
    }
    if rest.starts_with(b"![CDATA[") {
        return Some(5);
    }
    if rest.first() == Some(&b'!') && rest.get(1).is_some_and(u8::is_ascii_alphabetic) {
        return Some(4);
    }
    let name_start = usize::from(rest.first() == Some(&b'/'));
    let name_len = rest[name_start..]
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric())
        .count();
    if name_len > 0 {
        let name = &rest[name_start..name_start + name_len];
        let after = &rest[name_start + name_len..];
        let boundary = match after.first() {
            None | Some(b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'>') => true,
            Some(b'/') => after.get(1) == Some(&b'>'),
            _ => false,
        };
        if boundary
            && BLOCK_TAGS
                .iter()
                .any(|t| t.as_bytes().eq_ignore_ascii_case(name))
        {
            return Some(6);
        }
    }
    let end = if name_start == 1 {
        crate::scan::closing_tag(s, 0)
    } else {
        crate::scan::open_tag(s, 0)
    }?;
    s[end..]
        .iter()
        .all(|c| c.is_ascii_whitespace())
        .then_some(7)
}

/// Checks the end condition of HTML block types 1 to 5 on a line.
fn html_block_end(t: u8, line: &[u8]) -> bool {
    let contains = |needle: &[u8]| line.windows(needle.len()).any(|w| w == needle);
    match t {
        1 => {
            let lower = line.to_ascii_lowercase();
            [&b"</script>"[..], b"</pre>", b"</textarea>", b"</style>"]
                .iter()
                .any(|n| lower.windows(n.len()).any(|w| w == *n))
        }
        2 => contains(b"-->"),
        3 => contains(b"?>"),
        4 => line.contains(&b'>'),
        5 => contains(b"]]>"),
        _ => false,
    }
}

/// The number of colons of a line made only of 2 or more colons (and
/// trailing whitespace).
fn bare_marker(rest: &[u8]) -> Option<usize> {
    let n = rest.iter().take_while(|&&c| c == b':').count();
    (n >= 2 && rest[n..].iter().all(|&c| is_space_or_tab(c))).then_some(n)
}

/// Whether a line of `text` (after `prefix` bytes) is exactly `closer`.
fn has_closing_line(text: &str, prefix: usize, closer: &str) -> bool {
    text.split('\n')
        .skip(1)
        .any(|l| l.strip_suffix('\r').unwrap_or(l).get(prefix..) == Some(closer))
}

struct BlockParams<'a> {
    name: Cow<'a, str>,
    content: Option<&'a str>,
    attrs: ast::Attributes<'a>,
    /// Text that is neither content nor props follows.
    remaining: bool,
}

/// Parses `name [content] {props}`, like Comark's `parseBlockParams`. The
/// name is converted to kebab-case.
fn parse_block_params<'a>(src: &'a str, s: &'a str) -> Option<BlockParams<'a>> {
    let s = s.trim();
    let b = s.as_bytes();
    if !b
        .first()
        .is_some_and(|&c| c.is_ascii_alphabetic() || c == b'$')
    {
        return None;
    }
    let name_len = b
        .iter()
        .take_while(|&&c| c.is_ascii_alphanumeric() || matches!(c, b'$' | b'_' | b'.' | b'-'))
        .count();
    let name = kebab_case(&s[..name_len]);
    let mut rest = s[name_len..].trim();
    let mut content = None;
    if rest.starts_with('[') {
        if let Some(close) = closing_bracket(rest) {
            content = Some(&rest[1..close]);
            rest = rest[close + 1..].trim();
        }
    }
    let mut attrs = ast::Attributes::default();
    let mut remaining = false;
    if rest.starts_with('{') {
        if let Some(props) = crate::props::search(src, rest, 0) {
            attrs = props.attrs;
            remaining = !rest[props.end..].trim().is_empty();
        }
    } else {
        remaining = !rest.is_empty();
    }
    Some(BlockParams {
        name: to_cow_name(src, name),
        content,
        attrs,
        remaining,
    })
}

fn to_cow_name<'a>(src: &'a str, name: Cow<'_, str>) -> Cow<'a, str> {
    lift(src, name)
}

/// The `]` closing the `[` at the start of `s`, skipping escapes and nested
/// pairs.
pub(crate) fn closing_bracket(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0;
    let mut i = 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'[' => depth += 1,
            b']' if depth == 0 => return Some(i),
            b']' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Converts a name to kebab-case like Comark (scule's `kebabCase`):
/// `MyComponent` gives `my-component`, `HTMLParser` gives `html-parser`.
fn kebab_case(name: &str) -> Cow<'_, str> {
    let b = name.as_bytes();
    if !b
        .iter()
        .any(|c| c.is_ascii_uppercase() || matches!(c, b'_' | b'.' | b'/'))
    {
        return Cow::Borrowed(name);
    }
    let mut out = String::with_capacity(name.len() + 4);
    let chars: Vec<char> = name.chars().collect();
    let mut word = false;
    for (i, &c) in chars.iter().enumerate() {
        if matches!(c, '-' | '_' | '.' | '/') {
            word = false;
            continue;
        }
        let split = c.is_uppercase()
            && i > 0
            && (chars[i - 1].is_lowercase()
                || chars[i - 1].is_ascii_digit()
                || (chars[i - 1].is_uppercase()
                    && chars.get(i + 1).is_some_and(|n| n.is_lowercase())));
        if (split || !word) && !out.is_empty() {
            out.push('-');
        }
        word = true;
        out.extend(c.to_lowercase());
    }
    Cow::Owned(out)
}

/// Finds leading YAML frontmatter like Comark: the document starts with
/// `---` and a later line is `---`. Returns the YAML and where the Markdown
/// starts.
pub(crate) fn frontmatter_start(src: &str) -> Option<usize> {
    let opener = src
        .strip_prefix('\u{FEFF}')
        .unwrap_or(src)
        .strip_prefix("---")?
        .trim_start_matches([' ', '\t']);
    let rest = opener
        .strip_prefix("\r\n")
        .or_else(|| opener.strip_prefix('\n'))?;
    Some(src.len() - rest.len())
}

fn scan_frontmatter(src: &str) -> Option<(&str, usize)> {
    let yaml_start = frontmatter_start(src)?;
    let b = src.as_bytes();
    let mut from = yaml_start - 1;
    while let Some(p) = src[from..].find("\n---") {
        let idx = from + p;
        let mut end = idx + 4;
        while end < b.len() && matches!(b[end], b' ' | b'\t') {
            end += 1;
        }
        if b.get(end) == Some(&b'\r') {
            end += 1;
        }
        if end == b.len() || b[end] == b'\n' {
            let yaml_end = if idx > 0 && b[idx - 1] == b'\r' {
                idx - 1
            } else {
                idx
            };
            let yaml = src.get(yaml_start..yaml_end).unwrap_or("");
            return Some((yaml, (end + 1).min(b.len())));
        }
        from = idx + 1;
    }
    None
}

/// Removes a leading GFM alert marker (`[!NOTE]`) from a block quote.
fn take_alert(children: &mut [Block<'_>]) -> Option<ast::AlertKind> {
    let Some(Block::Paragraph(p)) = children.first_mut() else {
        return None;
    };
    let kind = match p.children.first_mut()? {
        Inline::Span(span) if span.attrs.is_empty() => match span.children.as_slice() {
            [Inline::Text(t)] => ast::AlertKind::from_marker(t)?,
            _ => return None,
        },
        Inline::Text(t) => {
            let rest = t.strip_prefix('[')?;
            let end = rest.find(']')?;
            let kind = ast::AlertKind::from_marker(&rest[..end])?;
            if !rest[end + 1..].trim_start_matches([' ', '\t']).is_empty() {
                return None;
            }
            kind
        }
        _ => return None,
    };
    p.children.remove(0);
    if matches!(
        p.children.first(),
        Some(Inline::SoftBreak | Inline::HardBreak)
    ) {
        p.children.remove(0);
    }
    if let Some(Inline::Text(t)) = p.children.first_mut() {
        let trimmed = t.trim_start();
        if trimmed.len() != t.len() {
            *t = match t {
                Cow::Borrowed(s) => Cow::Borrowed(s.trim_start()),
                Cow::Owned(s) => Cow::Owned(s.trim_start().to_owned()),
            };
        }
    }
    Some(kind)
}

#[cfg(test)]
mod streaming_tests {
    use super::{BlockParser, Options, StreamState};

    #[test]
    fn previews_reuse_closed_blocks_and_inlines() {
        let options = Options::default();
        let mut state = StreamState::default();
        let prefix = "First **paragraph**.\n\n";
        BlockParser::new_stream(prefix, &options).stream_preview(
            &mut state,
            prefix.len(),
            prefix.len(),
        );
        assert_eq!(state.offset, prefix.len());
        assert_eq!(state.line_number, 2);
        let first = state.inlines.entries[&1].0.as_ptr();

        let source = format!("{prefix}Second paragraph.\n\nUnfinished");
        let complete = source.rfind('\n').unwrap() + 1;
        let doc = BlockParser::new_stream(&source, &options)
            .stream_preview(&mut state, complete, complete);
        assert_eq!(doc.children.len(), 3);
        assert_eq!(state.offset, complete);
        assert_eq!(state.line_number, 4);
        assert_eq!(state.nodes.entries.len(), 3);
        assert_eq!(state.inlines.entries[&1].0.as_ptr(), first);
    }
}

#[cfg(test)]
mod scan_tests {
    use super::memchr2;

    #[test]
    fn memchr2_finds_the_first_of_two_bytes() {
        let naive = |hay: &[u8]| hay.iter().position(|&c| c == b'\n' || c == b'\r');
        let mut hay = vec![b'a'; 40];
        assert_eq!(memchr2(b'\n', b'\r', &hay), None);
        for i in 0..hay.len() {
            for j in i..hay.len() {
                hay.fill(b'a');
                hay[j] = b'\n';
                hay[i] = b'\r';
                assert_eq!(memchr2(b'\n', b'\r', &hay), naive(&hay));
                assert_eq!(memchr2(b'\n', b'\r', &hay[1..]), naive(&hay[1..]));
            }
        }
    }
}

/// The direct HTML renderer of [`BlockParser::render_html`].
struct Direct<'p, 'a, 'o, 'h> {
    p: &'p BlockParser<'a, 'o>,
    html: &'p crate::HtmlOptions<'h>,
    comark: bool,
}

impl<'a, 'h> Direct<'_, 'a, '_, 'h> {
    fn doc(&self) -> inline::InlineDoc<'_, 'a, 'h> {
        inline::InlineDoc {
            src: self.p.src,
            refs: &self.p.refs,
            opts: self.p.opts,
            html: self.html,
        }
    }

    /// Renders the children of a block. `checked`: they are known to be
    /// direct or leaves, which saves checking nested lists again.
    fn children(&mut self, idx: usize, tight: bool, checked: bool, out: &mut String) {
        for &c in self.p.nodes[idx].children.iter() {
            self.block(c, tight, checked, out);
        }
    }

    /// Renders a block converted to the syntax tree.
    fn converted(&self, block: &Block<'_>, tight: bool, out: &mut String) {
        let spent = &mut self.p.scratch.borrow_mut().bindings_spent;
        crate::html::render_block_to(block, tight, self.html, out, spent);
    }

    fn cr(out: &mut String) {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    }

    fn inlines(&mut self, idx: usize, out: &mut String) {
        let p = self.p;
        let text = p.nodes[idx]
            .content
            .text(p.src)
            .trim_matches(is_ascii_ws_char);
        inline::render_block_inlines(&self.doc(), text, &mut p.scratch.borrow_mut(), out, None);
    }

    /// Whether a block has raw HTML: an HTML block, or `<` in inline content.
    fn has_html(&self, idx: usize) -> bool {
        let p = self.p;
        let node = &p.nodes[idx];
        match &node.kind {
            Kind::HtmlBlock(_) => true,
            Kind::Paragraph | Kind::Heading(_) => node.content.text(p.src).contains('<'),
            Kind::Table(head) => {
                node.content.text(p.src).contains('<') || head.header.text(p.src).contains('<')
            }
            _ => node.children.iter().any(|&c| self.has_html(c)),
        }
    }

    /// Whether a paragraph may end with an attribute list, which changes
    /// how its container renders.
    fn braces(&self, idx: usize) -> bool {
        self.p.opts.attributes && self.p.nodes[idx].content.text(self.p.src).contains('{')
    }

    /// Whether a block is rendered from the block tree.
    fn direct(&self, idx: usize) -> bool {
        let node = &self.p.nodes[idx];
        match &node.kind {
            Kind::Paragraph => !self.braces(idx),
            Kind::ThematicBreak => true,
            Kind::BlockQuote => {
                !self.p.may_be_alert(idx) && node.children.iter().all(|&c| self.direct_or_leaf(c))
            }
            Kind::List(_) => node.children.iter().all(|&item| {
                !self.task(item)
                    && self.p.nodes[item]
                        .children
                        .iter()
                        .all(|&c| self.direct_or_leaf(c))
            }),
            _ => false,
        }
    }

    /// Blocks inside a directly rendered container: direct ones, and leaves
    /// that are converted on their own.
    fn direct_or_leaf(&self, idx: usize) -> bool {
        matches!(
            self.p.nodes[idx].kind,
            Kind::Heading(_) | Kind::CodeBlock(_) | Kind::HtmlBlock(_) | Kind::Table(_)
        ) || self.direct(idx)
    }

    /// Whether a list item is a task list item, as `convert_item` decides.
    fn task(&self, item: usize) -> bool {
        let p = self.p;
        p.opts.tasklists
            && p.nodes[item].children.iter().next().is_some_and(|&c| {
                matches!(p.nodes[c].kind, Kind::Paragraph) && {
                    let b = p.nodes[c].content.text(p.src).as_bytes();
                    b.len() >= 4
                        && b[0] == b'['
                        && matches!(b[1], b' ' | b'x' | b'X')
                        && b[2] == b']'
                        && matches!(b[3], b' ' | b'\t' | b'\n')
                }
            })
    }

    fn block(&mut self, idx: usize, tight: bool, checked: bool, out: &mut String) {
        let direct = match self.p.nodes[idx].kind {
            Kind::Paragraph | Kind::Heading(_) => !self.braces(idx),
            Kind::ThematicBreak | Kind::Table(_) => true,
            Kind::BlockQuote | Kind::List(_) => checked || self.direct(idx),
            _ => false,
        };
        if !direct {
            let block = self.p.convert(idx);
            self.converted(&block, tight, out);
            return;
        }
        let node = &self.p.nodes[idx];
        match &node.kind {
            Kind::Paragraph => {
                if tight {
                    self.inlines(idx, out);
                } else {
                    Self::cr(out);
                    out.push_str("<p>");
                    self.inlines(idx, out);
                    out.push_str("</p>\n");
                }
            }
            Kind::ThematicBreak => {
                Self::cr(out);
                out.push_str(if self.comark { "<hr>\n" } else { "<hr />\n" });
            }
            Kind::BlockQuote => {
                Self::cr(out);
                out.push_str("<blockquote>");
                if !self.comark {
                    out.push('\n');
                }
                self.container(idx, out);
                Self::cr(out);
                out.push_str("</blockquote>\n");
            }
            Kind::List(d) => {
                let d = *d;
                Self::cr(out);
                let tag = if d.bullet != 0 { "ul" } else { "ol" };
                out.push('<');
                out.push_str(tag);
                if d.bullet == 0 && d.start != 1 {
                    out.push_str(" start=\"");
                    out.push_str(&d.start.to_string());
                    out.push('"');
                }
                out.push_str(">\n");
                let tight = if self.comark {
                    self.html.unwrap
                        && d.tight
                        && node
                            .children
                            .iter()
                            .all(|&item| self.comark_tight_item(item))
                } else {
                    d.tight
                };
                for &item in node.children.iter() {
                    Self::cr(out);
                    out.push_str("<li>");
                    let children = &self.p.nodes[item].children;
                    let unwrap = self.comark
                        && self.html.unwrap
                        && children.len() == 1
                        && matches!(
                            self.p.nodes[*children.iter().next().unwrap()].kind,
                            Kind::Paragraph
                        );
                    if unwrap {
                        self.container(item, out);
                    } else {
                        self.children(item, tight, true, out);
                    }
                    out.push_str("</li>\n");
                }
                Self::cr(out);
                out.push_str("</");
                out.push_str(tag);
                out.push_str(">\n");
            }
            Kind::Table(head) => self.table(node, head, out),
            Kind::Heading(level) => self.heading(idx, *level, out),
            _ => unreachable!("checked by `direct`"),
        }
    }

    /// A heading without attribute list, its id from its text like
    /// `convert` gives it.
    fn heading(&mut self, idx: usize, level: u8, out: &mut String) {
        let p = self.p;
        let tag = ["h1", "h2", "h3", "h4", "h5", "h6"][usize::from(level.clamp(1, 6)) - 1];
        let text = p.nodes[idx]
            .content
            .text(p.src)
            .trim_matches(is_ascii_ws_char);
        let html = self.html;
        let opts = p.opts;
        let ids = &p.heading_ids;
        let mut open = |plain: &str, out: &mut String| {
            Self::cr(out);
            out.push('<');
            out.push_str(tag);
            if opts.heading_ids {
                let id = ids.borrow_mut().next_with(
                    |t| t.push_str(plain),
                    level,
                    opts.nested_heading_ids,
                    false,
                );
                if let Some(id) = id {
                    crate::html::write_attr(html, out, "id", &id);
                }
            }
            out.push('>');
        };
        inline::render_block_inlines(
            &self.doc(),
            text,
            &mut p.scratch.borrow_mut(),
            out,
            Some(&mut open),
        );
        out.push_str("</");
        out.push_str(tag);
        out.push_str(">\n");
    }

    /// The renderer's `table`, from the rows of the block.
    fn table(&mut self, node: &Node, head: &TableHead, out: &mut String) {
        let p = self.p;
        Self::cr(out);
        out.push_str("<table>\n<thead>\n<tr>\n");
        let header = head.header.text(p.src);
        self.row(header.trim_end_matches('\n'), "th", &head.alignments, out);
        out.push_str("</tr>\n</thead>\n");
        let text = node.content.text(p.src);
        let mut rows = text.split_terminator('\n').peekable();
        if rows.peek().is_some() {
            out.push_str("<tbody>\n");
            for line in rows {
                out.push_str("<tr>\n");
                self.row(line, "td", &head.alignments, out);
                out.push_str("</tr>\n");
            }
            out.push_str("</tbody>\n");
        }
        out.push_str("</table>\n");
    }

    /// The cells of a row: as many as the table has columns, the missing
    /// ones empty.
    fn row(&mut self, line: &str, tag: &str, alignments: &[ast::Alignment], out: &mut String) {
        let mut cells = split_row(line);
        for &align in alignments {
            out.push('<');
            out.push_str(tag);
            let (css, html) = match align {
                ast::Alignment::None => ("", ""),
                ast::Alignment::Left => (" style=\"text-align:left\"", " align=\"left\""),
                ast::Alignment::Center => (" style=\"text-align:center\"", " align=\"center\""),
                ast::Alignment::Right => (" style=\"text-align:right\"", " align=\"right\""),
            };
            out.push_str(if self.comark { css } else { html });
            out.push('>');
            if let Some(cell) = cells.next() {
                self.cell(cell, out);
            }
            out.push_str("</");
            out.push_str(tag);
            out.push_str(">\n");
        }
    }

    /// A cell's content, like `cell_inlines`.
    fn cell(&mut self, cell: &str, out: &mut String) {
        let p = self.p;
        let unescaped;
        let text = if cell.contains("\\|") {
            unescaped = cell.replace("\\|", "|");
            &unescaped[..]
        } else {
            cell
        };
        inline::render_block_inlines(&self.doc(), text, &mut p.scratch.borrow_mut(), out, None);
    }

    /// The renderer's `container`: a single paragraph is unwrapped in
    /// Comark style.
    fn container(&mut self, idx: usize, out: &mut String) {
        let children = &self.p.nodes[idx].children;
        if self.comark && self.html.unwrap && children.len() == 1 {
            let c = *children.iter().next().unwrap();
            if matches!(self.p.nodes[c].kind, Kind::Paragraph) {
                self.inlines(c, out);
                return;
            }
        }
        self.children(idx, false, true, out);
    }

    /// The renderer's `comark_tight_item`, for items without attributes.
    fn comark_tight_item(&self, item: usize) -> bool {
        self.p.nodes[item]
            .children
            .iter()
            .enumerate()
            .all(|(i, &c)| match self.p.nodes[c].kind {
                Kind::Paragraph => i == 0,
                Kind::List(_) | Kind::CodeBlock(_) | Kind::BlockQuote | Kind::Table(_) => true,
                _ => false,
            })
    }
}
