//! A small YAML reader for component props and frontmatter.
//!
//! It covers what Markdown documents use: block mappings and sequences,
//! flow collections (also over several lines), plain, quoted and block
//! scalars, comments, anchors and aliases, and the tags of the JSON schema
//! (`!!str`, `!!int`...). Scalars resolve like js-yaml's JSON schema, which
//! Comark uses. Anything else is an error, and the caller keeps the text as
//! it is.

use std::collections::HashSet;
use std::fmt::Write;

/// A YAML value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    /// A number, already written as JavaScript would.
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    /// Writes the value as JSON, like `JSON.stringify`.
    pub(crate) fn write_json(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => out.push_str(n),
            Value::String(s) => write_json_string(s, out),
            Value::Array(items) => {
                out.push('[');
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.write_json(out);
                }
                out.push(']');
            }
            Value::Object(entries) => {
                out.push('{');
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_json_string(k, out);
                    out.push(':');
                    v.write_json(out);
                }
                out.push('}');
            }
        }
    }

    pub(crate) fn to_json(&self) -> String {
        let mut s = String::new();
        self.write_json(&mut s);
        s
    }
}

pub(crate) fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Nesting limit, against hostile input.
const MAX_DEPTH: usize = 64;

#[derive(Debug)]
pub(crate) struct Error;

type Result<T> = std::result::Result<T, Error>;

/// The values of `&anchor`s, for `*alias`es.
struct Anchors {
    /// Documents hold few anchors: a list beats a map, and costs nothing
    /// when there are none.
    values: Vec<(String, Value)>,
    /// What aliases may still copy, in nodes and string bytes: a few nested
    /// aliases would otherwise expand to gigabytes ("billion laughs").
    budget: usize,
}

impl Anchors {
    fn new(src_len: usize) -> Self {
        Anchors {
            values: Vec::new(),
            budget: src_len.saturating_mul(64).saturating_add(64 * 1024),
        }
    }

    fn alias(&mut self, name: &str) -> Result<Value> {
        // The latest anchor of a name wins.
        let (_, value) = self
            .values
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .ok_or(Error)?;
        self.budget = self.budget.checked_sub(weight(value)).ok_or(Error)?;
        Ok(value.clone())
    }

    /// Applies the tag and anchor written before a node.
    #[inline(always)]
    fn finish(&mut self, props: Props<'_>, value: Value) -> Result<Value> {
        if props.anchor.is_none() && props.tag.is_none() {
            return Ok(value);
        }
        self.apply(props, value)
    }

    #[cold]
    #[inline(never)]
    fn apply(&mut self, props: Props<'_>, value: Value) -> Result<Value> {
        // `key: !!str` with nothing after it is an empty string.
        let value = match value {
            Value::Null if props.tag == Some(Tag::Str) => Value::String(String::new()),
            v => v,
        };
        let fits = match props.tag {
            None => true,
            Some(Tag::Str) => matches!(value, Value::String(_)),
            Some(Tag::Int) => matches!(&value, Value::Number(n) if !n.contains(['.', 'e'])),
            Some(Tag::Float) => matches!(value, Value::Number(_)),
            Some(Tag::Bool) => matches!(value, Value::Bool(_)),
            Some(Tag::Null) => matches!(value, Value::Null),
            Some(Tag::Seq) => matches!(value, Value::Array(_)),
            Some(Tag::Map) => matches!(value, Value::Object(_)),
        };
        if !fits {
            return Err(Error);
        }
        if let Some(name) = props.anchor {
            self.values.push((name.to_owned(), value.clone()));
        }
        Ok(value)
    }
}

/// Nodes and string bytes of a value.
pub(crate) fn weight(value: &Value) -> usize {
    match value {
        Value::Null | Value::Bool(_) => 1,
        Value::Number(s) | Value::String(s) => 1 + s.len(),
        Value::Array(items) => 1 + items.iter().map(weight).sum::<usize>(),
        Value::Object(entries) => {
            1 + entries
                .iter()
                .map(|(k, v)| k.len() + weight(v))
                .sum::<usize>()
        }
    }
}

/// The tags of js-yaml's JSON schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    Str,
    Int,
    Float,
    Bool,
    Null,
    Seq,
    Map,
}

/// The `&anchor` and `!!tag` written before a node.
#[derive(Debug, Default, Clone, Copy)]
struct Props<'s> {
    anchor: Option<&'s str>,
    tag: Option<Tag>,
}

/// Reads the properties at the start of `s`. Returns them and the length
/// they take, spaces after them included.
#[inline(always)]
fn read_props(s: &str) -> Result<(Props<'_>, usize)> {
    if !s.starts_with(['&', '!']) {
        return Ok((Props::default(), 0));
    }
    read_props_slow(s)
}

