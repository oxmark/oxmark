//! Inline parsing (second phase).
//!
//! A port of the CommonMark reference algorithm: inlines are first built as a
//! doubly linked list in an arena so that emphasis and link processing can
//! move nodes around cheaply, then converted to the public tree.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::ast::{self, Attributes, Inline, Link, LinkKind};
use crate::block::{lift, to_cow};
use crate::scan;
use crate::text::{
    char_at, char_before, is_punctuation, is_whitespace, normalize_label, parse_entity, unescape,
};
use crate::Options;

/// A link reference definition.
#[derive(Debug, Clone)]
pub(crate) struct LinkDef<'a> {
    pub url: Cow<'a, str>,
    pub title: Cow<'a, str>,
}

/// Link reference definitions, by normalized label.
pub(crate) type RefMap<'a> = HashMap<String, LinkDef<'a>>;

const NONE: usize = usize::MAX;

/// Maximum nesting of inline containers (emphasis, links, images). Deeper
/// constructs are left unparsed, which keeps recursion bounded.
const MAX_INLINE_DEPTH: u32 = 100;

/// Parses one link reference definition at the start of `text`.
/// Returns the number of bytes consumed, or 0 when there is none.
pub(crate) fn parse_reference<'a>(src: &'a str, text: &str, refs: &mut RefMap<'a>) -> usize {
    let b = text.as_bytes();
    let Some(label_end) = scan::link_label(b, 0) else {
        return 0;
    };
    if b.get(label_end) != Some(&b':') {
        return 0;
    }
    let p = scan::spnl(b, label_end + 1);
    let Some((ds, de, after_dest)) = scan::link_destination(b, p) else {
        return 0;
    };
    let at_line_end = |mut i: usize| -> Option<usize> {
        i = scan::skip_spaces(b, i);
        match b.get(i) {
            None => Some(i),
            Some(b'\n') => Some(i + 1),
            _ => None,
        }
    };
    let before_title = after_dest;
    let p = scan::spnl(b, after_dest);
    let mut title = None;
    let mut end = None;
    if p != before_title {
        if let Some((ts, te, after_title)) = scan::link_title(b, p) {
            if let Some(e) = at_line_end(after_title) {
                title = Some((ts, te));
                end = Some(e);
            }
        }
    }
    let end = match end {
        Some(e) => e,
        None => match at_line_end(before_title) {
            Some(e) => e,
            None => return 0,
        },
    };
    let label = normalize_label(&text[1..label_end - 1]);
    if label.is_empty() {
        return 0;
    }
    refs.entry(label).or_insert_with(|| LinkDef {
        url: lift(src, unescape(&text[ds..de])),
        title: title.map_or(Cow::Borrowed(""), |(ts, te)| {
            lift(src, unescape(&text[ts..te]))
        }),
    });
    end
}

#[derive(Debug)]
enum Kind<'a> {
    Root,
    Text(Cow<'a, str>),
    SoftBreak,
    HardBreak,
    Code(Cow<'a, str>),
    Html(Cow<'a, str>),
    Emphasis,
    Strong,
    Strikethrough,
    Link(Box<(Cow<'a, str>, Cow<'a, str>, LinkKind)>),
    Image(Box<(Cow<'a, str>, Cow<'a, str>)>),
    /// A footnote reference; its children are the label text, dropped.
    FootnoteRef(Cow<'a, str>, u32, u32),
    /// A Comark span (`[text]`).
    Span,
    /// A Comark inline component (`:name[content]`).
    Component(Cow<'a, str>),
    /// An attribute list (`{...}`), attached to the previous element when
    /// building the tree.
    Attrs(Box<PendingAttrs<'a>>),
    /// A container that would nest too deeply; its children are spliced
    /// into its parent when building the tree.
    Group,
}

#[derive(Debug)]
struct PendingAttrs<'a> {
    attrs: Attributes<'a>,
    /// The source of the list, used when it turns out to be text.
    start: usize,
    end: usize,
    /// It follows plain text, at the end of a line: it belongs to the
    /// enclosing block when it ends the content.
    after_text: bool,
}

#[derive(Debug)]
struct Node<'a> {
    kind: Kind<'a>,
    /// Nesting depth of the subtree (0 for leaves).
    depth: u32,
    parent: usize,
    prev: usize,
    next: usize,
    first: usize,
    last: usize,
}

#[derive(Debug)]
struct Delim {
    ch: u8,
    num: usize,
    orig: usize,
    node: usize,
    prev: usize,
    next: usize,
    can_open: bool,
    can_close: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BracketKind {
    Link,
    Image,
    /// A Comark span: Comark decides this at the `[`, from the character
    /// after its matching `]`.
    Span,
    Component,
}

#[derive(Debug)]
struct Bracket {
    node: usize,
    prev_delim: usize,
    index: usize,
    kind: BracketKind,
    /// The matching `]` (Comark's bracket matching), or `NONE`.
    close: usize,
    active: bool,
    bracket_after: bool,
    /// Whether this bracket or one below it is the active text of a link
    /// whose `]` is followed by `(` or `[`.
    in_link_text: bool,
}

/// Bytes that may start something other than plain text.
static SPECIAL: [bool; 256] = {
    let mut t = [false; 256];
    let chars = b"\n`[]\\!<&*_~:{";
    let mut i = 0;
    while i < chars.len() {
        t[chars[i] as usize] = true;
        i += 1;
    }
    t
};

struct Parser<'a, 's, 'r> {
    src: &'a str,
    subject: &'s str,
    b: &'s [u8],
    pos: usize,
    refs: &'r RefMap<'a>,
    refs_spent: &'r mut usize,
    footnotes: &'r mut Footnotes<'a>,
    opts: &'r Options,
    preview: bool,
    nodes: &'r mut Vec<Node<'a>>,
    delims: &'r mut Vec<Delim>,
    delim_top: usize,
    brackets: &'r mut Vec<Bracket>,
    html_memo: scan::HtmlMemo,
    /// Last backtick run of each length, indexed on the first mismatch so
    /// unmatched openers can be rejected in constant time.
    tick_runs: Option<HashMap<usize, usize>>,
    /// Bit 1 (2) is set when no closing `"` (`'`) exists for a link title.
    no_title_end: u8,
    /// Whether the subject may contain an extended autolink.
    autolink_candidates: bool,
    /// Matching `]` of each `[`, as `(open, close)` sorted by `open`.
    bracket_pairs: Option<Vec<(usize, usize)>>,
    /// Attributes at the end of the content, for the enclosing block.
    block_attrs: Attributes<'a>,
    /// A `{` before this position after text is not an attribute list.
    rejected_until: usize,
    /// Start of the first attribute list without a closing `}`.
    unclosed_from: usize,
}

/// Parses a block's inline content and trailing block attributes. In preview
/// mode, closes unfinished inlines in the tree.
pub(crate) fn parse_block_with_preview<'a>(
    src: &'a str,
    subject: &str,
    refs: &RefMap<'a>,
    opts: &Options,
    scratch: &mut Scratch<'a>,
    preview: bool,
) -> (Vec<Inline<'a>>, Attributes<'a>) {
    if subject.is_empty() {
        return (Vec::new(), Attributes::default());
    }
    let autolink_candidates = opts.autolinks && has_autolink_candidate(subject);
    let plain_end = subject
        .bytes()
        .position(|b| SPECIAL[b as usize])
        .unwrap_or(subject.len());
    if !autolink_candidates && plain_end == subject.len() {
        return (
            vec![Inline::Text(to_cow(src, subject))],
            Attributes::default(),
        );
    }
    scratch.nodes.clear();
    // About one node per four bytes of inline content; a no-op once the
    // reused buffer is large enough.
    scratch.nodes.reserve(subject.len() / 4 + 4);
    scratch.delims.clear();
    scratch.brackets.clear();
    let mut p = Parser {
        src,
        subject,
        b: subject.as_bytes(),
        pos: 0,
        refs,
        refs_spent: &mut scratch.refs_spent,
        footnotes: &mut scratch.footnotes,
        opts,
        preview,
        nodes: &mut scratch.nodes,
        delims: &mut scratch.delims,
        delim_top: NONE,
        brackets: &mut scratch.brackets,
        html_memo: scan::HtmlMemo::default(),
        tick_runs: None,
        no_title_end: 0,
        autolink_candidates,
        bracket_pairs: None,
        block_attrs: Attributes::default(),
        rejected_until: 0,
        unclosed_from: NONE,
    };
    p.nodes.push(Node {
        kind: Kind::Root,
        depth: 0,
        parent: NONE,
        prev: NONE,
        next: NONE,
        first: NONE,
        last: NONE,
    });
    if plain_end > 0 {
        p.add_text(0, plain_end);
        p.pos = plain_end;
    }
    p.run();
    let out = p.build(0, false);
    (out, p.block_attrs)
}

/// Renders the inline content of a block straight to HTML, without building
/// [`Inline`] values when every node has a direct rendering; otherwise
/// builds them and renders them like [`crate::render_html_to`]. Only for
/// content without attribute lists, footnotes or highlighting.
pub(crate) fn render_block_inlines<'a>(
    cx: &InlineDoc<'_, 'a, '_>,
    subject: &str,
    scratch: &mut Scratch<'a>,
    out: &mut String,
    mut before: Option<Before<'_>>,
) {
    let (src, refs, opts, html) = (cx.src, cx.refs, cx.opts, cx.html);
    if subject.is_empty() {
        if let Some(before) = before {
            before("", out);
        }
        return;
    }
    let comark = html.style == crate::HtmlStyle::Comark;
    let autolink_candidates = opts.autolinks && has_autolink_candidate(subject);
    let plain_end = subject
        .bytes()
        .position(|b| SPECIAL[b as usize])
        .unwrap_or(subject.len());
    if !autolink_candidates && plain_end == subject.len() {
        if let Some(before) = before {
            before(subject, out);
        }
        direct_text(out, subject, comark);
        return;
    }
    scratch.nodes.clear();
    scratch.nodes.reserve(subject.len() / 4 + 4);
    scratch.delims.clear();
    scratch.brackets.clear();
    let mut p = Parser {
        src,
        subject,
        b: subject.as_bytes(),
        pos: 0,
        refs,
        refs_spent: &mut scratch.refs_spent,
        footnotes: &mut scratch.footnotes,
        opts,
        preview: false,
        nodes: &mut scratch.nodes,
        delims: &mut scratch.delims,
        delim_top: NONE,
        brackets: &mut scratch.brackets,
        html_memo: scan::HtmlMemo::default(),
        tick_runs: None,
        no_title_end: 0,
        autolink_candidates,
        bracket_pairs: None,
        block_attrs: Attributes::default(),
        rejected_until: 0,
        unclosed_from: NONE,
    };
    p.nodes.push(Node {
        kind: Kind::Root,
        depth: 0,
        parent: NONE,
        prev: NONE,
        next: NONE,
        first: NONE,
        last: NONE,
    });
    if plain_end > 0 {
        p.add_text(0, plain_end);
        p.pos = plain_end;
    }
    p.run();
    if p.direct(0) {
        if let Some(before) = before.as_mut() {
            let mut text = String::new();
            plain_text(p.nodes, 0, &mut text);
            before(&text, out);
        }
        let mut w = Direct {
            out,
            html,
            comark,
            autolinks: autolink_candidates,
            run: String::new(),
            src,
        };
        w.children(p.nodes, 0, false);
    } else {
        let inlines = p.build(0, false);
        if let Some(before) = before.as_mut() {
            let mut text = String::new();
            crate::slug::plain_text(&inlines, &mut text);
            before(&text, out);
        }
        crate::html::render_inlines_to(&inlines, html, out, &mut scratch.bindings_spent);
    }
}

/// The text of an inline tree as `slug::plain_text` gives it for the
/// [`Inline`] values that `build` makes of it.
fn plain_text(nodes: &[Node<'_>], parent: usize, out: &mut String) {
    let mut stack = vec![nodes[parent].first];
    while let Some(c) = stack.pop() {
        if c == NONE {
            continue;
        }
        stack.push(nodes[c].next);
        match &nodes[c].kind {
            Kind::Text(t) | Kind::Code(t) => out.push_str(t),
            Kind::SoftBreak | Kind::HardBreak => out.push(' '),
            Kind::Image(_) => {}
            _ => stack.push(nodes[c].first),
        }
    }
}

/// What [`render_block_inlines`] needs of the document.
pub(crate) struct InlineDoc<'c, 'a, 'h> {
    pub(crate) src: &'a str,
    pub(crate) refs: &'c RefMap<'a>,
    pub(crate) opts: &'c Options,
    pub(crate) html: &'c crate::HtmlOptions<'h>,
}

/// Called with the plain text of the content before it is rendered: a
/// heading writes its tag, with the id from that text.
pub(crate) type Before<'f> = &'f mut dyn FnMut(&str, &mut String);

/// Text as the renderer writes it.
fn direct_text(out: &mut String, s: &str, comark: bool) {
    if comark {
        crate::html::escape_text(out, s);
    } else {
        crate::html::escape_html(out, s);
    }
}

impl Parser<'_, '_, '_> {
    /// Whether the subtree under `parent` renders without building it.
    /// Iterative: groups nest without limit.
    fn direct(&self, parent: usize) -> bool {
        let mut stack = vec![self.nodes[parent].first];
        while let Some(mut c) = stack.pop() {
            while c != NONE {
                match &self.nodes[c].kind {
                    Kind::Text(_) | Kind::SoftBreak | Kind::HardBreak | Kind::Code(_) => {}
                    Kind::Emphasis
                    | Kind::Strong
                    | Kind::Strikethrough
                    | Kind::Span
                    | Kind::Group
                    | Kind::Link(_)
                    | Kind::Image(_) => stack.push(self.nodes[c].first),
                    _ => return false,
                }
                c = self.nodes[c].next;
            }
        }
        true
    }
}

