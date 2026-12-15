//! The code that the HTML renderer highlights, for callers that load
//! grammars before rendering: a language server, or a PHP extension whose
//! grammars come from a PHP callback.

use crate::ast::{Block, Code, CodeBlock, Document, HtmlElement, Inline, Node};
use crate::html::{info_language, is_blocked, is_void};
use crate::{HtmlOptions, Mermaid};

/// A code element that [`render_html`](crate::render_html) highlights when
/// [`HtmlOptions::highlight`] is set and its highlighter knows the language.
#[derive(Debug)]
pub enum CodeRef<'a, 'd> {
    /// A code block. It is mutable, so that a caller can write a language
    /// it detected at the start of the info string before rendering.
    Block(&'a mut CodeBlock<'d>),
    /// Inline code with a `lang` or `language` attribute.
    Inline(&'a Code<'d>),
}

impl CodeRef<'_, '_> {
    /// The language the renderer looks up: the first word of a code block's
    /// info string, or the `lang` (else `language`) attribute of inline
    /// code, trimmed. `None` for plain text.
    pub fn language(&self) -> Option<&str> {
        match self {
            CodeRef::Block(code) => Some(info_language(&code.info)),
            CodeRef::Inline(code) => code_language(code),
        }
        .filter(|language| !language.is_empty())
    }
}

fn code_language<'c>(code: &'c Code<'_>) -> Option<&'c str> {
    code.attrs
        .get("lang")
        .or_else(|| code.attrs.get("language"))
        .map(str::trim)
}

/// Calls `f` for each code element that rendering `document` with `options`
/// hands to the highlighter, in document order: the code blocks and the
/// inline code with a language, except those the renderer drops (inside a
/// blocked or void component or HTML element) and the Mermaid fences it
/// draws as diagrams. `options.highlight` itself is not needed: this finds
/// the grammars to load before the highlighter is built.
///
/// ```
/// use oxmark::{for_each_code, HtmlOptions};
///
/// let mut document = oxmark::parse("```rust\nfn main() {}\n```\n\n`x`{lang=ts}");
/// let mut languages = Vec::new();
/// for_each_code(&mut document, &HtmlOptions::default(), |code| {
///     languages.extend(code.language().map(str::to_owned));
/// });
/// assert_eq!(languages, ["rust", "ts"]);
/// ```
pub fn for_each_code<'d>(
    document: &mut Document<'d>,
    options: &HtmlOptions<'_>,
    f: impl FnMut(CodeRef<'_, 'd>),
) {
    let mut visitor = Visitor { options, f };
    visitor.blocks(&mut document.children);
    for footnote in &mut document.footnotes {
        visitor.inlines(&mut footnote.children);
    }
}

struct Visitor<'o, F> {
    options: &'o HtmlOptions<'o>,
    f: F,
}

