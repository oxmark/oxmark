//! Hostile inputs that must parse in roughly linear time and without
//! overflowing the stack. Adapted from cmark's pathological tests.

use std::time::{Duration, Instant};

fn check(name: &str, input: &str) {
    let start = Instant::now();
    let html = oxmark::to_html(input);
    let elapsed = start.elapsed();
    assert!(
        !html.is_empty() || input.trim().is_empty(),
        "{name}: empty output"
    );
    // Generous bound for unoptimized builds on slow CI machines.
    assert!(
        elapsed < Duration::from_secs(10),
        "{name}: took {elapsed:?} for {} bytes",
        input.len()
    );
    eprintln!("{name}: {elapsed:?} for {} bytes", input.len());
}

fn rep(s: &str, n: usize) -> String {
    s.repeat(n)
}

#[test]
fn emphasis() {
    check(
        "nested strong emph",
        &format!("{}b{}", rep("*a **a ", 30000), rep(" a** a*", 30000)),
    );
    check("many emph closers with no openers", &rep("a_ ", 50000));
    check("many emph openers with no closers", &rep("_a ", 50000));
    check("mismatched openers and closers", &rep("*a_ ", 50000));
    check(
        "openers and closers multiple of 3",
        &format!("a**b{}", rep("c* ", 50000)),
    );
    check(
        "deep emphasis",
        &format!("{}a{}", rep("*", 50000), rep("*", 50000)),
    );
    check("many delimiters", &rep("*", 100000));
    check("strikethrough", &rep("~~a ", 50000));
}

#[test]
fn links() {
    check("many link closers with no openers", &rep("a]", 50000));
    check("many link openers with no closers", &rep("[a", 50000));
    check("link openers and emph closers", &rep("[ a_", 50000));
    check("pattern [ (](", &rep("[ (](", 50000));
    check(
        "nested brackets",
        &format!("{}a{}", rep("[", 50000), rep("]", 50000)),
    );
    check(
        "nested images",
        &format!("{}a{}", rep("![", 20000), rep("](u)", 20000)),
    );
    check("unclosed links A", &rep("[a](<b", 30000));
    check("unclosed links B", &rep("[a](b", 30000));
    check("unclosed titles", &rep("[a](b \"", 30000));
    check(
        "many references",
        &format!("{}\n{}", rep("[a]: /b\n", 20000), rep("[a] ", 20000)),
    );
    check("long label", &format!("[{}]", rep("a", 100000)));
    let options = oxmark::Options {
        footnotes: true,
        ..oxmark::Options::default()
    };
    let input = format!("{}\n\n{}", rep("x[^a] [^b", 20000), rep("[^a]: n\n", 20000));
    let start = Instant::now();
    oxmark::to_html_with(&input, &options, &oxmark::HtmlOptions::default());
    assert!(start.elapsed() < Duration::from_secs(10), "footnotes");
    check("many headings", &rep("# Title\n", 20000));
}

#[test]
fn inline_misc() {
    check(
        "backticks",
        &(1..3000)
            .map(|i| format!("e{}", "`".repeat(i)))
            .collect::<String>(),
    );
    check("unclosed comments", &format!("</{}", rep("<!--", 30000)));
    check("unclosed processing instructions", &rep("<?", 30000));
    check("unclosed CDATA", &rep("<![CDATA[", 30000));
    check("unclosed declarations", &rep("<!A", 30000));
    check("entities", &rep("&amp;&#123;&#x1F600;&bogus;", 20000));
    check("autolinks", &rep("www.a.com http://b.org c@d.ef ", 20000));
}