/// Writes an inline tree like [`crate::html`]'s renderer writes the
/// [`Inline`] values that `build` makes of it.
struct Direct<'o, 'h, 'a> {
    out: &'o mut String,
    html: &'o crate::HtmlOptions<'h>,
    comark: bool,
    /// Whether text outside links may hold extended autolinks.
    autolinks: bool,
    /// Adjacent text nodes, merged before escaping: Comark's escaping looks
    /// at the byte after `&`.
    run: String,
    src: &'a str,
}

impl Direct<'_, '_, '_> {
    fn children(&mut self, nodes: &[Node<'_>], parent: usize, in_link: bool) {
        // A run of text: a range of the source while it is one slice of it.
        let mut run = Run::None;
        let mut c = nodes[parent].first;
        // Groups being flattened: where to continue after each.
        let mut groups: Vec<usize> = Vec::new();
        loop {
            if c == NONE {
                match groups.pop() {
                    Some(next) => {
                        c = next;
                        continue;
                    }
                    None => break,
                }
            }
            let node = &nodes[c];
            if let Kind::Group = node.kind {
                groups.push(node.next);
                c = node.first;
                continue;
            }
            if let Kind::Text(t) = &node.kind {
                if !t.is_empty() {
                    run = self.add_text(run, t);
                }
                c = node.next;
                continue;
            }
            run = self.flush(run, in_link);
            match &node.kind {
                Kind::SoftBreak => self.out.push('\n'),
                Kind::HardBreak => {
                    self.out.push_str("<br");
                    self.out.push_str(if self.comark { ">" } else { " />" });
                    self.out.push('\n');
                }
                Kind::Code(t) => {
                    self.out.push_str("<code>");
                    direct_text(self.out, t, self.comark);
                    self.out.push_str("</code>");
                }
                Kind::Emphasis => self.element(nodes, c, "em", in_link),
                Kind::Strong => self.element(nodes, c, "strong", in_link),
                Kind::Strikethrough => self.element(nodes, c, "del", in_link),
                Kind::Span => self.element(nodes, c, "span", in_link),
                Kind::Link(link) => {
                    self.out.push_str("<a href=\"");
                    self.url(&link.0, false);
                    self.out.push('"');
                    self.title(&link.1);
                    self.out.push('>');
                    self.children(nodes, c, true);
                    self.out.push_str("</a>");
                }
                Kind::Image(image) => {
                    self.out.push_str("<img src=\"");
                    self.url(&image.0, true);
                    self.out.push('"');
                    if self.comark {
                        self.title(&image.1);
                        self.out.push_str(" alt=\"");
                        alt(self.out, nodes, c);
                        self.out.push_str("\">");
                    } else {
                        self.out.push_str(" alt=\"");
                        alt(self.out, nodes, c);
                        self.out.push('"');
                        self.title(&image.1);
                        self.out.push_str(" />");
                    }
                }
                _ => unreachable!("checked by `Parser::direct`"),
            }
            c = node.next;
        }
        self.flush(run, in_link);
    }

    fn add_text(&mut self, run: Run, t: &str) -> Run {
        let base = self.src.as_ptr() as usize;
        let p = t.as_ptr() as usize;
        let in_src = p >= base && p + t.len() <= base + self.src.len();
        let (s, e) = (p.wrapping_sub(base), p.wrapping_sub(base) + t.len());
        match run {
            Run::None if in_src => Run::Src(s, e),
            Run::Src(a, b) if in_src && s == b => Run::Src(a, e),
            Run::None => {
                self.run.clear();
                self.run.push_str(t);
                Run::Owned
            }
            Run::Src(a, b) => {
                self.run.clear();
                self.run.push_str(&self.src[a..b]);
                self.run.push_str(t);
                Run::Owned
            }
            Run::Owned => {
                self.run.push_str(t);
                Run::Owned
            }
        }
    }

    fn flush(&mut self, run: Run, in_link: bool) -> Run {
        match run {
            Run::None => {}
            Run::Src(a, b) => {
                let src = self.src;
                self.write_text(&src[a..b], in_link);
            }
            Run::Owned => {
                let text = std::mem::take(&mut self.run);
                self.write_text(&text, in_link);
                self.run = text;
            }
        }
        Run::None
    }

    fn write_text(&mut self, text: &str, in_link: bool) {
        if self.autolinks && !in_link && crate::autolink::has_candidate(text) {
            self.autolinked(text);
        } else {
            direct_text(self.out, text, self.comark);
        }
    }

    /// Text with its extended autolinks, as `autolink::extend` splits it.
    fn autolinked(&mut self, text: &str) {
        let b = text.as_bytes();
        let (mut done, mut i) = (0, 0);
        while i < b.len() {
            let Some((start, end, prefix, _)) = crate::autolink::at(b, i, done) else {
                i += 1;
                continue;
            };
            if start > done {
                direct_text(self.out, &text[done..start], self.comark);
            }
            let label = &text[start..end];
            self.out.push_str("<a href=\"");
            if prefix.is_empty() {
                self.url(label, false);
            } else {
                self.url(&format!("{prefix}{label}"), false);
            }
            self.out.push_str("\">");
            direct_text(self.out, label, self.comark);
            self.out.push_str("</a>");
            done = end;
            i = end;
        }
        if done < b.len() {
            direct_text(self.out, &text[done..], self.comark);
        }
    }

    fn element(&mut self, nodes: &[Node<'_>], c: usize, tag: &str, in_link: bool) {
        self.out.push('<');
        self.out.push_str(tag);
        self.out.push('>');
        self.children(nodes, c, in_link);
        self.out.push_str("</");
        self.out.push_str(tag);
        self.out.push('>');
    }

    fn url(&mut self, url: &str, image: bool) {
        if self.html.dangerous_urls || crate::html::is_safe_url(url, image) {
            crate::html::escape_href(self.out, url);
        }
    }

    fn title(&mut self, title: &str) {
        if !title.is_empty() {
            self.out.push_str(" title=\"");
            crate::html::escape_html(self.out, title);
            self.out.push('"');
        }
    }
}

#[derive(Clone, Copy)]
enum Run {
    None,
    Src(usize, usize),
    Owned,
}

/// An image's alt text, like the renderer's `alt_text`. Iterative: groups
/// nest without limit.
fn alt(out: &mut String, nodes: &[Node<'_>], parent: usize) {
    let mut stack = vec![nodes[parent].first];
    while let Some(c) = stack.pop() {
        if c == NONE {
            continue;
        }
        stack.push(nodes[c].next);
        match &nodes[c].kind {
            Kind::Text(t) | Kind::Code(t) => crate::html::escape_html(out, t),
            Kind::SoftBreak | Kind::HardBreak => out.push('\n'),
            _ => stack.push(nodes[c].first),
        }
    }
}

/// Whether `s` contains `@`, `://` or `www.`, the only places where an
/// extended autolink can start. Below 20 bytes the standard library's
/// vectorized substring search does not apply, and the setup of its generic
/// search costs more than one pass over the bytes.
fn has_autolink_candidate(s: &str) -> bool {
    if s.len() >= 20 {
        return s.contains('@') || s.contains("://") || s.contains("www.");
    }
    let b = s.as_bytes();
    (0..b.len()).any(|i| match b[i] {
        b'@' => true,
        b':' => b[i + 1..].starts_with(b"//"),
        b'w' => b[i + 1..].starts_with(b"ww."),
        _ => false,
    })
}

/// Inline parser buffers kept between documents on a thread, so that
/// converting many short documents does not allocate them again each time.
#[derive(Default)]
struct Spare {
    nodes: Vec<Node<'static>>,
    delims: Vec<Delim>,
    brackets: Vec<Bracket>,
}

thread_local! {
    static SPARE: std::cell::Cell<Option<Spare>> = const { std::cell::Cell::new(None) };
}

/// Buffers above this many bytes are freed rather than kept for the next
/// document, so a thread does not hold on to the memory of a huge one.
const SPARE_LIMIT: usize = 64 * 1024;

/// An empty vector with the allocation of `v`, for another lifetime of the
/// same type. In-place collection keeps the allocation, since the layouts
/// are the same.
fn relifetime<'b>(mut v: Vec<Node<'_>>) -> Vec<Node<'b>> {
    v.clear();
    v.into_iter().map(|_| unreachable!()).collect()
}

