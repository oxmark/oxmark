//! Syntax highlighting with [oxlight], a port of Comark's highlight plugin
//! (`@comark/plugin-shiki` 0.10, which runs Shiki).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use oxlight::{
    font_style, HighlightOptions, HighlightedCode, Highlighter, LineNode, ThemedToken,
    TokensResult, Transformer,
};

use crate::ast::{Attributes, Block, Code, CodeBlock, Node};
use crate::html::{escape_attr, escape_text, Attr, CodeInfo, Renderer};

/// The light theme Comark uses when none is given.
pub const DEFAULT_LIGHT_THEME: &str = "material-theme-lighter";
/// The dark theme Comark uses when none is given.
pub const DEFAULT_DARK_THEME: &str = "material-theme-palenight";

/// Syntax highlighting options, like the options of Comark's highlight
/// plugin.
///
/// The [`Highlighter`] holds the languages and themes; load them once and
/// share it between documents (and threads). A code block whose language is
/// not loaded keeps its text, with a plain `shiki` class, as in Comark.
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let mut highlighter = oxlight::Highlighter::new();
/// # let json = std::fs::read_to_string("tests/fixtures/shiki/langs/rust.json")?;
/// highlighter.load_language_json(&json)?;
/// # let light = std::fs::read_to_string("tests/fixtures/shiki/themes/github-light.json")?;
/// # let dark = std::fs::read_to_string("tests/fixtures/shiki/themes/github-dark.json")?;
/// highlighter.load_theme_json(&light)?;
/// highlighter.load_theme_json(&dark)?;
///
/// let html = oxmark::HtmlOptions {
///     highlight: Some(oxmark::Highlight::new(&highlighter).themes("github-light", "github-dark")),
///     ..Default::default()
/// };
/// let out = oxmark::to_html_with("```rust\nfn main() {}\n```", &Default::default(), &html);
/// assert!(out.starts_with(r#"<pre data-language="rust" class="shiki shiki-themes github-light github-dark dark:github-dark">"#));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Highlight<'a> {
    /// The languages and themes.
    pub highlighter: &'a Highlighter,
    /// The light theme (Comark's `themes.light`). When only one of `light`
    /// and `dark` is set, it is used for both and no CSS variables are
    /// written. With neither, Comark's defaults are used:
    /// [`DEFAULT_LIGHT_THEME`] and [`DEFAULT_DARK_THEME`].
    pub light: Option<&'a str>,
    /// The dark theme (Comark's `themes.dark`), written as `--shiki-dark`
    /// CSS variables. Setting it also adds a `dark:{name}` class to the
    /// `<pre>`, as in Comark.
    pub dark: Option<&'a str>,
    /// Highlight inline code with a `lang` (or `language`) attribute, as in
    /// `` `let a = 1`{lang="ts"} ``. Defaults to `true`.
    pub inline_code: bool,
    /// Give the `<pre>` a `style` with the background and foreground colors
    /// of the light theme, and of the dark theme as CSS variables
    /// (Comark's `preStyles`). Defaults to `false`.
    pub pre_styles: bool,
    /// The transformers of `@shikijs/transformers` applied to code
    /// blocks (Comark's `transformers`), such as
    /// [`Transformer::NotationDiff`] for `// [!code ++]` comments. Empty by
    /// default, as in Comark. Inline code is not transformed.
    pub transformers: &'a [Transformer],
    /// Highlight the code blocks of a document on several threads (up to
    /// 8) when they hold at least 8 KB of code. Defaults to `true`. Turn it
    /// off when documents are already rendered in parallel, as in a web
    /// server, where extra threads only compete for the same cores.
    pub parallel: bool,
}

impl PartialEq for Highlight<'_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.highlighter, other.highlighter)
            && self.light == other.light
            && self.dark == other.dark
            && self.inline_code == other.inline_code
            && self.pre_styles == other.pre_styles
            && self.transformers == other.transformers
            && self.parallel == other.parallel
    }
}

impl<'a> Highlight<'a> {
    /// Highlighting with Comark's default themes.
    pub fn new(highlighter: &'a Highlighter) -> Self {
        Highlight {
            highlighter,
            light: None,
            dark: None,
            inline_code: true,
            pre_styles: false,
            transformers: &[],
            parallel: true,
        }
    }