fn read_props_slow(s: &str) -> Result<(Props<'_>, usize)> {
    let b = s.as_bytes();
    let mut props = Props::default();
    let mut i = 0;
    while let Some(&c @ (b'&' | b'!')) = b.get(i) {
        let start = i + 1;
        let mut end = start;
        while end < b.len()
            && !matches!(
                b[end],
                b' ' | b'\t' | b'\n' | b',' | b'[' | b']' | b'{' | b'}'
            )
        {
            end += 1;
        }
        let name = &s[start..end];
        if c == b'&' {
            if name.is_empty() || props.anchor.is_some() {
                return Err(Error);
            }
            props.anchor = Some(name);
        } else {
            if props.tag.is_some() {
                return Err(Error);
            }
            props.tag = Some(match name {
                "!str" => Tag::Str,
                "!int" => Tag::Int,
                "!float" => Tag::Float,
                "!bool" => Tag::Bool,
                "!null" => Tag::Null,
                "!seq" => Tag::Seq,
                "!map" => Tag::Map,
                _ => return Err(Error),
            });
        }
        i = end;
        while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n') {
            i += 1;
        }
    }
    Ok((props, i))
}

/// What a flow collection leaves open at the end of a line.
#[derive(Default)]
struct OpenFlow {
    /// The `[` and `{` to close.
    depth: usize,
    /// The quote to close, or 0.
    quote: u8,
}

impl OpenFlow {
    /// Reads the first line of a value.
    fn new(first: &str) -> Self {
        let mut open = OpenFlow::default();
        let start = match read_props(first) {
            Ok((_, used)) => &first[used..],
            Err(_) => return open,
        };
        if start.starts_with(['[', '{']) {
            open.line(start);
        }
        open
    }

    /// Reads one more line.
    fn line(&mut self, s: &str) {
        let b = s.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let c = b[i];
            if self.quote != 0 {
                if c == b'\\' && self.quote == b'"' {
                    i += 1;
                } else if c == self.quote {
                    self.quote = 0;
                }
            } else {
                match c {
                    b'"' | b'\'' if opens_quote(b, i) => self.quote = c,
                    b'[' | b'{' => self.depth += 1,
                    b']' | b'}' => self.depth = self.depth.saturating_sub(1),
                    _ => {}
                }
            }
            i += 1;
        }
    }
}

/// Whether the quote at `i` opens a quoted scalar: it starts a value, rather
/// than being a character of a plain one (`it's`, `say "hi"`).
fn opens_quote(b: &[u8], i: usize) -> bool {
    let before = b[..i].trim_ascii_end();
    match before.last() {
        None | Some(b'[' | b'{' | b',' | b':') => true,
        Some(b'-' | b'?') if before.len() < i => true,
        // After an anchor or a tag.
        Some(_) => {
            before.len() < i
                && before
                    .rsplit(|c| c.is_ascii_whitespace())
                    .next()
                    .is_some_and(|word| matches!(word[0], b'&' | b'!'))
        }
    }
}

/// Joins the next line of a scalar after `blank` empty lines: a line break
/// reads as a space, and each empty line as a line break.
fn fold(text: &mut String, blank: usize, next: &str) {
    let slashes = text.bytes().rev().take_while(|&c| c == b'\\').count();
    if text.starts_with('"') && slashes % 2 == 1 {
        // An escaped line break in a double-quoted scalar.
        text.pop();
    } else if blank == 0 {
        text.push(' ');
    }
    text.extend(std::iter::repeat_n('\n', blank));
    text.push_str(next);
}

struct Line<'s> {
    indent: usize,
    /// The text after the indentation, without a trailing comment.
    text: &'s str,
    /// The text after the indentation, as written.
    raw: &'s str,
}

/// Parses a YAML document. An empty document gives `None`.
pub(crate) fn parse(src: &str) -> Result<Option<Value>> {
    let mut lines = Vec::new();
    for raw in src.lines() {
        let content = raw.trim_start_matches(' ');
        if content.starts_with('\t') {
            return Err(Error);
        }
        let indent = raw.len() - content.len();
        let text = strip_comment(content).trim_end();
        if indent == 0 && (text == "---" || text == "...") {
            if lines.iter().any(|l: &Line| !l.text.is_empty()) {
                return Err(Error);
            }
            continue;
        }
        lines.push(Line {
            indent,
            text,
            raw: content,
        });
    }
    let mut p = Parser {
        lines,
        i: 0,
        anchors: Anchors::new(src.len()),
    };
    p.skip_blank();
    if p.i >= p.lines.len() {
        return Ok(None);
    }
    let indent = p.lines[p.i].indent;
    let v = p.block(indent, 0)?;
    p.skip_blank();
    if p.i < p.lines.len() {
        return Err(Error);
    }
    Ok(Some(v))
}