impl Scratch<'_> {
    /// Scratch buffers, reusing the ones the last document on this thread
    /// left behind.
    pub(crate) fn new() -> Self {
        let spare = SPARE.with(|s| s.take()).unwrap_or_default();
        Scratch {
            nodes: relifetime(spare.nodes),
            delims: spare.delims,
            brackets: spare.brackets,
            footnotes: Footnotes::default(),
            refs_spent: 0,
            bindings_spent: 0,
        }
    }

    /// Leaves the buffers for the next document on this thread.
    pub(crate) fn recycle(&mut self) {
        let nodes = std::mem::take(&mut self.nodes);
        if nodes.capacity() * std::mem::size_of::<Node<'_>>() > SPARE_LIMIT {
            return;
        }
        let mut delims = std::mem::take(&mut self.delims);
        let mut brackets = std::mem::take(&mut self.brackets);
        delims.clear();
        brackets.clear();
        delims.shrink_to(SPARE_LIMIT / std::mem::size_of::<Delim>());
        brackets.shrink_to(SPARE_LIMIT / std::mem::size_of::<Bracket>());
        SPARE.with(|s| {
            s.set(Some(Spare {
                nodes: relifetime(nodes),
                delims,
                brackets,
            }))
        });
    }
}

/// State kept between the inline parses of a document: reused buffers and
/// footnote numbering.
#[derive(Default)]
pub(crate) struct Scratch<'a> {
    nodes: Vec<Node<'a>>,
    delims: Vec<Delim>,
    brackets: Vec<Bracket>,
    pub(crate) footnotes: Footnotes<'a>,
    /// The bytes of the link definitions copied by references so far.
    pub(crate) refs_spent: usize,
    /// What the bindings rendered directly copied so far (`Renderer::spent`).
    pub(crate) bindings_spent: usize,
}

/// Footnote definitions and the order in which they are referenced.
#[derive(Default)]
pub(crate) struct Footnotes<'a> {
    /// Content of each definition, by label.
    pub(crate) defs: FootnoteDefs<'a>,
    /// Referenced labels in order, with their reference count.
    pub(crate) used: Vec<(Cow<'a, str>, u32)>,
}

pub(crate) type FootnoteDefs<'a> = HashMap<Cow<'a, str>, FootnoteDef<'a>>;

#[derive(Clone)]
pub(crate) struct FootnoteDef<'a> {
    pub(crate) content: Cow<'a, str>,
    /// Position in `Footnotes::used`, assigned on the first reference.
    reference: Option<usize>,
}

impl<'a> FootnoteDef<'a> {
    pub(crate) fn new(content: Cow<'a, str>) -> Self {
        Self {
            content,
            reference: None,
        }
    }
}

impl<'a> Footnotes<'a> {
    pub(crate) fn clear_references(&mut self) {
        for (label, _) in self.used.drain(..) {
            self.defs.get_mut(label.as_ref()).unwrap().reference = None;
        }
    }

    /// Records a defined reference. Returns `(label, index, occurrence)` with
    /// a 1-based index and occurrence.
    fn reference(&mut self, src: &'a str, label: &str) -> Option<(Cow<'a, str>, u32, u32)> {
        let def = self.defs.get_mut(label)?;
        let label = to_cow(src, label);
        let pos = *def.reference.get_or_insert_with(|| {
            self.used.push((label.clone(), 0));
            self.used.len() - 1
        });
        self.used[pos].1 += 1;
        Some((label, pos as u32 + 1, self.used[pos].1))
    }
}

