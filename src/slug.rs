//! Heading ids, computed like Comark does.

use std::collections::hash_map::Entry;
use std::collections::HashMap;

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
    /// Every id handed out or given by the author, with the next suffix to
    /// try when it comes again as a slug (0 when it never was one). Keeping
    /// both in one map hashes each new heading id once to look it up and
    /// once to insert it.
    ids: HashMap<String, usize>,
    /// Open sections for nested ids: level and slug.
    stack: Vec<(u8, String)>,
    /// Reused buffer for the text of a heading.
    text: String,
}

impl HeadingIds {
    /// Makes room for the ids of `headings` headings, so that the map is not
    /// rehashed as it grows.
    pub(crate) fn reserve_capacity(&mut self, headings: usize) {
        self.ids.reserve(headings);
    }

    /// Marks an id given by the author as used.
    pub(crate) fn reserve(&mut self, id: &str) {
        if !self.ids.contains_key(id) {
            self.ids.insert(id.to_owned(), 0);
        }
    }

    pub(crate) fn next(
        &mut self,
        inlines: &[Inline<'_>],
        level: u8,
        nested: bool,
        has_custom_id: bool,
    ) -> Option<String> {
        self.next_with(
            |text| plain_text(inlines, text),
            level,
            nested,
            has_custom_id,
        )
    }

    /// [`next`](Self::next) for a heading whose text `fill` writes.
    pub(crate) fn next_with(
        &mut self,
        fill: impl FnOnce(&mut String),
        level: u8,
        nested: bool,
        has_custom_id: bool,
    ) -> Option<String> {
        if has_custom_id && !nested {
            return None;
        }
        self.text.clear();
        fill(&mut self.text);
        let mut slug = slugify(&self.text);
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
        let (next, slug) = match self.ids.entry(slug) {
            // A new slug is its own id.
            Entry::Vacant(v) => {
                let id = v.key().clone();
                v.insert(1);
                return Some(id);
            }
            Entry::Occupied(o) => (*o.get(), o.key().clone()),
        };
        // The slug is taken: try `slug-N` from its next suffix on.
        let mut count = next.max(1);
        let mut id = suffixed(&slug, count);
        while self.ids.contains_key(&id) {
            count += 1;
            id = suffixed(&slug, count);
        }
        self.ids.insert(id.clone(), 0);
        self.ids.insert(slug, count + 1);
        Some(id)
    }
}

/// `slug-count`, without the formatting machinery of `format!`.
fn suffixed(slug: &str, count: usize) -> String {
    let mut digits = [0u8; 20];
    let mut at = digits.len();
    let mut n = count;
    loop {
        at -= 1;
        digits[at] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    let mut id = String::with_capacity(slug.len() + 1 + digits.len() - at);
    id.push_str(slug);
    id.push('-');
    // ASCII digits only.
    id.push_str(std::str::from_utf8(&digits[at..]).unwrap());
    id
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

#[cfg(test)]
mod tests {
    #[test]
    fn repeated_and_reserved_ids() {
        let html = crate::to_html(
            "# A {#a-1}\n\n# A\n\n# A\n\n# A-1\n\n# A\n\n## a 2\n\n# A-2\n\n# 1st\n\n# 1st\n",
        );
        let ids: Vec<&str> = html
            .split("id=\"")
            .skip(1)
            .map(|s| &s[..s.find('"').unwrap()])
            .collect();
        assert_eq!(
            ids,
            ["a-1", "a", "a-2", "a-1-1", "a-3", "a-2-1", "a-2-2", "_1st", "_1st-1"]
        );
    }

    #[test]
    fn suffixed_counts() {
        assert_eq!(super::suffixed("a", 1), "a-1");
        assert_eq!(super::suffixed("a", 10), "a-10");
        assert_eq!(
            super::suffixed("é", usize::MAX),
            format!("é-{}", usize::MAX)
        );
    }
}