/// Removes a `# comment` that follows whitespace, outside quotes.
fn strip_comment(s: &str) -> &str {
    let b = s.as_bytes();
    let mut quote = 0u8;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' && quote == b'"' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else if c == b'#' && (i == 0 || b[i - 1] == b' ' || b[i - 1] == b'\t') {
            return &s[..i];
        } else if (c == b'"' || c == b'\'') && opens_quote(b, i) {
            quote = c;
        }
        i += 1;
    }
    s
}

struct Parser<'s> {
    lines: Vec<Line<'s>>,
    i: usize,
    anchors: Anchors,
}

impl<'s> Parser<'s> {
    fn skip_blank(&mut self) {
        while self.i < self.lines.len() && self.lines[self.i].text.is_empty() {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<&Line<'s>> {
        self.skip_blank();
        self.lines.get(self.i)
    }

    /// The next line with content, and how many empty lines come before it.
    fn next_line(&mut self) -> Option<(usize, &Line<'s>)> {
        let from = self.i;
        self.skip_blank();
        let empty = |l: &&Line<'_>| l.raw.trim_ascii().is_empty();
        let blank = self.lines[from..self.i].iter().filter(empty).count();
        self.lines.get(self.i).map(|line| (blank, line))
    }

    /// Parses the block node whose first line is at `indent`.
    fn block(&mut self, indent: usize, depth: usize) -> Result<Value> {
        if depth > MAX_DEPTH {
            return Err(Error);
        }
        let line = self.peek().ok_or(Error)?;
        if is_seq_item(line.text) {
            self.sequence(indent, depth)
        } else if split_key(line.text).is_some() {
            self.mapping(indent, depth)
        } else {
            // A multi-line plain or quoted scalar.
            let mut text = String::from(line.text);
            self.i += 1;
            while let Some((blank, next)) = self.next_line() {
                if next.indent < indent {
                    break;
                }
                fold(&mut text, blank, next.text);
                self.i += 1;
            }
            scalar(&text, depth, &mut self.anchors)
        }
    }

    fn sequence(&mut self, indent: usize, depth: usize) -> Result<Value> {
        let mut items = Vec::new();
        while let Some(line) = self.peek() {
            if line.indent != indent || !is_seq_item(line.text) {
                if line.indent >= indent {
                    return Err(Error);
                }
                break;
            }
            let rest = line.text[1..].trim_start_matches(' ');
            let offset = line.text.len() - rest.len();
            let (props, used) = read_props(rest)?;
            if used == rest.len() {
                // `-` or `- &anchor` alone: the item is the block below.
                self.i += 1;
                let value = self.nested(indent, depth)?;
                items.push(self.anchors.finish(props, value)?);
            } else {
                // The item content starts a new block at its own column.
                let raw_offset = line.raw.len() - line.raw[offset..].len();
                let l = &mut self.lines[self.i];
                l.indent += raw_offset;
                l.text = rest;
                l.raw = &l.raw[raw_offset..];
                let item_indent = l.indent;
                items.push(self.block_or_scalar(item_indent, indent, depth)?);
            }
        }
        Ok(Value::Array(items))
    }

    fn mapping(&mut self, indent: usize, depth: usize) -> Result<Value> {
        let mut entries = Vec::new();
        let mut keys = HashSet::new();
        while let Some(line) = self.peek() {
            if line.indent != indent {
                if line.indent > indent {
                    return Err(Error);
                }
                break;
            }
            let Some((key, rest)) = split_key(line.text) else {
                return Err(Error);
            };
            let key = self::key(scalar(key, depth, &mut self.anchors)?)?;
            if !keys.insert(key.clone()) {
                return Err(Error);
            }
            self.i += 1;
            let (props, used) = read_props(rest)?;
            let after = &rest[used..];
            let value = if after.is_empty() {
                // A sequence may sit at the same indentation as its key.
                let value = match self.peek() {
                    Some(l) if l.indent == indent && is_seq_item(l.text) => {
                        self.sequence(indent, depth + 1)?
                    }
                    _ => self.nested(indent, depth)?,
                };
                self.anchors.finish(props, value)?
            } else if let Some(style) = block_scalar_header(after) {
                let value = self.block_scalar(indent, style)?;
                self.anchors.finish(props, value)?
            } else {
                self.inline_value(rest, indent, depth)?
            };
            entries.push((key, value));
        }
        Ok(Value::Object(entries))
    }

    /// A value that may continue on more indented lines. A flow collection
    /// continues until it is closed, whatever the indentation of its lines.
    fn inline_value(&mut self, first: &str, indent: usize, depth: usize) -> Result<Value> {
        let mut text = String::from(first);
        // The brackets left open by a flow collection, which goes on until
        // it is closed, whatever the indentation of its lines.
        let mut open = match first.as_bytes().first() {
            Some(b'[' | b'{' | b'&' | b'!') => OpenFlow::new(first),
            _ => OpenFlow::default(),
        };
        while let Some((blank, next)) = self.next_line() {
            if open.depth > 0 {
                open.line(next.text);
            } else if next.indent <= indent {
                break;
            }
            fold(&mut text, blank, next.text);
            self.i += 1;
        }
        scalar(&text, depth, &mut self.anchors)
    }

    /// The content of an item, at `indent`, of the sequence at `parent`.
    fn block_or_scalar(&mut self, indent: usize, parent: usize, depth: usize) -> Result<Value> {
        let text = self.lines[self.i].text;
        if is_seq_item(text) || split_key(text).is_some() {
            return self.block(indent, depth + 1);
        }
        let (props, used) = read_props(text)?;
        if let Some(style) = block_scalar_header(&text[used..]) {
            self.i += 1;
            let value = self.block_scalar(parent, style)?;
            return self.anchors.finish(props, value);
        }
        self.i += 1;
        self.inline_value(text, parent, depth)
    }

    /// The more indented block after a `key:` or `-` line, or null.
    fn nested(&mut self, indent: usize, depth: usize) -> Result<Value> {
        match self.peek() {
            Some(l) if l.indent > indent => {
                let i = l.indent;
                self.block(i, depth + 1)
            }
            _ => Ok(Value::Null),
        }
    }

    /// The text of a block scalar inside the node at `indent`.
    fn block_scalar(&mut self, indent: usize, style: BlockStyle) -> Result<Value> {
        let BlockStyle {
            literal,
            chomp,
            width,
        } = style;
        let mut lines: Vec<String> = Vec::new();
        let mut block_indent = (width > 0).then_some(indent + width);
        while self.i < self.lines.len() {
            let l = &self.lines[self.i];
            if l.raw.is_empty() {
                lines.push(String::new());
                self.i += 1;
                continue;
            }
            if l.indent <= indent {
                break;
            }
            let bi = *block_indent.get_or_insert(l.indent);
            if l.indent < bi {
                break;
            }
            // Keep the extra indentation of the line.
            lines.push(format!("{}{}", " ".repeat(l.indent - bi), l.raw));
            self.i += 1;
        }
        // Trailing blank lines are handled by the chomping indicator.
        let mut trailing = 0;
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
            trailing += 1;
        }
        let mut out = String::new();
        // The last line with text, once there is one, and the empty lines
        // after it.
        let mut last: Option<&str> = None;
        let mut blank = 0;
        for l in &lines {
            if l.is_empty() {
                blank += 1;
                continue;
            }
            // Line breaks fold between lines at the indentation of the block.
            let folds = !literal
                && last.is_some_and(|last| !last.starts_with([' ', '\t']))
                && !l.starts_with([' ', '\t']);
            if folds && blank == 0 {
                out.push(' ');
            }
            let breaks = blank + usize::from(last.is_some() && !folds);
            out.extend(std::iter::repeat_n('\n', breaks));
            out.push_str(l);
            last = Some(l);
            blank = 0;
        }
        match chomp {
            b'-' => {}
            b'+' => {
                let breaks = trailing + usize::from(!lines.is_empty());
                out.extend(std::iter::repeat_n('\n', breaks));
            }
            _ => {
                if !lines.is_empty() {
                    out.push('\n');
                }
            }
        }
        Ok(Value::String(out))
    }
}