/// Parses a single-line footnote definition `[^label]: text` at the start of
/// `text`. Returns the number of bytes consumed, or 0.
pub(crate) fn parse_footnote_def<'a>(
    src: &'a str,
    text: &str,
    defs: &mut FootnoteDefs<'a>,
) -> usize {
    let b = text.as_bytes();
    if !text.starts_with("[^") {
        return 0;
    }
    let mut i = 2;
    while i < b.len() && !matches!(b[i], b']' | b' ' | b'\t' | b'\n' | b'\r') {
        i += 1;
    }
    if i == 2 || !text[i..].starts_with("]:") {
        return 0;
    }
    let label = &text[2..i];
    let start = i + 2;
    let end = text[start..].find('\n').map_or(b.len(), |p| start + p);
    let content = text[start..end].trim_matches([' ', '\t']);
    // Like Comark, a later definition replaces an earlier one.
    defs.insert(to_cow(src, label), FootnoteDef::new(to_cow(src, content)));
    (end + 1).min(b.len())
}

impl<'a, 's, 'r> Parser<'a, 's, 'r> {
    fn run(&mut self) {
        let len = self.b.len();
        while self.pos < len {
            let c = self.b[self.pos];
            let handled = match c {
                b'\n' => self.newline(),
                b'\\' => self.backslash(),
                b'`' => self.backticks(),
                b'*' | b'_' => self.delim(c),
                b'~' if self.opts.strikethrough => self.delim(c),
                b'[' => {
                    let node = self.add_text(self.pos, self.pos + 1);
                    let (kind, close) = self.bracket_kind(self.pos);
                    self.add_bracket(node, self.pos, kind, close);
                    self.pos += 1;
                    true
                }
                b'!' => self.bang(),
                b']' => self.close_bracket(),
                b'<' => self.autolink_or_html(),
                b'&' => self.entity(),
                b':' if self.opts.components => self.inline_component(),
                b'{' if self.opts.attributes => self.attributes(),
                _ => self.string(),
            };
            if !handled {
                self.add_text(self.pos, self.pos + 1);
                self.pos += 1;
            }
        }
        if self.opts.components || self.preview {
            self.close_open_brackets();
        }
        self.process_emphasis(NONE, self.preview);
    }

    // ----- arena -----

    fn new_node(&mut self, kind: Kind<'a>) -> usize {
        self.nodes.push(Node {
            kind,
            depth: 0,
            parent: NONE,
            prev: NONE,
            next: NONE,
            first: NONE,
            last: NONE,
        });
        self.nodes.len() - 1
    }

    fn append_child(&mut self, parent: usize, child: usize) {
        let last = self.nodes[parent].last;
        self.nodes[child].parent = parent;
        self.nodes[child].prev = last;
        self.nodes[child].next = NONE;
        if last == NONE {
            self.nodes[parent].first = child;
        } else {
            self.nodes[last].next = child;
        }
        self.nodes[parent].last = child;
    }

    fn append(&mut self, kind: Kind<'a>) -> usize {
        let n = self.new_node(kind);
        self.append_child(0, n);
        n
    }

    fn unlink(&mut self, n: usize) {
        let Node {
            parent, prev, next, ..
        } = self.nodes[n];
        if prev != NONE {
            self.nodes[prev].next = next;
        } else if parent != NONE {
            self.nodes[parent].first = next;
        }
        if next != NONE {
            self.nodes[next].prev = prev;
        } else if parent != NONE {
            self.nodes[parent].last = prev;
        }
        self.nodes[n].parent = NONE;
        self.nodes[n].prev = NONE;
        self.nodes[n].next = NONE;
    }

    fn insert_after(&mut self, n: usize, sibling: usize) {
        let next = self.nodes[n].next;
        let parent = self.nodes[n].parent;
        self.nodes[sibling].next = next;
        self.nodes[sibling].prev = n;
        self.nodes[sibling].parent = parent;
        self.nodes[n].next = sibling;
        if next != NONE {
            self.nodes[next].prev = sibling;
        } else if parent != NONE {
            self.nodes[parent].last = sibling;
        }
    }

    /// Moves the siblings following `from` into `container`.
    fn adopt_following(&mut self, from: usize, until: usize, container: usize) {
        let mut tmp = self.nodes[from].next;
        let mut depth = 0;
        while tmp != NONE && tmp != until {
            let next = self.nodes[tmp].next;
            depth = depth.max(self.nodes[tmp].depth);
            self.unlink(tmp);
            self.append_child(container, tmp);
            tmp = next;
        }
        if depth >= MAX_INLINE_DEPTH {
            // Too deep: keep the children but drop this level of nesting.
            self.nodes[container].kind = Kind::Group;
            self.nodes[container].depth = depth;
        } else {
            self.nodes[container].depth = depth + 1;
        }
    }