#[test]
fn blocks() {
    check("nested block quotes", &format!("{}a", rep("> ", 50000)));
    check(
        "nested lists on one line",
        &format!("{}a", rep("- ", 50000)),
    );
    check(
        "deeply nested lists",
        &(0..1000)
            .map(|i| format!("{}* a\n", "  ".repeat(i)))
            .collect::<String>(),
    );
    check("many lines", &rep("a\n", 100000));
    check("many paragraphs", &rep("a\n\n", 100000));
    check("many fences", &rep("```\n", 50000));
    check("NUL bytes", &rep("a\0", 50000));
    check(
        "wide table",
        &format!(
            "{}|\n{}|\n{}",
            rep("| a ", 1000),
            rep("| - ", 1000),
            rep("x\n", 5000)
        ),
    );
}

#[test]
fn comark() {
    check(
        "deep block components",
        &format!("{}x\n{}", rep("::a\n", 5000), rep("::\n", 5000)),
    );
    check(
        "deep counted components",
        &(3..3000)
            .map(|i| format!("{}a\n", ":".repeat(i)))
            .collect::<String>(),
    );
    check(
        "unclosed block components",
        &rep("::a{b=\"c\"}\nx\n", 20000),
    );
    check("unclosed inline components", &rep(":a[", 50000));
    check(
        "nested inline components",
        &format!("{}x{}", rep(":a[", 20000), rep("]", 20000)),
    );
    check("unclosed spans", &rep("[a", 50000));
    check("unclosed attributes", &rep("a{.b ", 50000));
    check("unclosed attributes after elements", &rep("*a*{.b ", 30000));
    check("many attributes", &rep("[a]{.b #c d=e} ", 20000));
    check("unclosed attribute brackets", &rep("[a]{.x-[", 30000));
    check("unclosed attribute quotes", &rep("[a]{k=\"", 30000));
    check(
        "unclosed props",
        &format!("::a\n{}", rep("```yaml [props]\nk: v\n", 20000)),
    );
    check("unclosed dash props", &rep("::a\n---\nk: v\n", 20000));
    check("many slots", &format!("::a\n{}::", rep("#s\nx\n", 30000)));
    check(
        "deep yaml",
        &format!("::a\n---\nk: {}{}\n---\n::", rep("[", 5000), rep("]", 5000)),
    );
    check(
        "deep yaml blocks",
        &format!(
            "::a\n---\n{}\n---\n::",
            (0..2000)
                .map(|i| format!("{}k:", " ".repeat(i)))
                .collect::<Vec<_>>()
                .join("\n")
        ),
    );
    check(
        "frontmatter",
        &format!("---\n{}---\nx", rep("k: v\n", 50000)),
    );
    let many = |p: &str| (0..30000).map(|i| format!("{p}{i}=b ")).collect::<String>();
    check("many distinct props", &format!(":a{{{}}}", many("a")));
    check(
        "props merged on unwrap",
        &format!("::a{{{}}}\nx {{{}}}\n::", many("a"), many("b")),
    );
}

#[test]
fn html() {
    check("nested open tags", &rep("<div>", 50000));
    check(
        "nested inline tags",
        &format!("{}x{}", rep("<b>", 50000), rep("</b>", 50000)),
    );
    check("stray close tags", &rep("x</div>", 50000));
    check("crossed tags", &rep("<a><b></a></b>", 20000));
    check("open tags in paragraphs", &rep("<div>\n\n", 50000));
    check("close then open", &rep("</div><div>\n\n", 30000));
    check(
        "tags in quotes",
        &format!("{}x", rep("> <div>", 100).replace("> <div>", "> <div>\n>")),
    );
    check("tags in list items", &rep("- <div>\n  ", 5000));
    check(
        "unclosed comments in paragraphs",
        &rep("a <!-- b\n\n", 30000),
    );
    check("split comments", &rep("<!--\n\n-->\n\n", 30000));
    check("unclosed raw tags", &rep("<pre>\n<script>", 30000));
    check(
        "many attributes",
        &format!("<div {}>", rep("a=\"b\" ", 50000)),
    );
    check(
        "many distinct attributes",
        &format!(
            "<div {}>",
            (0..50000).map(|i| format!("a{i}=b ")).collect::<String>()
        ),
    );
    check("comment frames", &rep("x <!--\n\n", 20000));
}