/// A mapping key, as JavaScript writes it.
fn key(value: Value) -> Result<String> {
    match value {
        Value::String(s) | Value::Number(s) => Ok(s),
        Value::Bool(b) => Ok(b.to_string()),
        Value::Null => Ok("null".to_owned()),
        Value::Array(_) | Value::Object(_) => Err(Error),
    }
}

fn is_seq_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

/// The header of a block scalar.
#[derive(Clone, Copy)]
struct BlockStyle {
    /// `|` rather than `>`.
    literal: bool,
    /// `-`, `+` or 0.
    chomp: u8,
    /// The indentation of the text, relative to the node around it, or 0 to
    /// take the one of its first line.
    width: usize,
}

/// Parses `|`, `|-`, `>+`, `|2-`...
fn block_scalar_header(text: &str) -> Option<BlockStyle> {
    let b = text.as_bytes();
    let literal = match b.first() {
        Some(b'|') => true,
        Some(b'>') => false,
        _ => return None,
    };
    let (chomp, width) = match b[1..] {
        [] => (0, 0),
        [c @ (b'-' | b'+')] => (c, 0),
        [n @ b'1'..=b'9'] => (0, n - b'0'),
        [c @ (b'-' | b'+'), n @ b'1'..=b'9'] | [n @ b'1'..=b'9', c @ (b'-' | b'+')] => {
            (c, n - b'0')
        }
        _ => return None,
    };
    Some(BlockStyle {
        literal,
        chomp,
        width: width.into(),
    })
}