    #[inline]
    fn cow(&self, start: usize, end: usize) -> Cow<'a, str> {
        to_cow(self.src, &self.subject[start..end])
    }

    fn add_text(&mut self, start: usize, end: usize) -> usize {
        let t = self.cow(start, end);
        self.append(Kind::Text(t))
    }

    // ----- inline constructs -----

    fn string(&mut self) -> bool {
        let start = self.pos;
        let mut end = start + 1;
        while end < self.b.len() && !SPECIAL[self.b[end] as usize] {
            end += 1;
        }
        self.add_text(start, end);
        self.pos = end;
        true
    }

    fn skip_line_start_spaces(&mut self) {
        while self.pos < self.b.len() && matches!(self.b[self.pos], b' ' | b'\t') {
            self.pos += 1;
        }
    }

    fn newline(&mut self) -> bool {
        self.pos += 1;
        let last = self.nodes[0].last;
        let mut hard = false;
        if last != NONE {
            if let Kind::Text(t) = &mut self.nodes[last].kind {
                let trimmed = t.trim_end_matches(' ');
                let removed = t.len() - trimmed.len();
                if removed > 0 {
                    hard = removed >= 2;
                    trim_cow_end(t, removed);
                }
            }
        }
        self.append(if hard {
            Kind::HardBreak
        } else {
            Kind::SoftBreak
        });
        self.skip_line_start_spaces();
        true
    }

    fn backslash(&mut self) -> bool {
        let next = self.b.get(self.pos + 1).copied();
        match next {
            Some(b'\n') => {
                self.pos += 2;
                self.append(Kind::HardBreak);
                self.skip_line_start_spaces();
            }
            Some(c) if c.is_ascii_punctuation() => {
                self.add_text(self.pos + 1, self.pos + 2);
                self.pos += 2;
            }
            _ => {
                self.add_text(self.pos, self.pos + 1);
                self.pos += 1;
            }
        }
        true
    }

    fn backticks(&mut self) -> bool {
        let start = self.pos;
        let b = self.b;
        let after = start + b[start..].iter().take_while(|&&c| c == b'`').count();
        let n = after - start;
        if self.tick_runs.is_none() {
            match next_tick_run(b, after) {
                Some((close, end)) if end - close == n => {
                    self.finish_code_span(after, close, end);
                    return true;
                }
                None => {
                    if self.preview && after < b.len() {
                        self.finish_code_span(after, b.len(), b.len());
                    } else {
                        self.add_text(start, after);
                        self.pos = after;
                    }
                    return true;
                }
                // Mixed run lengths need the index to bound failed searches.
                Some(_) => {}
            }
        }
        let runs = self.tick_runs.get_or_insert_with(|| {
            let mut runs = HashMap::new();
            let mut i = after;
            while let Some((run_start, run_end)) = next_tick_run(b, i) {
                runs.insert(run_end - run_start, run_start);
                i = run_end;
            }
            runs
        });
        if runs.get(&n).is_some_and(|&last| last > start) {
            let mut i = after;
            while let Some((run_start, run_end)) = next_tick_run(b, i) {
                if run_end - run_start == n {
                    self.finish_code_span(after, run_start, run_end);
                    return true;
                }
                i = run_end;
            }
        }
        if self.preview && after < b.len() {
            let trailing = b[after..].iter().rev().take_while(|&&c| c == b'`').count();
            let end = if trailing < n {
                b.len() - trailing
            } else {
                b.len()
            };
            self.finish_code_span(after, end, b.len());
        } else {
            self.add_text(start, after);
            self.pos = after;
        }
        true
    }

    fn finish_code_span(&mut self, start: usize, close: usize, end: usize) {
        let mut raw = &self.subject[start..close];
        let b = raw.as_bytes();
        let is_space = |c| matches!(c, b' ' | b'\n');
        if b.len() >= 2
            && is_space(b[0])
            && is_space(b[b.len() - 1])
            && b.iter().any(|&c| !is_space(c))
        {
            raw = &raw[1..raw.len() - 1];
        }
        let content = if raw.contains('\n') {
            Cow::Owned(raw.replace('\n', " "))
        } else {
            to_cow(self.src, raw)
        };
        self.append(Kind::Code(content));
        self.pos = end;
    }

    fn delim(&mut self, c: u8) -> bool {
        let start = self.pos;
        let b = self.b;
        let mut end = start;
        while end < b.len() && b[end] == c {
            end += 1;
        }
        let n = end - start;
        let before = if start == 0 {
            '\n'
        } else {
            char_before(self.subject, start).unwrap_or('\n')
        };
        let after = char_at(self.subject, end).unwrap_or('\n');
        let after_ws = is_whitespace(after);
        let after_punct = is_punctuation(after);
        let before_ws = is_whitespace(before);
        let before_punct = is_punctuation(before);
        let left = !after_ws && (!after_punct || before_ws || before_punct);
        let right = !before_ws && (!before_punct || after_ws || after_punct);
        let (can_open, can_close) = if c == b'_' {
            (
                left && (!right || before_punct),
                right && (!left || after_punct),
            )
        } else {
            (left, right)
        };
        let node = self.add_text(start, end);
        self.pos = end;
        if (can_open || can_close) && !(c == b'~' && n > 2) {
            let d = self.delims.len();
            self.delims.push(Delim {
                ch: c,
                num: n,
                orig: n,
                node,
                prev: self.delim_top,
                next: NONE,
                can_open,
                can_close,
            });
            if self.delim_top != NONE {
                self.delims[self.delim_top].next = d;
            }
            self.delim_top = d;
        }
        true
    }

    fn remove_delim(&mut self, d: usize) {
        let Delim { prev, next, .. } = self.delims[d];
        if prev != NONE {
            self.delims[prev].next = next;
        }
        if next != NONE {
            self.delims[next].prev = prev;
        } else {
            self.delim_top = prev;
        }
    }

    fn process_emphasis(&mut self, bottom: usize, preview: bool) {
        let mut openers_bottom = [bottom; 16];
        let mut closer = self.delim_top;
        while closer != NONE && self.delims[closer].prev != bottom {
            closer = self.delims[closer].prev;
        }
        while closer != NONE {
            let cd = &self.delims[closer];
            if !cd.can_close {
                closer = cd.next;
                continue;
            }
            let ch = cd.ch;
            let bottom_index = match ch {
                b'_' => usize::from(cd.can_open) * 3 + cd.orig % 3,
                b'*' => 6 + usize::from(cd.can_open) * 3 + cd.orig % 3,
                _ => 12 + cd.num.min(2),
            };
            let mut opener = cd.prev;
            let mut found = false;
            let mut extend_closer = false;
            while opener != NONE && opener != bottom && opener != openers_bottom[bottom_index] {
                let od = &self.delims[opener];
                let cd = &self.delims[closer];
                if od.ch == ch && od.can_open {
                    if preview
                        && cd.num == cd.orig
                        && od.num > cd.num
                        && od.num <= 3
                        && self.nodes[cd.node].next == NONE
                    {
                        found = true;
                        extend_closer = true;
                        break;
                    }
                    if ch == b'~' {
                        if od.num == cd.num {
                            found = true;
                            break;
                        }
                    } else {
                        let odd_match = (cd.can_open || od.can_close)
                            && !cd.orig.is_multiple_of(3)
                            && (od.orig + cd.orig).is_multiple_of(3);
                        if !odd_match {
                            found = true;
                            break;
                        }
                    }
                }
                opener = od.prev;
            }
            let old_closer = closer;
            if found {
                let use_delims = if ch == b'~' {
                    self.delims[closer].num
                } else if self.delims[closer].num >= 2 && self.delims[opener].num >= 2 {
                    2
                } else {
                    1
                };
                let opener_node = self.delims[opener].node;
                let closer_node = self.delims[closer].node;
                if extend_closer {
                    let width = self.delims[opener].num;
                    self.delims[opener].num = 0;
                    self.delims[closer].num = 0;
                    self.wrap_emphasis(opener_node, closer_node, ch, width.min(2));
                    if width == 3 {
                        self.wrap_emphasis(opener_node, closer_node, ch, 1);
                    }
                } else {
                    self.delims[opener].num -= use_delims;
                    self.delims[closer].num -= use_delims;
                    for n in [opener_node, closer_node] {
                        if let Kind::Text(t) = &mut self.nodes[n].kind {
                            trim_cow_end(t, use_delims);
                        }
                    }
                    self.wrap_emphasis(opener_node, closer_node, ch, use_delims);
                }
                // Remove the delimiters between the opener and the closer.
                if self.delims[opener].next != closer {
                    self.delims[opener].next = closer;
                    self.delims[closer].prev = opener;
                }
                if self.delims[opener].num == 0 {
                    self.unlink(opener_node);
                    self.remove_delim(opener);
                }
                if self.delims[closer].num == 0 {
                    self.unlink(closer_node);
                    let next = self.delims[closer].next;
                    self.remove_delim(closer);
                    closer = next;
                }
            } else {
                closer = self.delims[closer].next;
                openers_bottom[bottom_index] = self.delims[old_closer].prev;
                if !self.delims[old_closer].can_open {
                    self.remove_delim(old_closer);
                }
            }
        }
        while self.delim_top != NONE && self.delim_top != bottom {
            let opener = self.delim_top;
            if preview {
                self.complete_emphasis(opener);
            }
            self.remove_delim(opener);
        }
    }

    fn wrap_emphasis(&mut self, opener: usize, until: usize, ch: u8, width: usize) {
        let kind = match (ch, width) {
            (b'~', _) => Kind::Strikethrough,
            (_, 1) => Kind::Emphasis,
            _ => Kind::Strong,
        };
        let emphasis = self.new_node(kind);
        self.adopt_following(opener, until, emphasis);
        self.insert_after(opener, emphasis);
    }

    fn complete_emphasis(&mut self, opener: usize) {
        let Delim {
            ch,
            node,
            can_open,
            mut num,
            ..
        } = self.delims[opener];
        if !can_open || (ch == b'~' && num == 1) || self.nodes[node].next == NONE {
            return;
        }
        while num > 0 && self.nodes[self.nodes[node].next].depth < MAX_INLINE_DEPTH {
            let width = num.min(2);
            num -= width;
            if let Kind::Text(text) = &mut self.nodes[node].kind {
                trim_cow_end(text, width);
            }
            self.wrap_emphasis(node, NONE, ch, width);
        }
        if num == 0 {
            self.unlink(node);
        }
    }
    fn add_bracket(&mut self, node: usize, index: usize, kind: BracketKind, close: usize) {
        let b = self.b;
        let link_text = kind == BracketKind::Link
            && close != NONE
            && matches!(b.get(close + 1), Some(b'(' | b'['));
        let mut in_link_text = link_text;
        if let Some(top) = self.brackets.last_mut() {
            top.bracket_after = true;
            in_link_text |= top.in_link_text;
        }
        self.brackets.push(Bracket {
            in_link_text,
            node,
            prev_delim: self.delim_top,
            index,
            kind,
            close,
            active: true,
            bracket_after: false,
        });
    }

    /// The `]` matching the `[` at `open`, like Comark's
    /// `findClosingBracket`: escapes are skipped and nested pairs counted.
    fn matching_bracket(&mut self, open: usize) -> usize {
        let b = self.b;
        let pairs = self.bracket_pairs.get_or_insert_with(|| {
            let mut pairs = Vec::new();
            let mut stack = Vec::new();
            let mut i = 0;
            while i < b.len() {
                if i + 8 <= b.len()
                    && !has_bracket_or_backslash(u64::from_le_bytes(
                        b[i..i + 8].try_into().unwrap(),
                    ))
                {
                    i += 8;
                    continue;
                }
                match b[i] {
                    b'\\' => i += 1,
                    b'[' => stack.push(i),
                    b']' => {
                        if let Some(o) = stack.pop() {
                            pairs.push((o, i));
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            pairs.sort_unstable();
            pairs
        });
        match pairs.binary_search_by_key(&open, |p| p.0) {
            Ok(i) => pairs[i].1,
            Err(_) => NONE,
        }
    }

    /// Whether the `[` at `pos` opens a Comark span or a link.
    fn bracket_kind(&mut self, pos: usize) -> (BracketKind, usize) {
        if !self.opts.components {
            return (BracketKind::Link, NONE);
        }
        let close = self.matching_bracket(pos);
        let b = self.b;
        let next = if close == NONE {
            None
        } else {
            b.get(close + 1).copied()
        };
        let adjacent_footnote =
            next == Some(b'[') && b.get(pos + 1) == Some(&b'^') && b.get(close + 2) == Some(&b'^');
        if matches!(next, Some(b'(' | b'[')) && !adjacent_footnote {
            return (BracketKind::Link, close);
        }
        // Inside link text, only `[text]{attrs}` is a span.
        if next != Some(b'{') && self.brackets.last().is_some_and(|br| br.in_link_text) {
            return (BracketKind::Link, close);
        }
        (BracketKind::Span, close)
    }

    fn close_open_brackets(&mut self) {
        while let Some(opener) = self.brackets.pop() {
            let kind = match opener.kind {
                BracketKind::Component if self.preview => self.component_kind(opener.node),
                BracketKind::Link | BracketKind::Image | BracketKind::Span
                    if self.preview && opener.active && self.nodes[opener.node].next != NONE =>
                {
                    Kind::Group
                }
                BracketKind::Span if !self.preview && opener.close == NONE => Kind::Span,
                _ => continue,
            };
            self.wrap_bracket(opener, kind, self.preview);
        }
    }

    fn component_kind(&self, opener: usize) -> Kind<'a> {
        let Kind::Text(text) = &self.nodes[opener].kind else {
            unreachable!()
        };
        // The opener text is `:name[`.
        Kind::Component(match text {
            Cow::Borrowed(s) => Cow::Borrowed(&s[1..s.len() - 1]),
            Cow::Owned(s) => Cow::Owned(s[1..s.len() - 1].to_owned()),
        })
    }

    /// Makes the content after a bracket opener the children of a new node.
    fn wrap_bracket(&mut self, opener: Bracket, kind: Kind<'a>, preview: bool) {
        let node = self.new_node(kind);
        self.process_emphasis(opener.prev_delim, preview);
        self.adopt_following(opener.node, NONE, node);
        self.insert_after(opener.node, node);
        self.unlink(opener.node);
    }

    /// `:name`, `:name[content]`.
    fn inline_component(&mut self) -> bool {
        let start = self.pos;
        let b = self.b;
        if !inline_component_boundary(&self.subject[..start]) {
            return false;
        }
        let name_start = start + 1;
        if !b
            .get(name_start)
            .is_some_and(|&c| c.is_ascii_alphabetic() || c == b'$')
        {
            return false;
        }
        let mut end = name_start;
        while end < b.len()
            && (b[end].is_ascii_alphanumeric() || matches!(b[end], b'_' | b'$' | b'-'))
        {
            end += 1;
        }
        if b.get(end) == Some(&b'[') {
            let close = self.matching_bracket(end);
            if close != NONE || self.preview {
                // The opener stays a text node until its bracket closes.
                let node = self.add_text(start, end + 1);
                self.add_bracket(node, end, BracketKind::Component, close);
                self.pos = end + 1;
                return true;
            }
        }
        let name = self.cow(name_start, end);
        self.append(Kind::Component(name));
        self.pos = end;
        true
    }

    /// `{.class #id key="value"}` after an element or at the end of a line.
    fn attributes(&mut self) -> bool {
        let start = self.pos;
        let b = self.b;
        // Template syntax: `{{ x }}`, `${ x }`.
        if b.get(start + 1) == Some(&b'{') || (start > 0 && matches!(b[start - 1], b'{' | b'$')) {
            return false;
        }
        let last = self.nodes[0].last;
        let after_closer = last != NONE
            && self.delim_top != NONE
            && self.delims[self.delim_top].node == last
            && self.delims[self.delim_top].can_close;
        let after_text = last == NONE
            || matches!(
                self.nodes[last].kind,
                Kind::Text(_) | Kind::SoftBreak | Kind::HardBreak
            );
        let plain = after_text && !after_closer;
        if plain && start < self.rejected_until {
            return false;
        }
        if start > self.unclosed_from {
            return false;
        }
        let Some(props) = crate::props::search(self.src, self.subject, start) else {
            return false;
        };
        if !props.closed {
            self.unclosed_from = self.unclosed_from.min(start);
            if plain && (!self.preview || props.attrs.is_empty()) {
                return false;
            }
        }
        let end = props.end;
        if plain {
            let mut j = end;
            while j < b.len() && matches!(b[j], b' ' | b'\t') {
                j += 1;
            }
            if j < b.len() && b[j] != b'\n' {
                self.rejected_until = end;
                return false;
            }
        }
        self.append(Kind::Attrs(Box::new(PendingAttrs {
            attrs: props.attrs,
            start,
            end,
            after_text: plain,
        })));
        self.pos = end;
        true
    }

    fn bang(&mut self) -> bool {
        if self.b.get(self.pos + 1) == Some(&b'[')
            && !(self.opts.components
                && matches!(self.bracket_kind(self.pos + 1), (BracketKind::Span, close)
                    if !self.preview || (close != NONE && close + 1 < self.b.len())))
        {
            let node = self.add_text(self.pos, self.pos + 2);
            self.add_bracket(node, self.pos + 1, BracketKind::Image, NONE);
            self.pos += 2;
        } else {
            self.add_text(self.pos, self.pos + 1);
            self.pos += 1;
        }
        true
    }

    /// Tries `(destination "title")` at `pos` (at `(`).
    fn inline_link(&mut self, pos: usize) -> Option<(Cow<'a, str>, Cow<'a, str>, usize)> {
        let b = self.b;
        let p = scan::spnl(b, pos + 1);
        let (ds, de, after_dest) = scan::link_destination(b, p)?;
        let p = scan::spnl(b, after_dest);
        let mut title = None;
        let mut end = p;
        if p > after_dest {
            let quote = match b.get(p) {
                Some(b'"') => 1,
                Some(b'\'') => 2,
                _ => 0,
            };
            if self.no_title_end & quote == 0 {
                match scan::link_title(b, p) {
                    Some((ts, te, after_title)) => {
                        title = Some((ts, te));
                        end = scan::spnl(b, after_title);
                    }
                    // An unterminated quoted title runs to the end of the
                    // subject; remember it to stay linear.
                    None => self.no_title_end |= quote,
                }
            }
        }
        if b.get(end) != Some(&b')') {
            return None;
        }
        let url = lift(self.src, unescape(&self.subject[ds..de]));
        let title = title.map_or(Cow::Borrowed(""), |(ts, te)| {
            lift(self.src, unescape(&self.subject[ts..te]))
        });
        Some((url, title, end + 1))
    }

    /// Whether a failed inline link could still be completed by more input.
    fn incomplete_link_destination(&self, pos: usize) -> bool {
        let b = self.b;
        let start = scan::spnl(b, pos + 1);
        if start == b.len() {
            return true;
        }
        if let Some((_, _, after_dest)) = scan::link_destination(b, start) {
            let title = scan::spnl(b, after_dest);
            if title == b.len() {
                return true;
            }
            if title == after_dest {
                return false;
            }
            let close = match b[title] {
                b'"' | b'\'' => b[title],
                b'(' => b')',
                _ => return false,
            };
            let mut i = title + 1;
            while i < b.len() {
                match b[i] {
                    b'\\' if i + 1 < b.len() => i += 2,
                    c if c == close => return scan::spnl(b, i + 1) == b.len(),
                    b'(' if close == b')' => return false,
                    _ => i += 1,
                }
            }
            return true;
        }
        // A destination scanner failure may mean an unfinished <...> or
        // parenthesis group, or invalid syntax that should stay visible.
        let angle = b[start] == b'<';
        let mut i = start + usize::from(angle);
        let mut depth = 0;
        while i < b.len() {
            match b[i] {
                b'\\' if b.get(i + 1).is_some_and(u8::is_ascii_punctuation) => i += 2,
                b'<' | b'>' | b'\n' | b'\r' if angle => return false,
                b'(' if !angle => {
                    depth += 1;
                    if depth > 32 {
                        return false;
                    }
                    i += 1;
                }
                b')' if !angle => {
                    if depth == 0 {
                        return false;
                    }
                    depth -= 1;
                    i += 1;
                }
                c if !angle && (c <= b' ' || c == 0x7f) => return false,
                _ => i += 1,
            }
        }
        true
    }

    fn incomplete_reference_label(&self, pos: usize) -> bool {
        if self.b.get(pos) != Some(&b'[') || self.b.len() - pos > 1 + 999 {
            return false;
        }
        let mut i = pos + 1;
        while i < self.b.len() {
            match self.b[i] {
                b'\\' if i + 1 < self.b.len() => i += 2,
                b'[' | b']' => return false,
                _ => i += 1,
            }
        }
        true
    }

    fn close_bracket(&mut self) -> bool {
        self.pos += 1;
        let start = self.pos;
        let Some(opener) = self.brackets.last() else {
            self.add_text(start - 1, start);
            return true;
        };
        if !opener.active {
            self.add_text(start - 1, start);
            self.brackets.pop();
            return true;
        }
        let image = opener.kind == BracketKind::Image;
        if matches!(opener.kind, BracketKind::Span | BracketKind::Component) {
            if opener.close == start - 1 {
                if opener.kind == BracketKind::Span
                    && self.opts.footnotes
                    && self.footnote_ref(start)
                {
                    return true;
                }
                let opener = self.brackets.pop().unwrap();
                let kind = if opener.kind == BracketKind::Span {
                    Kind::Span
                } else {
                    self.component_kind(opener.node)
                };
                self.wrap_bracket(opener, kind, false);
                self.pos = start;
                return true;
            }
            if opener.kind == BracketKind::Component {
                // Brackets nested differently than Comark sees them: the
                // opener stays text.
                self.brackets.pop();
                self.add_text(start - 1, start);
                return true;
            }
        }
        let mut target = None;
        if self.b.get(start) == Some(&b'(') {
            if let Some((url, title, end)) = self.inline_link(start) {
                target = Some((url, title));
                self.pos = end;
            }
        }
        if target.is_none() && self.opts.footnotes && !image && self.footnote_ref(start) {
            return true;
        }
        if target.is_none()
            && self.preview
            && match self.b.get(start) {
                Some(b'(') => self.incomplete_link_destination(start),
                Some(b'[') => self.incomplete_reference_label(start),
                _ => false,
            }
        {
            let opener = self.brackets.pop().unwrap();
            self.wrap_bracket(opener, Kind::Group, true);
            self.pos = self.b.len();
            return true;
        }
        if target.is_none() {
            let opener = self.brackets.last().unwrap();
            let label = match scan::link_label(self.b, start) {
                Some(end) if end - start > 2 => {
                    self.pos = end;
                    Some(&self.subject[start + 1..end - 1])
                }
                Some(end) => {
                    self.pos = end;
                    (!opener.bracket_after).then(|| &self.subject[opener.index + 1..start - 1])
                }
                None => (!opener.bracket_after).then(|| &self.subject[opener.index + 1..start - 1]),
            };
            if let Some(label) = label.filter(|l| l.len() <= 4 * 999) {
                if let Some(def) = self.refs.get(&normalize_label(label)) {
                    // Past the limit, a reference stays text, as in cmark.
                    let spent = *self.refs_spent + def.url.len() + def.title.len();
                    if spent <= crate::html::copy_limit(self.src.len()) {
                        *self.refs_spent = spent;
                        target = Some((def.url.clone(), def.title.clone()));
                    }
                }
            }
        }
        let Some((url, title)) = target else {
            let opener = self.brackets.pop().unwrap();
            if self.preview && image && start == self.b.len() {
                self.wrap_bracket(opener, Kind::Group, true);
                return true;
            }
            self.pos = start;
            self.add_text(start - 1, start);
            return true;
        };
        let opener = self.brackets.pop().unwrap();
        let kind = if image {
            Kind::Image(Box::new((url, title)))
        } else {
            Kind::Link(Box::new((url, title, LinkKind::Normal)))
        };
        let link = self.new_node(kind);
        self.adopt_following(opener.node, NONE, link);
        self.append_child(0, link);
        self.process_emphasis(opener.prev_delim, false);
        self.unlink(opener.node);
        if !image {
            for b in self.brackets.iter_mut() {
                if b.kind == BracketKind::Link {
                    b.active = false;
                }
                b.in_link_text = false;
            }
        }
        true
    }

    /// Tries a footnote reference `[^label]` ending just before `start`.
    fn footnote_ref(&mut self, start: usize) -> bool {
        let opener = self.brackets.last().unwrap();
        let inner = &self.subject[opener.index + 1..start - 1];
        let Some(label) = inner.strip_prefix('^') else {
            return false;
        };
        if label.is_empty()
            || label
                .bytes()
                .any(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'[' | b']'))
        {
            return false;
        }
        let Some((label, index, occurrence)) = self.footnotes.reference(self.src, label) else {
            return false;
        };
        let opener = self.brackets.pop().unwrap();
        let node = self.new_node(Kind::FootnoteRef(label, index, occurrence));
        self.adopt_following(opener.node, NONE, node);
        self.append_child(0, node);
        self.process_emphasis(opener.prev_delim, false);
        self.unlink(opener.node);
        self.pos = start;
        true
    }

    fn autolink_or_html(&mut self) -> bool {
        let start = self.pos;
        if let Some(end) = scan::uri_autolink(self.b, start) {
            let url = self.cow(start + 1, end - 1);
            self.autolink(url.clone(), url, LinkKind::Autolink);
            self.pos = end;
            return true;
        }
        if let Some(end) = scan::email_autolink(self.b, start) {
            let addr = self.cow(start + 1, end - 1);
            let url = Cow::Owned(format!("mailto:{addr}"));
            self.autolink(url, addr, LinkKind::Email);
            self.pos = end;
            return true;
        }
        let end = scan::html_tag(self.b, start, &mut self.html_memo).or_else(|| {
            // Comark can continue a comment opened on its own line across
            // paragraphs. Keep the literal opener distinct from decoded text.
            let last = self.nodes[0].last;
            (self.opts.html
                && self.b[start..].starts_with(b"<!--")
                && (last == NONE || !matches!(self.nodes[last].kind, Kind::Text(_))))
            .then_some(start + 4)
        });
        if let Some(end) = end {
            let html = self.cow(start, end);
            self.append(Kind::Html(html));
            self.pos = end;
            return true;
        }
        false
    }

    fn autolink(&mut self, url: Cow<'a, str>, text: Cow<'a, str>, kind: LinkKind) {
        let link = self.append(Kind::Link(Box::new((url, Cow::Borrowed(""), kind))));
        let t = self.new_node(Kind::Text(text));
        self.append_child(link, t);
    }

    fn entity(&mut self) -> bool {
        match parse_entity(&self.subject[self.pos..]) {
            Some((text, len)) => {
                self.append(Kind::Text(text));
                self.pos += len;
                true
            }
            None => false,
        }
    }

    // ----- conversion -----

    fn build(&mut self, parent: usize, in_link: bool) -> Vec<Inline<'a>> {
        let mut c = self.nodes[parent].first;
        // Size the output from the direct children, counting a run of text
        // once since it is merged: this avoids most regrowth.
        let mut children = 0;
        let mut after_text = false;
        let mut n = c;
        while n != NONE {
            let text = matches!(self.nodes[n].kind, Kind::Text(_));
            if !(text && after_text) {
                children += 1;
            }
            after_text = text;
            n = self.nodes[n].next;
        }
        let mut out: Vec<Inline<'a>> = Vec::with_capacity(children);
        // Continuations of the groups being flattened.
        let mut groups = Vec::new();
        loop {
            if c == NONE {
                match groups.pop() {
                    Some(next) => {
                        c = next;
                        continue;
                    }
                    None => break,
                }
            }
            let next = self.nodes[c].next;
            let kind = std::mem::replace(&mut self.nodes[c].kind, Kind::Root);
            let inline = match kind {
                Kind::Root => unreachable!(),
                Kind::Group => {
                    groups.push(next);
                    c = self.nodes[c].first;
                    continue;
                }
                Kind::Text(t) => {
                    if t.is_empty() {
                        c = next;
                        continue;
                    }
                    if let Some(Inline::Text(prev)) = out.last_mut() {
                        merge_text(self.src, prev, t);
                        c = next;
                        continue;
                    }
                    Inline::Text(t)
                }
                Kind::SoftBreak => Inline::SoftBreak,
                Kind::HardBreak => Inline::HardBreak,
                Kind::Code(t) => Inline::Code(ast::Code {
                    literal: t,
                    attrs: Attributes::default(),
                }),
                Kind::Html(t) => Inline::Html(t),
                Kind::Emphasis => Inline::Emphasis(self.element(c, in_link)),
                Kind::Strong => Inline::Strong(self.element(c, in_link)),
                Kind::Strikethrough => Inline::Strikethrough(self.element(c, in_link)),
                Kind::Span => Inline::Span(self.element(c, in_link)),
                Kind::Component(name) => Inline::Component(ast::InlineComponent {
                    name,
                    attrs: Attributes::default(),
                    children: self.build(c, in_link),
                }),
                Kind::FootnoteRef(label, index, occurrence) => {
                    Inline::FootnoteReference(crate::ast::FootnoteReference {
                        label,
                        index,
                        occurrence,
                    })
                }
                Kind::Link(link) => Inline::Link(Link {
                    url: link.0,
                    title: link.1,
                    kind: link.2,
                    attrs: Attributes::default(),
                    children: self.build(c, true),
                }),
                Kind::Image(image) => Inline::Image(Link {
                    url: image.0,
                    title: image.1,
                    kind: LinkKind::Normal,
                    attrs: Attributes::default(),
                    children: self.build(c, in_link),
                }),
                Kind::Attrs(pending) => {
                    self.attach(
                        &mut out,
                        *pending,
                        parent == 0 && next == NONE && groups.is_empty(),
                    );
                    c = next;
                    continue;
                }
            };
            out.push(inline);
            c = next;
        }
        if self.autolink_candidates && !in_link {
            crate::autolink::extend(self.src, &mut out);
        }
        out
    }

    fn element(&mut self, c: usize, in_link: bool) -> ast::Element<'a> {
        ast::Element {
            attrs: Attributes::default(),
            children: self.build(c, in_link),
        }
    }

    /// Attaches an attribute list to the element before it.
    fn attach(&mut self, out: &mut Vec<Inline<'a>>, pending: PendingAttrs<'a>, at_end: bool) {
        if pending.after_text {
            // Only the attributes ending the content are kept, for the
            // block; Comark drops the others.
            if at_end && self.block_attrs.is_empty() {
                if let Some(Inline::Text(t)) = out.last_mut() {
                    let trimmed = t.trim_end_matches([' ', '\t']).len();
                    trim_cow_end(t, t.len() - trimmed);
                    if t.is_empty() {
                        out.pop();
                    }
                }
                self.block_attrs = pending.attrs;
            }
            return;
        }
        let target = match out.last_mut() {
            Some(
                Inline::Emphasis(e)
                | Inline::Strong(e)
                | Inline::Strikethrough(e)
                | Inline::Span(e),
            ) => &mut e.attrs,
            Some(Inline::Code(c)) => &mut c.attrs,
            Some(Inline::Link(l) | Inline::Image(l)) => &mut l.attrs,
            Some(Inline::Component(c)) => &mut c.attrs,
            Some(Inline::Text(_)) => {
                // After a delimiter run that closed nothing: plain text.
                let text = self.cow(pending.start, pending.end);
                if let Some(Inline::Text(prev)) = out.last_mut() {
                    merge_text(self.src, prev, text);
                }
                return;
            }
            _ => return,
        };
        // A second list after the same element is dropped, like in Comark.
        if target.is_empty() {
            *target = pending.attrs;
        }
    }
}