/// A value written once and read many times must not multiply the size of the
/// document without bound, on either rendering path.
#[test]
fn copies_are_bounded() {
    let value = rep("x", 200_000);
    for (name, input) in [
        (
            "frontmatter bindings",
            format!(
                "---\na: {value}\n---\n{}",
                rep(":b{:x=\"frontmatter.a\"} ", 10_000)
            ),
        ),
        (
            "escaped frontmatter bindings",
            format!(
                "---\na: {}\n---\n{}",
                rep("<", 200_000),
                rep(":b{:x=\"frontmatter.a\"} ", 10_000)
            ),
        ),
        (
            "frontmatter in code block attributes",
            format!(
                "---\na: {value}\n---\n{}",
                rep(
                    "::pre{:class=\"frontmatter.a\"}\n```js\nx\n```\n::\n",
                    5_000
                )
            ),
        ),
        (
            "props bindings",
            format!(
                "::a{{v=\"{value}\"}}\n{}\n::\n",
                rep(":b{:x=\"props.v\"} ", 10_000)
            ),
        ),
        (
            "props bindings in many blocks",
            format!(
                "::a{{v=\"{}\"}}\n{}\n::\n",
                rep("x", 5_000),
                rep(":b{:x=\"props.v\"} ", 200)
            )
            .repeat(40),
        ),
        (
            "link references",
            format!("[a]: {value}\n\n{}", rep("[a][] ", 30_000)),
        ),
    ] {
        let direct = oxmark::to_html(&input);
        let limit = (1 << 20) + 10 * input.len();
        assert!(direct.len() <= limit, "{name}: {} bytes", direct.len());
        let tree = oxmark::render_html(&oxmark::parse(&input), &Default::default());
        assert!(direct == tree, "{name}: the two paths differ");
        let mut stream = oxmark::StreamParser::default();
        for chunk in input.as_bytes().chunks(input.len() / 10 + 1) {
            stream.push(std::str::from_utf8(chunk).unwrap());
            let preview = oxmark::render_html(&stream.preview(), &Default::default());
            assert!(preview.len() <= limit, "{name}: {} bytes", preview.len());
        }
        let streamed = oxmark::render_html(&stream.finish(), &Default::default());
        assert!(streamed == tree, "{name}: the stream differs");
    }
}

#[test]
fn ordinary_copies_are_kept() {
    let input = format!(
        "---\ntitle: {}\n---\n{}\n\n{}\n\n[r]: https://example.com/a/long/address/in/the/documentation \"t\"",
        rep("x", 100),
        rep(":b{:x=\"frontmatter.title\"} ", 2_000),
        rep("[r][] ", 5_000),
    );
    let html = oxmark::to_html(&input);
    assert_eq!(html.matches("<b x=\"xxx").count(), 2_000);
    assert_eq!(html.matches("<a href=").count(), 5_000);
}

/// Long lists of keys and anchors, searched many times.
#[test]
fn lookups() {
    let keys = |n: usize| (0..n).map(|i| format!("k{i}: 1\n")).collect::<String>();
    check(
        "bindings to many keys",
        &format!(
            "---\n{}---\n{}",
            keys(40_000),
            rep(
                ":b{:x=\"frontmatter.k39999\"} :b{:x=\"frontmatter.none\"} ",
                20_000
            )
        ),
    );
    let anchors: String = (0..40_000).map(|i| format!("k{i}: &a{i} 1\n")).collect();
    let aliases = rep("- *a0\n", 40_000);
    let input = format!("---\n{anchors}l:\n{aliases}---\n:b{{:x=\"frontmatter.l.39999\"}}");
    check("aliases to many anchors", &input);
    assert_eq!(oxmark::to_html(&input), "<b x=\"1\"></b>\n");
}