/// Splits `key: value` at the first `: ` (or final `:`) outside quotes and
/// brackets.
fn split_key(text: &str) -> Option<(&str, &str)> {
    let b = text.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'"' | b'\'')) {
        let q = b[0];
        i = 1;
        while i < b.len() && b[i] != q {
            if b[i] == b'\\' && q == b'"' {
                i += 1;
            }
            i += 1;
        }
        i += 1;
    } else if matches!(
        b.first(),
        Some(b'[' | b'{' | b'-' | b'?' | b'|' | b'>' | b'!' | b'&' | b'*')
    ) && !(b[0] == b'-' && b.get(1).is_some_and(|c| *c != b' '))
    {
        return None;
    }
    while i < b.len() {
        if b[i] == b':' && (i + 1 == b.len() || matches!(b[i + 1], b' ' | b'\t')) {
            let key = text[..i].trim_end();
            if key.is_empty() {
                return None;
            }
            return Some((key, text[i + 1..].trim_start()));
        }
        i += 1;
    }
    None
}

/// Parses an inline scalar or flow collection.
#[inline]
fn scalar(text: &str, depth: usize, anchors: &mut Anchors) -> Result<Value> {
    let text = text.trim();
    let mut p = Flow {
        b: text.as_bytes(),
        s: text,
        i: 0,
        anchors,
    };
    let v = p.value(depth, false)?;
    p.ws();
    if p.i != p.b.len() {
        return Err(Error);
    }
    Ok(v)
}

struct Flow<'s, 'a> {
    s: &'s str,
    b: &'s [u8],
    i: usize,
    anchors: &'a mut Anchors,
}