fn next_tick_run(b: &[u8], from: usize) -> Option<(usize, usize)> {
    let start = from + b[from..].iter().position(|&c| c == b'`')?;
    let end = start + b[start..].iter().take_while(|&&c| c == b'`').count();
    Some((start, end))
}

/// Removes the last `n` bytes of a text.
fn trim_cow_end(t: &mut Cow<'_, str>, n: usize) {
    let len = t.len() - n;
    match t {
        Cow::Borrowed(s) => *s = &s[..len],
        Cow::Owned(s) => s.truncate(len),
    }
}

/// Appends `next` to `prev`, staying borrowed when both are adjacent slices
/// of the source.
fn merge_text<'a>(src: &'a str, prev: &mut Cow<'a, str>, next: Cow<'a, str>) {
    if let (Cow::Borrowed(a), Cow::Borrowed(b)) = (&*prev, &next) {
        if a.as_ptr() as usize + a.len() == b.as_ptr() as usize {
            if let Some(start) = crate::block::reborrow(src, a) {
                let off = start.as_ptr() as usize - src.as_ptr() as usize;
                if let Some(joined) = src.get(off..off + a.len() + b.len()) {
                    *prev = Cow::Borrowed(joined);
                    return;
                }
            }
        }
    }
    prev.to_mut().push_str(&next);
}

