//! Heading ids, computed like Comark does.

use std::collections::{HashMap, HashSet};

use crate::ast::Inline;
use crate::tables::{MARK, SLUG};
use crate::text::in_ranges;

/// Turns heading text into an id: lowercase, whitespace runs become `-`,
/// only letters, marks, decimal and letter numbers, `_` and `-` are kept,
/// and an id starting with a digit gets a `_` prefix.
pub(crate) fn slugify(text: &str) -> String {
    let text = text.trim();
    // `str::to_lowercase` handles context (a final sigma), so only ASCII
    // text, by far the most common, is lowercased on the fly.
    let lower;
    let (chars, len) = if text.is_ascii() {
        (Chars::Ascii(text.bytes()), text.len())
    } else {
        lower = text.to_lowercase();
        (Chars::Unicode(lower.chars()), lower.len())
    };
    let mut out = String::with_capacity(len);
    let mut in_space = false;
    for c in chars {
        if c.is_whitespace() {
            if !in_space && !out.ends_with('-') {
                out.push('-');
            }
            in_space = true;
            continue;
        }
        in_space = false;
        let keep = if c.is_ascii() {
            c.is_ascii_alphanumeric() || c == '_' || c == '-'
        } else {
            in_ranges(SLUG, c)
        };
        // Collapse runs of hyphens.
        if keep && !(c == '-' && out.ends_with('-')) {
            out.push(c);
        }
    }
    let start = out
        .char_indices()
        .find(|&(_, c)| !(c == '-' || (!c.is_ascii() && in_ranges(MARK, c))))
        .map_or(out.len(), |(i, _)| i);
    out.truncate(out.trim_end_matches('-').len().max(start));
    out.drain(..start);
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

/// The characters of heading text, lowercased.
enum Chars<'s> {
    Ascii(std::str::Bytes<'s>),
    Unicode(std::str::Chars<'s>),
}

impl Iterator for Chars<'_> {
    type Item = char;

    #[inline]
    fn next(&mut self) -> Option<char> {
        match self {
            Chars::Ascii(b) => b.next().map(|b| char::from(b.to_ascii_lowercase())),
            Chars::Unicode(c) => c.next(),
        }
    }
}

/// Hands out unique heading ids: repeated slugs get `-1`, `-2`, ...
#[derive(Default)]
pub(crate) struct HeadingIds {
    counts: HashMap<String, usize>,
    used: HashSet<String>,
    /// Open sections for nested ids: level and slug.
    stack: Vec<(u8, String)>,
}

impl HeadingIds {
    /// Makes room for the ids of `headings` headings, so that the maps are
    /// not rehashed as they grow.
    pub(crate) fn reserve_capacity(&mut self, headings: usize) {
        self.counts.reserve(headings);
        self.used.reserve(headings);
    }

    /// Marks an id given by the author as used.
    pub(crate) fn reserve(&mut self, id: &str) {
        self.used.insert(id.to_owned());
    }

    pub(crate) fn next(
        &mut self,
        inlines: &[Inline<'_>],
        level: u8,
        nested: bool,
        has_custom_id: bool,
    ) -> Option<String> {
        if has_custom_id && !nested {
            return None;
        }
        let mut text = String::new();
        plain_text(inlines, &mut text);
        let mut slug = slugify(&text);
        if nested {
            while self.stack.last().is_some_and(|(l, _)| *l >= level) {
                self.stack.pop();
            }
            // A heading takes the id of its section as prefix; h1 gives none.
            if let Some((l, parent)) = self.stack.last() {
                if *l >= 2 && !parent.is_empty() && !slug.is_empty() {
                    slug = format!("{parent}-{slug}");
                }
            }
            self.stack.push((level, slug.clone()));
        }
        // An explicit id still defines a section for nested slugs.
        if has_custom_id || slug.is_empty() {
            return None;
        }
        // Each map is hashed once per call in the common case.
        let seen = self.counts.get_mut(&slug);
        let mut count = seen.as_deref().copied().unwrap_or(0);
        let mut id = if count == 0 {
            slug.clone()
        } else {
            format!("{slug}-{count}")
        };
        while !self.used.insert(id.clone()) {
            count += 1;
            id = format!("{slug}-{count}");
        }
        match seen {
            Some(seen) => *seen = count + 1,
            None => {
                self.counts.insert(slug, count + 1);
            }
        }
        Some(id)
    }
}

/// The text of inlines, without images, raw HTML or footnote references.
pub(crate) fn plain_text(inlines: &[Inline<'_>], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text(t) => out.push_str(t),
            Inline::Code(c) => out.push_str(&c.literal),
            Inline::SoftBreak | Inline::HardBreak => out.push(' '),
            Inline::Emphasis(e)
            | Inline::Strong(e)
            | Inline::Strikethrough(e)
            | Inline::Span(e) => plain_text(&e.children, out),
            Inline::Component(c) => plain_text(&c.children, out),
            Inline::Link(l) => plain_text(&l.children, out),
            Inline::HtmlElement(e) => {
                for node in &e.children {
                    if let crate::ast::Node::Inline(i) = node {
                        plain_text(std::slice::from_ref(i), out);
                    }
                }
            }
            Inline::Image(_)
            | Inline::Html(_)
            | Inline::HtmlComment(_)
            | Inline::FootnoteReference(_) => {}
        }
    }
}