impl<'s> Flow<'s, '_> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n') {
            self.i += 1;
        }
    }

    fn value(&mut self, depth: usize, in_flow: bool) -> Result<Value> {
        if depth > MAX_DEPTH {
            return Err(Error);
        }
        self.ws();
        self.node(depth, in_flow)
    }

    /// A node after its `&anchor` or `!!tag`.
    #[cold]
    #[inline(never)]
    fn with_props(&mut self, depth: usize, in_flow: bool) -> Result<Value> {
        let (props, used) = read_props(&self.s[self.i..])?;
        self.i += used;
        let value = match self.b.get(self.i) {
            // `!!str 1.50` keeps the text as written.
            Some(c) if props.tag == Some(Tag::Str) && !matches!(c, b'[' | b'{' | b'"' | b'\'') => {
                Value::String(self.plain(in_flow)?.to_owned())
            }
            None if props.tag == Some(Tag::Str) => Value::String(String::new()),
            Some(b'&' | b'!') => return Err(Error),
            _ => self.node(depth, in_flow)?,
        };
        self.anchors.finish(props, value)
    }

    /// A node, from its first character.
    #[inline]
    fn node(&mut self, depth: usize, in_flow: bool) -> Result<Value> {
        match self.b.get(self.i) {
            Some(b'&' | b'!') => self.with_props(depth, in_flow),
            Some(b'[') => {
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    self.ws();
                    if self.b.get(self.i) == Some(&b']') {
                        self.i += 1;
                        return Ok(Value::Array(items));
                    }
                    let mut item = self.value(depth + 1, true)?;
                    self.ws();
                    if self.b.get(self.i) == Some(&b':') {
                        // `[key: value]` holds a mapping of one entry.
                        self.i += 1;
                        let value = self.value(depth + 1, true)?;
                        item = Value::Object(vec![(key(item)?, value)]);
                        self.ws();
                    }
                    items.push(item);
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {}
                        _ => return Err(Error),
                    }
                }
            }
            Some(b'{') => {
                self.i += 1;
                let mut entries = Vec::new();
                loop {
                    self.ws();
                    if self.b.get(self.i) == Some(&b'}') {
                        self.i += 1;
                        return Ok(Value::Object(entries));
                    }
                    let key = key(self.value(depth + 1, true)?)?;
                    self.ws();
                    let value = if self.b.get(self.i) == Some(&b':') {
                        self.i += 1;
                        self.value(depth + 1, true)?
                    } else {
                        Value::Null
                    };
                    entries.push((key, value));
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {}
                        _ => return Err(Error),
                    }
                }
            }
            Some(b'"') => self.double_quoted().map(Value::String),
            Some(b'\'') => self.single_quoted().map(Value::String),
            Some(b'*') => self.alias(in_flow),
            _ => {
                let start = self.i;
                while self.i < self.b.len() {
                    let c = self.b[self.i];
                    if in_flow && matches!(c, b',' | b']' | b'}') {
                        break;
                    }
                    if c == b':'
                        && (self.i + 1 == self.b.len()
                            || matches!(self.b[self.i + 1], b' ' | b'\n' | b',' | b']' | b'}')
                                && in_flow)
                    {
                        break;
                    }
                    self.i += 1;
                }
                let plain = self.s[start..self.i].trim();
                if !in_flow && plain.contains(": ") {
                    return Err(Error);
                }
                Ok(resolve(plain))
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn alias(&mut self, in_flow: bool) -> Result<Value> {
        let plain = self.plain(in_flow)?;
        self.anchors.alias(&plain[1..])
    }

    /// A plain scalar, as written.
    fn plain(&mut self, in_flow: bool) -> Result<&'s str> {
        let src = self.s;
        let start = self.i;
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if in_flow && matches!(c, b',' | b']' | b'}') {
                break;
            }
            if c == b':'
                && (self.i + 1 == self.b.len()
                    || matches!(self.b[self.i + 1], b' ' | b'\n' | b',' | b']' | b'}') && in_flow)
            {
                break;
            }
            self.i += 1;
        }
        let plain = src[start..self.i].trim();
        if !in_flow && plain.contains(": ") {
            return Err(Error);
        }
        Ok(plain)
    }

    fn single_quoted(&mut self) -> Result<String> {
        self.i += 1;
        let mut out = String::new();
        let start = self.i;
        let mut from = start;
        while self.i < self.b.len() {
            if self.b[self.i] == b'\'' {
                out.push_str(&self.s[from..self.i]);
                if self.b.get(self.i + 1) == Some(&b'\'') {
                    out.push('\'');
                    self.i += 2;
                    from = self.i;
                    continue;
                }
                self.i += 1;
                return Ok(out);
            }
            self.i += 1;
        }
        Err(Error)
    }

    fn double_quoted(&mut self) -> Result<String> {
        self.i += 1;
        let mut out = String::new();
        let mut from = self.i;
        while self.i < self.b.len() {
            match self.b[self.i] {
                b'"' => {
                    out.push_str(&self.s[from..self.i]);
                    self.i += 1;
                    return Ok(out);
                }
                b'\\' => {
                    out.push_str(&self.s[from..self.i]);
                    let c = *self.b.get(self.i + 1).ok_or(Error)?;
                    self.i += 2;
                    match c {
                        b'n' => out.push('\n'),
                        b't' => out.push('\t'),
                        b'r' => out.push('\r'),
                        b'0' => out.push('\0'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'a' => out.push('\u{7}'),
                        b'v' => out.push('\u{b}'),
                        b'e' => out.push('\u{1b}'),
                        b'N' => out.push('\u{85}'),
                        b'_' => out.push('\u{a0}'),
                        b'L' => out.push('\u{2028}'),
                        b'P' => out.push('\u{2029}'),
                        b'"' | b'\\' | b'/' | b' ' => out.push(c as char),
                        b'u' | b'x' | b'U' => {
                            let n = match c {
                                b'x' => 2,
                                b'u' => 4,
                                _ => 8,
                            };
                            let hex = self.s.get(self.i..self.i + n).ok_or(Error)?;
                            let code = u32::from_str_radix(hex, 16).map_err(|_| Error)?;
                            out.push(char::from_u32(code).ok_or(Error)?);
                            self.i += n;
                        }
                        _ => return Err(Error),
                    }
                    from = self.i;
                }
                _ => self.i += 1,
            }
        }
        Err(Error)
    }
}