/// Whether a word contains one of `[`, `]` or `\\`.
#[inline]
fn has_bracket_or_backslash(word: u64) -> bool {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let has = |c: u8| {
        let x = word ^ (LO * u64::from(c));
        x.wrapping_sub(LO) & !x & HI
    };
    (has(b'[') | has(b']') | has(b'\\')) != 0
}

/// Whether an inline component may start after `before` (Comark's
/// `isInlineComponentBoundary`): at the start, or after whitespace, an
/// opening bracket, a quotation mark or one of `*_]}>)`. `{` is left out,
/// as it opens attributes.
fn inline_component_boundary(before: &str) -> bool {
    let Some(c) = before.chars().next_back() else {
        return true;
    };
    if c.is_ascii() {
        return matches!(
            c,
            ' ' | '\t'
                | '\n'
                | '\x0b'
                | '\x0c'
                | '\r'
                | '('
                | '['
                | '"'
                | '\''
                | '*'
                | '_'
                | ']'
                | '}'
                | ')'
                | '>'
        );
    }
    // JavaScript's `[\s\p{Ps}\p{Quotation_Mark}]`, which only holds BMP
    // characters, generated with Node 22.
    matches!(
        c,
        '\u{a0}'
            | '\u{ab}'
            | '\u{bb}'
            | '\u{f3a}'
            | '\u{f3c}'
            | '\u{1680}'
            | '\u{169b}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2018}'..='\u{201f}'
            | '\u{2028}'..='\u{2029}'
            | '\u{202f}'
            | '\u{2039}'..='\u{203a}'
            | '\u{2045}'
            | '\u{205f}'
            | '\u{207d}'
            | '\u{208d}'
            | '\u{2308}'
            | '\u{230a}'
            | '\u{2329}'
            | '\u{2768}'
            | '\u{276a}'
            | '\u{276c}'
            | '\u{276e}'
            | '\u{2770}'
            | '\u{2772}'
            | '\u{2774}'
            | '\u{27c5}'
            | '\u{27e6}'
            | '\u{27e8}'
            | '\u{27ea}'
            | '\u{27ec}'
            | '\u{27ee}'
            | '\u{2983}'
            | '\u{2985}'
            | '\u{2987}'
            | '\u{2989}'
            | '\u{298b}'
            | '\u{298d}'
            | '\u{298f}'
            | '\u{2991}'
            | '\u{2993}'
            | '\u{2995}'
            | '\u{2997}'
            | '\u{29d8}'
            | '\u{29da}'
            | '\u{29fc}'
            | '\u{2e22}'
            | '\u{2e24}'
            | '\u{2e26}'
            | '\u{2e28}'
            | '\u{2e42}'
            | '\u{2e55}'
            | '\u{2e57}'
            | '\u{2e59}'
            | '\u{2e5b}'
            | '\u{3000}'
            | '\u{3008}'
            | '\u{300a}'
            | '\u{300c}'..='\u{3010}'
            | '\u{3014}'
            | '\u{3016}'
            | '\u{3018}'
            | '\u{301a}'
            | '\u{301d}'..='\u{301f}'
            | '\u{fd3f}'
            | '\u{fe17}'
            | '\u{fe35}'
            | '\u{fe37}'
            | '\u{fe39}'
            | '\u{fe3b}'
            | '\u{fe3d}'
            | '\u{fe3f}'
            | '\u{fe41}'..='\u{fe44}'
            | '\u{fe47}'
            | '\u{fe59}'
            | '\u{fe5b}'
            | '\u{fe5d}'
            | '\u{feff}'
            | '\u{ff02}'
            | '\u{ff07}'..='\u{ff08}'
            | '\u{ff3b}'
            | '\u{ff5b}'
            | '\u{ff5f}'
            | '\u{ff62}'..='\u{ff63}'
    )
}

#[cfg(test)]
mod tests {
    use super::has_autolink_candidate;

    #[test]
    fn autolink_prefilter_matches_substring_search() {
        let naive = |s: &str| s.contains('@') || s.contains("://") || s.contains("www.");
        for s in [
            "",
            "a",
            "@",
            "a@b",
            ":/",
            "://",
            "x://y",
            "ww.",
            "www",
            "www.",
            "wwww.",
            "w:w/w/",
            "short text",
            "a longer sentence without any candidate",
            "a longer sentence that ends with www.",
            "see https://example.org",
            "mail me: a@b.c in a long enough line",
        ] {
            assert_eq!(has_autolink_candidate(s), naive(s), "{s:?}");
        }
    }
}