    /// Sets whether code blocks may be highlighted on several threads (see
    /// [`parallel`](Self::parallel)).
    pub fn parallel(mut self, parallel: bool) -> Self {
        self.parallel = parallel;
        self
    }

    /// Sets the line transformers of code blocks.
    pub fn transformers(mut self, transformers: &'a [Transformer]) -> Self {
        self.transformers = transformers;
        self
    }

    /// Sets the light and dark themes.
    pub fn themes(mut self, light: &'a str, dark: &'a str) -> Self {
        self.light = Some(light);
        self.dark = Some(dark);
        self
    }

    /// Uses one theme, without CSS variables.
    pub fn theme(mut self, theme: &'a str) -> Self {
        self.light = Some(theme);
        self.dark = None;
        self
    }
}

/// Highlighting options resolved once per rendered document.
#[derive(Debug)]
pub(crate) struct State<'a> {
    config: &'a Highlight<'a>,
    /// The oxlight options; `lang` is set for each block.
    options: HighlightOptions,
    /// ` dark:{name}`, when a dark theme is set.
    dark_class: String,
    /// The `style` of `<pre>`, with `pre_styles`.
    pre_style: Option<String>,
    /// Code blocks highlighted ahead, in parallel, by the address and length
    /// of their code, with their language.
    ready: HashMap<(usize, usize), (String, Option<Highlighted>)>,
}

/// A highlighted code block: plain tokens, or the lines left by the
/// transformers.
#[derive(Debug)]
enum Highlighted {
    Tokens(TokensResult),
    Lines(HighlightedCode),
}

/// Below this much code in highlighted blocks, a document is tokenized on
/// the calling thread: starting threads would cost more than they save.
const PARALLEL_MIN_BYTES: usize = 8 * 1024;
/// The most threads used for one document.
const PARALLEL_MAX_THREADS: usize = 8;

impl<'a> State<'a> {
    pub(crate) fn new(config: &'a Highlight<'a>) -> Self {
        let light = config.light.or(config.dark).unwrap_or(DEFAULT_LIGHT_THEME);
        let dark = config.dark.or(config.light).unwrap_or(DEFAULT_DARK_THEME);
        let mut themes = vec![("light", light)];
        if light != dark {
            themes.push(("dark", dark));
        }
        let mut options = HighlightOptions::with_themes("", themes);
        // Comark renders the tokens itself, so these only affect tokenizing.
        options.tabindex = None;
        options.transformers = config.transformers.to_vec();
        // Comark drops the `<pre>` style of Shiki, but `transformerStyleToClass`
        // turns it into a class first.
        options.root_style = options.transformers.contains(&Transformer::StyleToClass);
        let dark_class = config
            .dark
            .map(|name| format!(" dark:{name}"))
            .unwrap_or_default();
        let pre_style = config.pre_styles.then(|| {
            let colors = |name: &str| {
                let theme = config.highlighter.theme(name);
                let get = |key: &str| theme.and_then(|t| t.colors.get(key));
                (get("editor.background"), get("editor.foreground"))
            };
            let mut styles = Vec::new();
            let (bg, fg) = colors(light);
            if let Some(bg) = bg {
                styles.push(format!("background-color:{bg}"));
            }
            if let Some(fg) = fg {
                styles.push(format!("color:{fg}"));
            }
            if light != dark {
                let (bg, fg) = colors(dark);
                if let Some(bg) = bg {
                    styles.push(format!("--shiki-dark-bg:{bg}"));
                }
                if let Some(fg) = fg {
                    styles.push(format!("--shiki-dark:{fg}"));
                }
            }
            styles.join(";")
        });
        State {
            config,
            options,
            dark_class,
            pre_style,
            ready: HashMap::new(),
        }
    }