/// Resolves a plain scalar with js-yaml's JSON schema types.
fn resolve(s: &str) -> Value {
    match s {
        "" | "~" | "null" | "Null" | "NULL" => return Value::Null,
        "true" | "True" | "TRUE" => return Value::Bool(true),
        "false" | "False" | "FALSE" => return Value::Bool(false),
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" | "-.inf" | "-.Inf" | "-.INF"
        | ".nan" | ".NaN" | ".NAN" => return Value::Number("null".to_owned()),
        _ => {}
    }
    let b = s.as_bytes();
    // Most scalars are words: no number starts like them.
    if !matches!(b.first(), Some(b'0'..=b'9' | b'-' | b'+' | b'.')) {
        return Value::String(s.to_owned());
    }
    let (sign, digits) = match b.first() {
        Some(b'-') => ("-", &s[1..]),
        Some(b'+') => ("", &s[1..]),
        _ => ("", s),
    };
    let db = digits.as_bytes();
    // A short decimal integer is written back as it is, without leading
    // `+` or zeros: no float formatting needed.
    if !db.is_empty()
        && db.len() <= 15
        && (db[0] != b'0' || db.len() == 1)
        && db.iter().all(u8::is_ascii_digit)
    {
        return Value::Number(if sign == "-" && digits != "0" {
            s.to_owned()
        } else {
            digits.to_owned()
        });
    }
    let radix = |prefix: &str, radix: u32| -> Option<Value> {
        let body = digits.strip_prefix(prefix)?;
        let n = i128::from_str_radix(body, radix).ok()?;
        Some(Value::Number(format_number(
            if sign == "-" { -n } else { n } as f64,
        )))
    };
    if db.first() == Some(&b'0') {
        if let Some(v) = radix("0x", 16)
            .or_else(|| radix("0o", 8))
            .or_else(|| radix("0b", 2))
        {
            return v;
        }
    }
    if !db.is_empty() && db.iter().all(u8::is_ascii_digit) {
        let n: f64 = s.parse().unwrap_or(f64::NAN);
        return Value::Number(format_number(n));
    }
    if is_float(db) {
        if let Ok(n) = s.parse::<f64>() {
            return Value::Number(format_number(n));
        }
    }
    Value::String(s.to_owned())
}

/// `[-+]?(\.[0-9]+|[0-9][0-9]*)(\.[0-9]*)?([eE][-+]?[0-9]+)?`, without the sign.
fn is_float(b: &[u8]) -> bool {
    let mut i = 0;
    let digits = |i: &mut usize| {
        let s = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - s
    };
    if b.first() == Some(&b'.') {
        i = 1;
        if digits(&mut i) == 0 {
            return false;
        }
    } else {
        if digits(&mut i) == 0 {
            return false;
        }
        if b.get(i) == Some(&b'.') {
            i += 1;
            digits(&mut i);
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'-' | b'+')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return false;
        }
    }
    i == b.len()
}