impl<'d, F: FnMut(CodeRef<'_, 'd>)> Visitor<'_, F> {
    fn blocks(&mut self, blocks: &mut [Block<'d>]) {
        for block in blocks {
            self.block(block);
        }
    }

    fn block(&mut self, block: &mut Block<'d>) {
        match block {
            Block::Paragraph(p) => self.inlines(&mut p.children),
            Block::Heading(h) => self.inlines(&mut h.children),
            Block::BlockQuote(q) => self.blocks(&mut q.children),
            Block::List(list) => {
                for item in &mut list.items {
                    self.blocks(&mut item.children);
                }
            }
            Block::CodeBlock(code) => {
                if self.highlighted(code) {
                    (self.f)(CodeRef::Block(code));
                }
            }
            Block::Table(table) => {
                for cell in table
                    .header
                    .iter_mut()
                    .chain(table.rows.iter_mut().flatten())
                {
                    self.inlines(cell);
                }
            }
            Block::Component(c) => {
                if !is_blocked(self.options, &c.name, &c.attrs) && !is_void(&c.name) {
                    self.blocks(&mut c.children);
                    for slot in &mut c.slots {
                        self.blocks(&mut slot.children);
                    }
                }
            }
            Block::HtmlElement(e) => self.html_element(e),
            Block::ThematicBreak | Block::HtmlBlock(_) | Block::HtmlComment(_) => {}
        }
    }

    /// Whether a code block reaches the highlighter rather than being drawn
    /// as a Mermaid diagram.
    fn highlighted(&self, code: &CodeBlock<'_>) -> bool {
        if !crate::mermaid::is_mermaid(code) {
            return true;
        }
        match self.options.mermaid {
            Mermaid::Off => true,
            Mermaid::Component { .. } => false,
            #[cfg(feature = "mermaid")]
            Mermaid::Svg(options) => !crate::mermaid::parses(code, options),
        }
    }

    fn inlines(&mut self, inlines: &mut [Inline<'d>]) {
        for inline in inlines {
            self.inline(inline);
        }
    }

    fn inline(&mut self, inline: &mut Inline<'d>) {
        match inline {
            Inline::Code(code) => {
                let inline_code = self
                    .options
                    .highlight
                    .as_ref()
                    .is_none_or(|h| h.inline_code);
                if inline_code && code_language(code).is_some_and(|l| !l.is_empty()) {
                    (self.f)(CodeRef::Inline(code));
                }
            }
            Inline::Emphasis(e)
            | Inline::Strong(e)
            | Inline::Strikethrough(e)
            | Inline::Span(e) => {
                self.inlines(&mut e.children);
            }
            Inline::Component(c) => {
                if !is_blocked(self.options, &c.name, &c.attrs) && !is_void(&c.name) {
                    self.inlines(&mut c.children);
                }
            }
            Inline::Link(link) => self.inlines(&mut link.children),
            Inline::HtmlElement(e) => self.html_element(e),
            // An image renders its content as plain `alt` text.
            Inline::Text(_)
            | Inline::SoftBreak
            | Inline::HardBreak
            | Inline::Html(_)
            | Inline::Image(_)
            | Inline::FootnoteReference(_)
            | Inline::HtmlComment(_) => {}
        }
    }

    fn html_element(&mut self, e: &mut HtmlElement<'d>) {
        if is_blocked(self.options, &e.tag, &e.attrs) || is_void(&e.tag) {
            return;
        }
        for node in &mut e.children {
            match node {
                Node::Block(block) => self.block(block),
                Node::Inline(inline) => self.inline(inline),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn languages(markdown: &str, options: &HtmlOptions<'_>) -> Vec<String> {
        let mut document = crate::parse_with(
            markdown,
            &crate::Options {
                html: true,
                footnotes: true,
                ..crate::Options::default()
            },
        );
        let mut languages = Vec::new();
        for_each_code(&mut document, options, |code| {
            languages.push(code.language().unwrap_or("").to_owned());
        });
        languages
    }

    #[test]
    fn finds_code_wherever_it_is_rendered() {
        let markdown = r#"> - A **[`let n = 1`{language=" ts "}](/example)**.

| `value`{lang="json"} |
| -------------------- |

::card
<span>`body`{lang="html"}</span>

#footer
```rust[main.rs]{1}
fn main() {}
```
::

> [!NOTE]
> ```toml
> a = 1
> ```

<details><summary>x</summary>

```go
package main
```

</details>

    indented

Note[^1].

[^1]: `x`{lang=sql}
"#;
        assert_eq!(
            languages(markdown, &HtmlOptions::default()),
            ["ts", "json", "html", "rust", "toml", "go", "", "sql"]
        );
    }

    #[test]
    fn skips_code_the_renderer_drops() {
        let markdown = r#"Plain `code` and `x`{lang="" language="rust"}.

![`alt`{lang="js"}](image.png)

<span as="SCRIPT">`x`{lang="sql"}</span>

:br[`x`{lang="xml"}]

::script
```typescript
const x = 1
```
::
"#;
        assert!(languages(markdown, &HtmlOptions::default()).is_empty());
        // Without sanitizing, blocked components are rendered.
        let unsafe_options = HtmlOptions {
            sanitize: false,
            ..HtmlOptions::default()
        };
        assert_eq!(languages(markdown, &unsafe_options), ["sql", "typescript"]);
    }

    #[test]
    fn mermaid_fences_follow_the_mermaid_option() {
        let markdown = "```mermaid\ngraph TD\nA-->B\n```\n";
        assert_eq!(languages(markdown, &HtmlOptions::default()), ["mermaid"]);
        let component = HtmlOptions {
            mermaid: Mermaid::COMPONENT,
            ..HtmlOptions::default()
        };
        assert!(languages(markdown, &component).is_empty());
    }

    #[cfg(feature = "mermaid")]
    #[test]
    fn only_mermaid_fences_that_fall_back_to_code_are_highlighted() {
        let options = oxmaid::RenderOptions::default();
        let svg = HtmlOptions {
            mermaid: Mermaid::Svg(&options),
            ..HtmlOptions::default()
        };
        assert!(languages("```mermaid\ngraph TD\nA-->B\n```\n", &svg).is_empty());
        assert_eq!(
            languages("```mermaid\nnot a diagram\n```\n", &svg),
            ["mermaid"]
        );
    }

    #[test]
    fn a_detected_language_can_be_written_into_the_info_string() {
        let mut document = crate::parse("```[main.rs]{1}\nfn main() {}\n```\n");
        for_each_code(&mut document, &HtmlOptions::default(), |code| {
            if let CodeRef::Block(block) = code {
                block.info = format!("rust {}", block.info).into();
            }
        });
        let html = crate::render_html(&document, &HtmlOptions::default());
        assert!(
            html.contains(r#"data-language="rust" data-filename="main.rs""#),
            "{html}"
        );
    }
}