    /// Tokenizes the code blocks of a document on several threads when there
    /// is enough code, so that rendering only looks the results up. Blocks
    /// rendered without a result here are tokenized when they are reached.
    pub(crate) fn prepare<'d>(
        &mut self,
        blocks: &'d [Block<'d>],
        skip: &dyn Fn(&CodeBlock<'_>) -> bool,
    ) {
        if !self.config.parallel {
            return;
        }
        // `available_parallelism` reads cgroup files on Linux: ask once.
        static CPUS: OnceLock<usize> = OnceLock::new();
        let cpus = *CPUS.get_or_init(|| {
            std::thread::available_parallelism().map_or(1, |n| n.get().min(PARALLEL_MAX_THREADS))
        });
        if cpus < 2 {
            return;
        }
        let mut jobs: Vec<Job<'d>> = Vec::new();
        collect(blocks, skip, &mut jobs);
        let total: usize = jobs.iter().map(|job| job.code.len()).sum();
        let threads = cpus.min(jobs.len());
        if threads < 2 || total < PARALLEL_MIN_BYTES {
            return;
        }
        // Longest first, so that one long block does not start last.
        jobs.sort_by_key(|job| std::cmp::Reverse(job.code.len()));
        let next = AtomicUsize::new(0);
        let results: Vec<Mutex<Option<Option<Highlighted>>>> =
            jobs.iter().map(|_| Mutex::new(None)).collect();
        let work = || {
            let mut options = self.options.clone();
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(job) = jobs.get(i) else {
                    break;
                };
                let result = highlight(self.config.highlighter, &mut options, job);
                *results[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            }
        };
        std::thread::scope(|scope| {
            for _ in 1..threads {
                scope.spawn(work);
            }
            work();
        });
        for (job, result) in jobs.into_iter().zip(results) {
            if let Some(result) = result.into_inner().unwrap_or_else(|e| e.into_inner()) {
                self.ready.insert(
                    (job.code.as_ptr() as usize, job.code.len()),
                    (job.lang.to_owned(), result),
                );
            }
        }
    }

    /// Highlights a code block, or `None` when the language or a theme is
    /// missing.
    fn code_block(&mut self, job: &Job<'_>) -> Option<Highlighted> {
        let key = (job.code.as_ptr() as usize, job.code.len());
        if let Some((ready_lang, result)) = self.ready.remove(&key) {
            if ready_lang == job.lang {
                return result;
            }
        }
        highlight(self.config.highlighter, &mut self.options, job)
    }

    /// Tokenizes inline code, or `None` when the language or a theme is
    /// missing. Comark does not transform inline code.
    fn inline_tokens(&mut self, code: &str, lang: &str) -> Option<TokensResult> {
        self.options.lang.clear();
        self.options.lang.push_str(lang);
        self.config
            .highlighter
            .code_to_tokens(code, &self.options)
            .ok()
    }
}

/// A code block to highlight.
struct Job<'a> {
    code: &'a str,
    lang: &'a str,
    /// The rest of the info string, for [`Transformer::MetaHighlight`].
    meta: &'a str,
}

/// Highlights a code block: tokens without transformers (Comark's fast
/// path), lines with them (Comark runs Shiki's `codeToHast`).
fn highlight(
    highlighter: &Highlighter,
    options: &mut HighlightOptions,
    job: &Job<'_>,
) -> Option<Highlighted> {
    options.lang.clear();
    options.lang.push_str(job.lang);
    if options.transformers.is_empty() {
        return highlighter
            .code_to_tokens(job.code, options)
            .ok()
            .map(Highlighted::Tokens);
    }
    options.meta = (!job.meta.is_empty()).then(|| job.meta.to_owned());
    highlighter
        .code_to_lines(job.code, options)
        .ok()
        .map(Highlighted::Lines)
}