/// Formats a number like JavaScript's `Number.prototype.toString`.
fn format_number(n: f64) -> String {
    if !n.is_finite() {
        return "null".to_owned();
    }
    if n == 0.0 {
        return "0".to_owned();
    }
    let abs = n.abs();
    if (1e-7..1e21).contains(&abs) {
        let s = format!("{n}");
        return s;
    }
    // Exponent form: shortest digits, then `e+N` / `e-N`.
    let s = format!("{n:e}");
    match s.split_once('e') {
        Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(src: &str) -> String {
        parse(src)
            .unwrap()
            .map_or("undefined".into(), |v| v.to_json())
    }

    #[test]
    fn keeps_indented_hash_lines_in_block_scalars() {
        assert_eq!(
            json("text: | # header comment\n  # Title\n\n  Content # literal\n  ---\n    # More details\n# outside\nnext: value # comment\n"),
            r##"{"text":"# Title\n\nContent # literal\n---\n  # More details\n","next":"value"}"##
        );
    }

    #[test]
    fn reads_markdown_yaml() {
        assert_eq!(
            json("title: My Component\ncount: 42\nenabled: true\nitems:\n  - First item\n  - Second item\nconfig:\n  theme: dark # comment\n  mode: 'auto'\n"),
            r#"{"title":"My Component","count":42,"enabled":true,"items":["First item","Second item"],"config":{"theme":"dark","mode":"auto"}}"#
        );
        assert_eq!(
            json("a:\n- x\n- y: 1\n  z: 2\n"),
            r#"{"a":["x",{"y":1,"z":2}]}"#
        );
        assert_eq!(
            json("a: [1, b, {c: d}]\nb: \"q\\n\"\nc: 1.50\nd: ~\n"),
            r#"{"a":[1,"b",{"c":"d"}],"b":"q\n","c":1.5,"d":null}"#
        );
        assert_eq!(
            json("text: |\n  line 1\n  line 2\nnext: >-\n  a\n  b\n"),
            r#"{"text":"line 1\nline 2\n","next":"a b"}"#
        );
        assert_eq!(json(""), "undefined");
        assert!(parse("a: b: c").is_err());
        assert!(parse("a: 1\na: 2").is_err());
    }

    /// Expected values from js-yaml 4 with its JSON schema.
    #[test]
    fn reads_anchors_aliases_and_tags() {
        assert_eq!(json("a: &x 1\nb: *x"), r#"{"a":1,"b":1}"#);
        assert_eq!(
            json("base: &b\n  k: v\n  n: [1, 2]\nother: *b"),
            r#"{"base":{"k":"v","n":[1,2]},"other":{"k":"v","n":[1,2]}}"#
        );
        assert_eq!(
            json("list:\n- &i one\n- *i\n- &m\n  x: 1\n- *m"),
            r#"{"list":["one","one",{"x":1},{"x":1}]}"#
        );
        assert_eq!(json("a: [&q 3, *q]"), r#"{"a":[3,3]}"#);
        assert_eq!(
            json("a: &x |\n  text\nb: *x"),
            r#"{"a":"text\n","b":"text\n"}"#
        );
        assert_eq!(json("a: &amp"), r#"{"a":null}"#);
        assert_eq!(json("a: !!str 1.50\nb: !!str"), r#"{"a":"1.50","b":""}"#);
        assert_eq!(
            json("a: !!int 3\nb: !!float 2\nc: !!bool true\nd: !!null ~\ne: !!seq [1]\nf: !!map {x: 1}"),
            r#"{"a":3,"b":2,"c":true,"d":null,"e":[1],"f":{"x":1}}"#
        );
        assert!(parse("a: *bold*").is_err());
        assert!(parse("a: !!int 1.5").is_err());
        assert!(parse("a: !foo x").is_err());
    }

    #[test]
    fn reads_flow_collections_over_several_lines() {
        assert_eq!(
            json("tags: [\n  a, \"x]\",\n  b\n]\nt: Hi"),
            r#"{"tags":["a","x]","b"],"t":"Hi"}"#
        );
        assert_eq!(
            json("k: {\n  a: 1,\n  b: [x,\n    y]\n}\nz: 1"),
            r#"{"k":{"a":1,"b":["x","y"]},"z":1}"#
        );
        assert!(parse("a: [1, 2\nb: 3").is_err());
    }

    /// Expected values from js-yaml 4 with its JSON schema.
    #[test]
    fn reads_scalars_over_several_lines() {
        for (yaml, expected) in [
            (
                "tags: [\n  it's, b]\nt: 1",
                r#"{"tags":["it's","b"],"t":1}"#,
            ),
            ("a: [[x]\n]\nt: 1", r#"{"a":[["x"]],"t":1}"#),
            ("a: |+\n\n", r#"{"a":"\n"}"#),
            ("a: ['x\n  ] y', z]", r#"{"a":["x ] y","z"]}"#),
            ("a: {b:\n\n  c}", r#"{"a":{"b":"c"}}"#),
            ("a: 'x\n\n  y'", r#"{"a":"x\ny"}"#),
            ("a: x\n\n\n  y\nb: 1", r#"{"a":"x\n\ny","b":1}"#),
            ("a: \"x\\\n  y\"", r#"{"a":"xy"}"#),
            ("a: >-\n  x\n  y\n\n  z", r#"{"a":"x y\nz"}"#),
            ("a: >\n  x\n    y\n  z", r#"{"a":"x\n  y\nz\n"}"#),
            ("a: >\n\n  x\n\n\n  y\n", r#"{"a":"\nx\n\ny\n"}"#),
            ("a: |2\n    x\n", r#"{"a":"  x\n"}"#),
            ("a: >1-\n  x", r#"{"a":" x"}"#),
            ("- |2\n    x\n- |\n x", r#"["  x\n","x\n"]"#),
        ] {
            assert_eq!(json(yaml), expected, "{yaml:?}");
        }
    }

    /// Expected values from js-yaml 4 with its JSON schema.
    #[test]
    fn reads_quotes_tabs_and_single_pairs() {
        for (yaml, expected) in [
            ("a: say \"x # y\"", r#"{"a":"say \"x"}"#),
            ("a: &x \"x # y\"", r#"{"a":"x # y"}"#),
            ("- 'x # y'", r#"["x # y"]"#),
            ("a:\tb", r#"{"a":"b"}"#),
            ("a: [a: 1, b]", r#"{"a":[{"a":1},"b"]}"#),
            ("a: \"\\e\\_\"", "{\"a\":\"\\u001b\u{a0}\"}"),
        ] {
            assert_eq!(json(yaml), expected, "{yaml:?}");
        }
    }

    #[test]
    fn aliases_cannot_expand_without_bound() {
        let mut src = String::from("a: &a [x, x, x, x, x, x, x, x, x, x]\n");
        for (name, prev) in [("b", "a"), ("c", "b"), ("d", "c"), ("e", "d"), ("f", "e")] {
            let items = vec![format!("*{prev}"); 10].join(", ");
            src.push_str(&format!("{name}: &{name} [{items}]\n"));
        }
        assert!(parse(&src).is_err());
    }
}
