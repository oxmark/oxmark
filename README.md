<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/oxmark/oxmark/main/.github/assets/banner-dark.png">
    <img alt="oxmark" src="https://raw.githubusercontent.com/oxmark/oxmark/main/.github/assets/banner-light.png" width="100%">
  </picture>
</h1>

A fast Rust implementation of Comark (Markdown with components).

**Documentation:** [oxmark.org](https://oxmark.org/rust/oxmark), with [guides](https://oxmark.org/guide/getting-started), the [Comark syntax](https://oxmark.org/rust/comark-syntax) and a [migration guide from Comark](https://oxmark.org/migrate/comark). API reference on [docs.rs](https://docs.rs/oxmark).

> **Status:** early development. The parser passes the whole
> [CommonMark 0.31.2](https://spec.commonmark.org/0.31.2/) test suite
> (652/652 examples), the [GFM](https://github.github.com/gfm/) extension
> examples, and 270 of the 271 runnable SPEC examples of Comark 0.10.1 (the
> last one is a deliberate difference, see below).

## Features

- CommonMark 0.31.2, fully compliant.
- GFM extensions: tables, strikethrough, task lists, extended autolinks, and the
  raw HTML tag filter. All are enabled by default and can be turned off one by
  one.
- Comark syntax, checked against Comark's own SPEC examples:
  - block components (`::alert{type="info"}` ... `::`), nested with more
    colons, with YAML props (a `---` block or a ```` ```yaml [props] ```` fence)
    and named slots (`#title`);
  - inline components (`:badge[New]{color="green"}`, `:icon{name="x"}`);
  - spans (`[text]{.class}`) and attributes (`{.class #id key="value"}`) on
    inline elements, paragraphs, headings and list items;
  - YAML frontmatter, with `:attr="frontmatter.key"` bindings;
  - GFM alerts (`> [!NOTE]`);
  - raw HTML parsed into elements, with the Markdown between tags parsed too
    (`<div>\n**bold**\n</div>`), and tags left open closed at the end;
  - heading ids (flat or nested) and footnotes (opt-in), with the same slugs
    and markup as Comark.
- A typed syntax tree ([`oxmark::ast`](src/ast.rs)) that borrows text from the
  input whenever possible.
- Incremental Markdown previews for streaming AI output.
- An HTML renderer that is **safe by default** for untrusted input.
- Optional code highlighting (oxlight) and Mermaid diagrams (oxmaid), with
  the markup of Comark's plugins.
- Linear-time parsing on hostile input, bounded nesting, no `unsafe` code and
  no runtime dependencies without the optional features.

## Usage

```rust
// Markdown to HTML, with safe defaults.
let html = oxmark::to_html("Hello *world*!");
assert_eq!(html, "<p>Hello <em>world</em>!</p>\n");

// Or work on the tree.
use oxmark::ast::{Block, Inline};

let doc = oxmark::parse("# Title\n\nSome `code`.");
match &doc.children[0] {
    Block::Heading(h) => assert_eq!(h.level, 1),
    _ => unreachable!(),
}
let html = oxmark::render_html(&doc, &oxmark::HtmlOptions::default());
```

The document also gives the data a page needs around the HTML:
`doc.frontmatter_json()` returns the frontmatter as JSON (Comark's `data`),
and `doc.headings()` lists the top-level headings with their level, id and
plain text, for a table of contents.

Options are split in two: `oxmark::Options` selects the syntax extensions,
and `oxmark::HtmlOptions` controls rendering. `Options::default()` follows
Comark's defaults (GFM, heading ids, components, attributes, frontmatter and
alerts); `Options::gfm()` and `Options::commonmark()` give plain GFM and strict
CommonMark.

The HTML follows Comark by default (`HtmlStyle::Comark`): a component with a
single paragraph loses its `<p>`, list items keep theirs, code blocks carry
`data-language`, `data-filename` and `data-meta`, and void tags have no slash.
`HtmlStyle::CommonMark` gives the reference CommonMark output instead.

```rust
let html = oxmark::to_html("::alert{type=\"info\"}\nBe **careful**.\n::");
assert_eq!(html, "<alert type=\"info\">Be <strong>careful</strong>.</alert>\n");

let html = oxmark::to_html("A :badge[new]{.green} [word]{title=\"Hi\"}.");
assert_eq!(
    html,
    "<p>A <badge class=\"green\">new</badge> <span title=\"Hi\">word</span>.</p>\n"
);
```

```rust
let options = oxmark::Options { footnotes: true, ..Default::default() };
let html = oxmark::to_html_with(
    "Text[^1].\n\n[^1]: The note.",
    &options,
    &oxmark::HtmlOptions::default(),
);
assert!(html.contains(r##"<a href="#fn-1" id="fnref-1">[1]</a>"##));
```

Like in Comark, a `[text]` that is not a link is a span, so shortcut
reference links (`[label]` alone) are only links when components are off.

Differences with Comark, on purpose:

- Components and HTML elements that can run code or load content (`script`,
  `iframe`, `style`, `object`, ...) are dropped with their content, even when
  Comark's security plugin would keep them (see [Security](#security)).
- In text, `&` is escaped wherever a browser could read a character
  reference, so `\&amp;` shows `&amp;` as written.
- Footnote definitions hold inline Markdown (Comark keeps them as plain text),
  a footnote referenced several times gets unique ids (`fnref-a`, `fnref-a-2`),
  and heading text is not NFC-normalized before computing its id.

## Streaming AI Markdown

Use `StreamParser` when text arrives in chunks. Feed it decoded UTF-8 text and
render a preview when the UI is ready to update.

```rust
use oxmark::{render_html, HtmlOptions, StreamParser};

let mut stream = StreamParser::default();
let html = HtmlOptions::default();

stream.push("Hello **wor");
assert_eq!(render_html(&stream.preview(), &html), "<p>Hello <strong>wor</strong></p>\n");

stream.push("ld**!");
let finished = stream.finish();
assert_eq!(render_html(&finished, &html), "<p>Hello <strong>world</strong>!</p>\n");
```

Previews temporarily close unfinished inline markup such as emphasis and code
spans. Open code fences, component blocks, and GFM tables can render as they
fill in. Incomplete links and images can show their labels before a
destination is available. `finish()` returns the same AST as parsing the received text in
one call with the same options.

Replace the previous HTML when rendering a preview. Later text can change
earlier output, for example when a link reference definition arrives. Oxmark
retains parsed block state and caches eligible inline results in closed blocks.
Each preview still builds a whole document and runs any document-wide
processing needed for heading IDs, footnotes, and HTML, so it costs about as
much as parsing the text received so far, and rendering it costs the same
again. A preview after every token makes a long answer quadratic: streamed in
6-byte chunks with a preview each, an 80 KB list took a minute of CPU time.
Call `preview()` at a fixed pace instead, for example once per animation frame
or every 50 to 100 ms, and only when text arrived since the last one.

## Code highlighting and Mermaid diagrams

Two optional Cargo features plug in the other Oxmark crates. Both are off by
default, so the core keeps no dependencies.

```toml
[dependencies]
oxmark = { version = "...", features = ["highlight", "mermaid"] }
```

### Highlighting (`highlight` feature)

Code blocks and inline code are highlighted with
[oxlight](https://github.com/oxmark/oxlight), a Rust port of Shiki, in the
same HTML as Comark 0.10's `@comark/plugin-shiki`: a light and a dark theme
as `--shiki-dark` CSS variables, `line` spans that hold their line break (so
`.line { display: block }` works), the
`highlight` class on lines picked with `{1,3-5}`, and inline code with a
`lang` attribute (`` `let a = 1`{lang="ts"} ``).

```rust,ignore
let mut highlighter = oxmark::oxlight::Highlighter::new();
highlighter.load_language_json(&std::fs::read_to_string("typescript.json")?)?;
highlighter.load_theme_json(&std::fs::read_to_string("github-light.json")?)?;
highlighter.load_theme_json(&std::fs::read_to_string("github-dark.json")?)?;

let html = oxmark::HtmlOptions {
    highlight: Some(oxmark::Highlight::new(&highlighter).themes("github-light", "github-dark")),
    ..Default::default()
};
let out = oxmark::to_html_with("```ts\nconst a = 1\n```", &oxmark::Options::default(), &html);
// <pre data-language="ts" class="shiki shiki-themes github-light github-dark dark:github-dark"><code class="language-ts"><span class="line">...
```

Load the languages and themes once (oxlight reads Shiki's JSON files, it does
not bundle them yet) and share the `Highlighter` between documents and
threads; grammars are compiled on first use. `Highlight` mirrors Comark's
options: `light` and `dark` themes (Comark's defaults,
`material-theme-lighter` and `material-theme-palenight`, when none is set),
`inline_code` and `pre_styles`. A block whose language is not loaded keeps
its plain text with a `shiki` class, as in Comark.

To load only the grammars a document needs, walk it with `for_each_code`
before rendering: it reports each code block and inline code that the
renderer hands to the highlighter with the same `HtmlOptions` (it skips
blocked components and the Mermaid fences drawn as diagrams), and lets you
write a detected language into a block's info string.

When a document holds 8 KB of highlighted code or more, its code blocks are
highlighted on several threads (up to 8). A server that already renders
documents in parallel can turn this off with `.parallel(false)`, so that
requests do not compete for the same cores.

The highlighted HTML is written by oxmark: code is escaped like any other
text, and the attributes of `::pre` components and inline code go through the
usual security rules. Theme colors are written as they are in the theme
files, so only load themes you trust.

#### Annotations (Shiki transformers)

`Highlight::transformers` applies the transformers of
`@shikijs/transformers` (all 14 that need no options, see
[oxlight](https://github.com/oxmark/oxlight#transformers)) to code blocks,
like Comark's `transformers` option.
They are off by default, as in Comark:

```rust,ignore
use oxmark::oxlight::Transformer;

let highlight = oxmark::Highlight::new(&highlighter)
    .themes("github-light", "github-dark")
    .transformers(&[
        Transformer::NotationDiff,       // // [!code ++], // [!code --]
        Transformer::NotationHighlight,  // // [!code highlight], // [!code hl:3]
        Transformer::NotationFocus,      // // [!code focus]
        Transformer::NotationErrorLevel, // // [!code error], warning, info
    ]);
```

The notation comments are removed, a line holding only a notation is
dropped, and the classes of Shiki go on the lines (`diff add`, `highlighted`,
`focused`, `error`...) and on the `<pre>` (`has-diff`, `has-focused`...).
Style them as the [Shiki documentation](https://shiki.style/packages/transformers)
shows. `Transformer::MetaHighlight` reads the rest of the info string
(`data-meta`); Comark's own `{1,3-5}` keeps working on top of the
transformers. Inline code is not transformed, as in Comark.

The other transformers work the same way: `Transformer::RenderLineNumber`,
`RenderWhitespace`, `RenderIndentGuides` (`{indent:4}` in the info string),
`NotationWordHighlight` (`// [!code word:x]`), `MetaWordHighlight` (`/x/` in
the info string), `RemoveLineBreak`, `RemoveNotationEscape`, and
`StyleToClass`, whose CSS comes from `highlighter.style_to_class_css()`.
`RemoveComments` removes comments, where Comark leaves the block
unhighlighted (it does not pass `includeExplanation` to Shiki). A block whose
transformers fail, like a `/word/` decoration after a removed line, is left
unhighlighted, as in Comark.

Not ported: custom transformers, `transformerNotationMap` and
`transformerCompactLineOptions` (they need options), and the `ts-type` and
`vue-html` inline grammar contexts.

### Mermaid (`HtmlOptions::mermaid`, `mermaid` feature)

A fence whose info string starts with `mermaid` is a diagram, as in Comark.
Props can follow it: ```` ```mermaid {.wide #flow title="Flow"} ````.

- `Mermaid::Off` (default): an ordinary code block.
- `Mermaid::Component { theme, theme_dark }` (no feature needed): the output
  of Comark's mermaid plugin, `<mermaid content="...">`, for diagrams drawn in
  the browser.
- `Mermaid::Svg(&oxmaid::RenderOptions)` (`mermaid` feature): the diagram is
  drawn on the server by [oxmaid](https://github.com/oxmark/oxmaid), a Rust
  port of Mermaid, in the markup of Comark's `Mermaid` component:
  `<div class="mermaid" style="display: flex; ..."><svg>...</svg></div>`.
  Each SVG gets the id `{id_prefix}-0`, `{id_prefix}-1`... and its styles are
  scoped to it; give each document of a page its own `id_prefix`. A diagram
  oxmaid cannot draw (a syntax error, or a diagram type it does not know) is
  rendered as a code block.

```rust,ignore
let svg = oxmark::oxmaid::RenderOptions::default();
let html = oxmark::HtmlOptions { mermaid: oxmark::Mermaid::Svg(&svg), ..Default::default() };
```

Diagrams look like Mermaid 13's, whose default theme draws every type in the
Neo look; a diagram picks another one with `theme` in its configuration. For
Mermaid 12's output, enable the `mermaid12` feature and start from
`oxmaid::RenderOptions::mermaid12()`. The feature adds several megabytes to a
binary.

A formula in a label (`$$x^2$$`) stays as text, unless your crate enables
oxmaid's `math` feature: `oxmaid = { version = "0.9", default-features = false,
features = ["math"] }`.

The SVG is safe to inline: oxmaid escapes text and attributes, keeps only
plain inline tags (`<b>`, `<em>`...) in labels, turns `javascript:` links
into `about:blank`, and drops unsafe style values; the props of the fence go
through the usual security rules. `tests/mermaid.rs` checks this with XSS
payloads.

Differences with Comark: a Mermaid fence inside a component is kept (Comark
drops it), and oxmark escapes `&` in highlighted code as in other text.

On a document with 100 code blocks (43 KB), oxmark with oxlight renders in
about 275 ms, against 880 ms for Comark with Shiki's JavaScript engine.

## Security

The default `HtmlOptions` are meant for untrusted input:

| Threat | Default behavior |
| --- | --- |
| Raw HTML (`<script>`, `<img onerror=...>`, HTML blocks) | Parsed into elements, like in Comark (`Options::html`), then rendered with the rules below: `<img src=x onerror=alert(1)>` gives `<img src="x">`. A `>` inside an HTML comment is escaped, so `--!>` cannot end it early. With `Options::html` off, raw HTML is escaped and shown as text (`RawHtml::Escape`), or dropped (`RawHtml::Omit`). |
| Dangerous URL schemes | `javascript:`, `vbscript:`, `file:` and `data:` URLs become an empty `href`/`src`. `data:image/{png,gif,jpeg,webp}` stays allowed for images. The check decodes entities and ignores case, leading control characters, tabs and line breaks, like browsers do. |
| Attribute injection | URLs are percent-encoded; titles, alt text, info strings and all text are HTML-escaped. |
| Attributes of components, HTML elements and `{...}` lists | Comark's security rules, on by default (`sanitize`): event handlers (`onclick`, `@click`, `:onClick`), `*html` props (`v-html`, `innerHTML`), `srcdoc`, `formaction`, unsafe URLs in `href`, `src`, `srcset`, `action`, `poster`, ... and `style` with `javascript:`, `expression(` or `url(data:text` are dropped. Values are checked as the browser reads them, with character references and JSON bindings decoded. |
| Dangerous components and HTML elements | `script`, `style`, `iframe`, `object`, `embed`, `base`, `meta`, `link`, `textarea`, `title`, `noscript`, `xmp` and other such tags are dropped with their content, also through `as` or `is`; an `object` never gets attributes. |
| `U+0000` | Replaced by `U+FFFD`, as the spec requires. |
| Denial of service | Pathological inputs (see `tests/pathological.rs`), including unclosed components, spans, attribute lists, props and HTML tags, run in linear time; container and inline nesting are capped at 100 levels, open HTML tags at 64; YAML nesting is capped; table auto-completion is capped. What bindings and link references copy is capped at 1 MiB plus four times the size of the document: past that, they are written unresolved. |

With `Options::html` off, `RawHtml::Allow` passes raw HTML through. It keeps the GFM tag filter
(`<script>`, `<style>`, `<iframe>`, ... are neutralized) unless `tagfilter` is
turned off, but it is not a sanitizer: only use it with trusted input or
sanitize the output. `HtmlOptions::trusted()` turns every protection off;
`HtmlOptions::commonmark_trusted()` does the same and matches the CommonMark
reference output.

## Performance

**Against Comark.** oxmark renders the same Markdown as
[Comark](https://github.com/comarkdown/comark), the JavaScript library it
ports, 15 to 22 times faster, and 6.5 times faster once code is highlighted.
oxmark 0.4.0 with oxlight 0.2.0 against Comark 0.10 on Node 22, same files,
same machine (4 vCPU cloud container), default options on both sides, median
of three alternated sessions on 2026-12-12:

| Input | oxmark 0.4 | Comark 0.10 | Speedup |
| --- | ---: | ---: | ---: |
| 214 real-world READMEs, 899 KB | 10.7 ms | 164 ms | **15×** |
| Short document (143 bytes), rendered 1,000 times | 3.0 ms | 66 ms | **22×** |
| Markdown with 228 KB of Rust code, highlighted in light and dark themes | 50 ms (oxlight 0.2) | 325 ms (`@comark/plugin-shiki`) | **6.5×** |

**Gains of oxlight 0.2.0** (oxlight #33 to #37: one tokenizing pass for all
themes, a Shiki-style prefilter, and [ferroni](https://crates.io/crates/ferroni)'s
multi-pattern scanner in place of Oniguruma). With the same oxmark, the
highlighted document drops from 144 ms with oxlight 0.1.3 to 45 ms with
oxlight 0.2.0 (**×3.2**), with byte-for-byte identical HTML. Markdown
without code does not change.

oxmark depends on oxlight 0.3 since 0.6.0, so these gains are part of the
`highlight` feature. The
[whole-stack comparison](docs/performance.md#whole-stack-comparison-2026-12-12)
gives the method, the commands to rerun these numbers, the oxlight and oxmaid
rows, and the [2026-12-08 round](docs/performance.md#whole-stack-comparison-2026-12-08)
before it.

The parser follows the CommonMark reference algorithms with an arena-based
block tree and inline list, then builds the public tree in one pass. Text is
borrowed from the input when it needs no transformation. Run
`cargo bench --locked --bench performance` to measure parsing, rendering, and
conversion. Among Rust engines, on 835 KB of READMEs, `Options::gfm()` renders
at about 148 MB/s, against 234 MB/s for pulldown-cmark and 105 MB/s for comrak
([comparison](docs/performance.md#comparison-with-other-rust-engines),
measured before the 2026-12-08 optimizations).

## WebAssembly

The core and the `mermaid` feature compile for `wasm32-unknown-unknown` and
`wasm32-wasip1`. The `highlight` feature does not yet, because Oniguruma is a
C library. See [the WebAssembly note](docs/wasm.md) for measurements and a
proposed path.

## Development

```sh
cargo test                          # spec suites, security and pathological tests
cargo run --example md2html < README.md
```

`tests/fixtures` holds the spec examples, extracted with
`scripts/extract_spec.py`, and Comark's SPEC examples, extracted from the
Comark repository with `scripts/extract_comark_spec.py`. `src/tables.rs` (HTML entities and Unicode classes)
is generated by `scripts/gen_tables.py`.

## Releases

Releases are managed by [release-please](https://github.com/googleapis/release-please) and published to crates.io from GitHub Actions with [trusted publishing](https://crates.io/docs/trusted-publishing), so no crates.io token is stored in the repository.

The release workflow waits for registry versions of the production dependencies,
then verifies the Cargo package before release-please runs.

## License

Apache-2.0

---

Oxmark is maintained by [Cigalis](https://cigalis.fr).