/// The code and language of the blocks that [`code_block`] highlights, in
/// `blocks` and the containers inside them.
fn collect<'a>(
    blocks: &'a [Block<'a>],
    skip: &dyn Fn(&CodeBlock<'_>) -> bool,
    out: &mut Vec<Job<'a>>,
) {
    for block in blocks {
        match block {
            Block::CodeBlock(code) if !skip(code) => {
                let info = CodeInfo::parse(&code.info);
                let lang = if info.language.is_empty() {
                    "text"
                } else {
                    info.language
                };
                let literal = code.literal.strip_suffix('\n').unwrap_or(&code.literal);
                out.push(Job {
                    code: literal,
                    lang,
                    meta: info.meta,
                });
            }
            Block::BlockQuote(q) => collect(&q.children, skip, out),
            Block::List(l) => l.items.iter().for_each(|i| collect(&i.children, skip, out)),
            Block::Component(c) => {
                collect(&c.children, skip, out);
                c.slots.iter().for_each(|s| collect(&s.children, skip, out));
            }
            Block::HtmlElement(e) => {
                for node in &e.children {
                    if let Node::Block(b) = node {
                        collect(std::slice::from_ref(b), skip, out);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Renders a highlighted code block (Comark's `highlightCodeBlocks`).
pub(crate) fn code_block(
    r: &mut Renderer<'_, '_>,
    info: &CodeInfo<'_>,
    code: &str,
    own: &[Attr<'_>],
    extra: &[&Attributes<'_>],
) {
    let Some(state) = r.highlight.as_mut() else {
        return;
    };
    // Shiki highlights a block without language as plain text.
    let lang = if info.language.is_empty() {
        "text"
    } else {
        info.language
    };
    let result = state.code_block(&Job {
        code,
        lang,
        meta: info.meta,
    });
    let mut class = match &result {
        Some(Highlighted::Tokens(result)) => format!("shiki {}", result.theme_name),
        Some(Highlighted::Lines(result)) => result.class.clone(),
        None => String::from("shiki"),
    };
    class.push_str(&state.dark_class);
    let pre_style = state.pre_style.take();
    r.open_tag_with_class("pre", own, extra, &class, pre_style.as_deref());
    if let Some(state) = r.highlight.as_mut() {
        state.pre_style = pre_style;
    }
    r.push("<code");
    if !info.language.is_empty() {
        r.push(" class=\"language-");
        escape_attr(r.out, info.language);
        r.push("\"");
    }
    r.push(">");
    let highlighted = |i: usize| {
        let n = u32::try_from(i + 1).unwrap_or(u32::MAX);
        info.highlights.contains(&n)
    };
    match result {
        // Comark 0.10 keeps each line break inside its line, so that
        // `.line { display: block }` neither doubles nor drops line breaks.
        Some(Highlighted::Tokens(result)) => {
            let last = result.tokens.len().saturating_sub(1);
            for (i, line) in result.tokens.iter().enumerate() {
                if highlighted(i) {
                    r.push("<span class=\"line highlight\">");
                } else {
                    r.push("<span class=\"line\">");
                }
                spans(r.out, line);
                if i < last {
                    r.push("\n");
                }
                r.push("</span>");
            }
        }
        Some(Highlighted::Lines(result)) => {
            let last = result.lines.len().saturating_sub(1);
            for (i, line) in result.lines.iter().enumerate() {
                r.push("<span class=\"");
                escape_attr(r.out, &line.class);
                if highlighted(i) {
                    r.push(" highlight");
                }
                r.push("\">");
                line_nodes(r.out, &line.children);
                if result.line_breaks && (i < last || result.trailing_newline) {
                    r.push("\n");
                }
                r.push("</span>");
            }
        }
        None => escape_text(r.out, code),
    }
    r.push("</code></pre>\n");
}

/// Renders highlighted inline code, when it has a loaded `lang`. Returns
/// `false` when the code is not highlighted.
pub(crate) fn inline_code(r: &mut Renderer<'_, '_>, code: &Code<'_>) -> bool {
    let Some(state) = r.highlight.as_mut() else {
        return false;
    };
    if !state.config.inline_code {
        return false;
    }
    let lang = match code
        .attrs
        .get("lang")
        .or_else(|| code.attrs.get("language"))
    {
        Some(lang) => lang.trim(),
        None => return false,
    };
    // Comark highlights only the languages that are loaded. `ts-type` and
    // `vue-html` need grammar contexts, which oxlight does not support.
    if lang.is_empty() || state.config.highlighter.language(lang).is_none() {
        return false;
    }
    let Some(result) = state.inline_tokens(&code.literal, lang) else {
        return false;
    };
    let class = format!("shiki {}{}", result.theme_name, state.dark_class);
    r.open_tag_with_class("code", &[], &[&code.attrs], &class, None);
    let mut empty = true;
    for (i, line) in result.tokens.iter().enumerate() {
        if i > 0 {
            r.push("\n");
        }
        empty &= line.is_empty();
        spans(r.out, line);
    }
    if empty && result.tokens.len() <= 1 {
        escape_text(r.out, &code.literal);
    }
    r.push("</code>");
    true
}

/// Comark's `tokensToSpans`: whitespace-only tokens are carried into the
/// next token, unless one of them is underlined or struck through.
fn spans(out: &mut String, line: &[ThemedToken]) {
    let decorated =
        |t: &ThemedToken| t.font_style & (font_style::UNDERLINE | font_style::STRIKETHROUGH) != 0;
    let mut carry: Option<(usize, usize)> = None;
    for (t, token) in line.iter().enumerate() {
        let can_merge = !decorated(token);
        let blank = !token.content.is_empty() && token.content.chars().all(char::is_whitespace);
        if can_merge && blank && t + 1 < line.len() {
            carry = Some((carry.map_or(t, |c| c.0), t + 1));
        } else if let Some((from, to)) = carry.take() {
            if can_merge {
                open_span(out, token);
                for c in &line[from..to] {
                    escape_text(out, &c.content);
                }
                escape_text(out, &token.content);
                out.push_str("</span>");
            } else {
                out.push_str("<span>");
                for c in &line[from..to] {
                    escape_text(out, &c.content);
                }
                out.push_str("</span>");
                open_span(out, token);
                escape_text(out, &token.content);
                out.push_str("</span>");
            }
        } else {
            open_span(out, token);
            escape_text(out, &token.content);
            out.push_str("</span>");
        }
    }
    if let Some((from, to)) = carry {
        out.push_str("<span>");
        for c in &line[from..to] {
            escape_text(out, &c.content);
        }
        out.push_str("</span>");
    }
}

/// Writes `<span style="...">`, with Shiki's `getTokenStyleObject`.
/// The spans of a transformed line (Comark's `hastToNode` then its renderer).
fn line_nodes(out: &mut String, nodes: &[LineNode]) {
    for node in nodes {
        match node {
            LineNode::Span(span) => {
                out.push_str("<span");
                for (key, value) in &span.attributes {
                    out.push(' ');
                    out.push_str(key);
                    out.push_str("=\"");
                    escape_attr(out, value);
                    out.push('"');
                }
                out.push('>');
                line_nodes(out, &span.children);
                out.push_str("</span>");
            }
            LineNode::Text(text) => escape_text(out, text),
        }
    }
}

fn open_span(out: &mut String, token: &ThemedToken) {
    let start = out.len();
    out.push_str("<span style=\"");
    let styles = out.len();
    let mut sep = false;
    let mut decl = |out: &mut String, key: &str, value: &str| {
        if sep {
            out.push(';');
        }
        sep = true;
        escape_attr(out, key);
        out.push(':');
        escape_attr(out, value);
    };
    if let Some(style) = &token.html_style {
        for (k, v) in style {
            decl(out, k, v);
        }
    } else {
        if let Some(color) = token.color.as_deref().filter(|c| !c.is_empty()) {
            decl(out, "color", color);
        }
        if let Some(bg) = token.bg_color.as_deref().filter(|c| !c.is_empty()) {
            decl(out, "background-color", bg);
        }
        let fs = token.font_style;
        if fs & font_style::ITALIC != 0 {
            decl(out, "font-style", "italic");
        }
        if fs & font_style::BOLD != 0 {
            decl(out, "font-weight", "bold");
        }
        match (
            fs & font_style::UNDERLINE != 0,
            fs & font_style::STRIKETHROUGH != 0,
        ) {
            (true, true) => decl(out, "text-decoration", "underline line-through"),
            (true, false) => decl(out, "text-decoration", "underline"),
            (false, true) => decl(out, "text-decoration", "line-through"),
            (false, false) => {}
        }
    }
    if out.len() == styles {
        out.truncate(start);
        out.push_str("<span>");
    } else {
        out.push_str("\">");
    }
}
