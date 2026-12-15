//! Code highlighting (with Shiki transformers) compared with Comark 0.10 and
//! `@comark/plugin-shiki` (`tests/fixtures/comark-highlight.json`, built by
//! `scripts/comark_highlight_fixtures.mjs`), and Mermaid fences compared with
//! Comark 0.9.2 and its mermaid plugin (`tests/fixtures/comark-mermaid.json`,
//! built by `scripts/comark_mermaid_fixtures.mjs`).

use oxmark::{to_html_with, HtmlOptions, Mermaid, Options};
use serde_json::Value;

/// Known differences:
/// - Comark drops a Mermaid fence nested in a component (a Comark bug);
/// - Comark does not pass `includeExplanation` to Shiki, so
///   `transformerRemoveComments` throws and the block is left unhighlighted;
///   oxmark removes the comments;
/// - in `<style>a {`, oxlight gives the `a` selector its own token, Shiki
///   does not, and oxmark escapes the `&` of `&amp;` in code (see the README).
const SKIPPED: &[&str] = &[
    "mermaid in component",
    "html with embedded css and js",
    "transformers remove comments",
];

/// Comark indents nested blocks; line indents are ignored.
fn normalize(html: &str) -> String {
    html.trim_end()
        .lines()
        .map(|l| {
            if l.starts_with("<span") {
                l
            } else {
                l.trim_start()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn cases() -> Vec<Value> {
    let mut cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/comark-highlight.json")).unwrap();
    let mermaid: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/comark-mermaid.json")).unwrap();
    cases.extend(mermaid);
    cases
}

fn mermaid_option(case: &Value) -> Mermaid<'_> {
    match &case["mermaid"] {
        Value::Null => Mermaid::Off,
        m => Mermaid::Component {
            theme: m["theme"].as_str(),
            theme_dark: m["themeDark"].as_str(),
        },
    }
}

#[cfg(feature = "highlight")]
fn highlighter() -> oxlight::Highlighter {
    let mut h = oxlight::Highlighter::new();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/shiki");
    for lang in ["css", "javascript", "html", "json", "rust", "typescript"] {
        let json = std::fs::read_to_string(format!("{dir}/langs/{lang}.json")).unwrap();
        h.load_language_json(&json).unwrap();
    }
    for theme in ["github-light", "github-dark", "one-dark-pro"] {
        let json = std::fs::read_to_string(format!("{dir}/themes/{theme}.json")).unwrap();
        h.load_theme_json(&json).unwrap();
    }
    h
}

#[test]
fn matches_comark() {
    #[cfg(feature = "highlight")]
    let hl = highlighter();
    let mut failures = Vec::new();
    let mut ran = 0;
    for case in cases() {
        let name = case["name"].as_str().unwrap();
        if SKIPPED.contains(&name) {
            continue;
        }
        #[cfg_attr(not(feature = "highlight"), allow(unused_mut))]
        let mut html = HtmlOptions {
            mermaid: mermaid_option(&case),
            ..HtmlOptions::default()
        };
        if let Some(h) = case["highlight"].as_object() {
            #[cfg(not(feature = "highlight"))]
            {
                let _ = h;
                continue;
            }
            #[cfg(feature = "highlight")]
            {
                let mut config = oxmark::Highlight::new(&hl);
                config.light = h["themes"]["light"].as_str();
                config.dark = h["themes"]["dark"].as_str();
                config.pre_styles = h["preStyles"].as_bool().unwrap();
                config.inline_code = h["inlineCode"].as_bool().unwrap();
                let transformers: Vec<oxlight::Transformer> = h["transformers"]
                    .as_array()
                    .map(|names| {
                        names
                            .iter()
                            .map(|name| name.as_str().unwrap().parse().unwrap())
                            .collect()
                    })
                    .unwrap_or_default();
                config.transformers = transformers.leak();
                html.highlight = Some(config);
            }
        }
        ran += 1;
        let markdown = case["markdown"].as_str().unwrap();
        let expected = case["html"].as_str().unwrap();
        #[cfg(feature = "highlight")]
        hl.clear_style_to_class();
        let actual = to_html_with(markdown, &Options::default(), &html);
        if normalize(&actual) != normalize(expected) {
            failures.push(format!(
                "--- {name}\n{markdown}\nexpected:\n{expected}\nactual:\n{actual}"
            ));
        }
        #[cfg(feature = "highlight")]
        if let Some(css) = case["css"].as_str() {
            let actual = hl.style_to_class_css();
            if actual != css {
                failures.push(format!(
                    "--- {name} (css)\nexpected: {css}\nactual:   {actual}"
                ));
            }
        }
    }
    assert!(ran > 0);
    assert!(
        failures.is_empty(),
        "{} of {ran} cases differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Comark 0.10 has no mermaid plugin: a Mermaid fence next to highlighted
/// code renders as each does alone.
#[cfg(feature = "highlight")]
#[test]
fn mermaid_fence_is_not_highlighted() {
    let hl = highlighter();
    let highlight = Some(oxmark::Highlight::new(&hl).themes("github-light", "github-dark"));
    let both = HtmlOptions {
        mermaid: Mermaid::COMPONENT,
        highlight,
        ..HtmlOptions::default()
    };
    let only_mermaid = HtmlOptions {
        mermaid: Mermaid::COMPONENT,
        ..HtmlOptions::default()
    };
    let only_highlight = HtmlOptions {
        highlight,
        ..HtmlOptions::default()
    };
    let (diagram, code) = (
        "```mermaid\ngraph TD\n  A --> B\n```\n",
        "```ts\nlet a\n```\n",
    );
    let o = Options::default();
    assert_eq!(
        to_html_with(&format!("{diagram}\n{code}"), &o, &both),
        to_html_with(diagram, &o, &only_mermaid) + &to_html_with(code, &o, &only_highlight),
    );
}

#[cfg(feature = "highlight")]
#[test]
fn highlighted_code_is_safe() {
    let hl = highlighter();
    let html = HtmlOptions {
        highlight: Some(oxmark::Highlight::new(&hl).themes("github-light", "github-dark")),
        ..HtmlOptions::default()
    };
    let md = concat!(
        "```ts\nlet a = \"</code></pre><script>alert(1)</script>\" // <img src=x onerror=alert(1)>\n```\n\n",
        "```html\n<iframe srcdoc=\"<script>x</script>\"></iframe>\n```\n\n",
        "```nope\"><script>alert(1)</script>\nx\n```\n\n",
        "::pre{onclick=\"alert(1)\" .a style=\"background:url(javascript:alert(1))\"}\n```ts\nlet a\n```\n::\n\n",
        "Inline `</code><script>x</script>`{lang=ts onclick=\"alert(1)\"}.\n",
    );
    let out = to_html_with(md, &Options::default(), &html);
    let lower = out.to_ascii_lowercase();
    for needle in ["<script", "<iframe", "<img", "onclick", "javascript:"] {
        assert!(!lower.contains(needle), "{needle} in {out}");
    }
}

#[cfg(feature = "highlight")]
#[test]
fn highlighted_pre_combines_author_and_theme_styles() {
    let hl = highlighter();
    let mut highlight = oxmark::Highlight::new(&hl).themes("github-light", "github-dark");
    highlight.pre_styles = true;
    let html = HtmlOptions {
        highlight: Some(highlight),
        ..HtmlOptions::default()
    };
    let out = to_html_with(
        "::pre{.wide STYLE=\"color:red\"}\n```ts\nlet a\n```\n::\n",
        &Options::default(),
        &html,
    );
    let (pre, _) = out.split_once('>').unwrap();
    assert_eq!(
        pre,
        r#"<pre data-language="ts" class="shiki shiki-themes github-light github-dark dark:github-dark . wide" style="background-color:#fff;color:#24292e;--shiki-dark-bg:#24292e;--shiki-dark:#e1e4e8;color:red""#,
    );

    let out = to_html_with(
        "::pre{style=\"background:url(javascript:alert(1))\"}\n```ts\nlet a\n```\n::\n",
        &Options::default(),
        &html,
    );
    assert!(out.contains(r#" style="background-color:#fff;color:#24292e;--shiki-dark-bg:#24292e;--shiki-dark:#e1e4e8""#));
    assert!(!out.contains("javascript:"));
}

#[test]
fn mermaid_component_preserves_template_attribute_precedence() {
    let html = HtmlOptions {
        mermaid: Mermaid::Component {
            theme: Some("forest"),
            theme_dark: None,
        },
        ..HtmlOptions::default()
    };
    let out = to_html_with(
        "```mermaid {.wide THEME=author theme-dark=dark :content=author title=Flow}\ngraph TD\n```\n",
        &Options::default(),
        &html,
    );
    assert_eq!(out, "<mermaid class=\"wide\" theme-dark=\"dark\" title=\"Flow\" theme=\"forest\" content=\"graph TD\n\"></mermaid>\n");
}

#[cfg(feature = "highlight")]
#[test]
fn pre_styles_use_the_resolved_themes() {
    let mut hl = highlighter();
    for (default, json) in [
        (
            oxmark::DEFAULT_LIGHT_THEME,
            include_str!("fixtures/shiki/themes/github-light.json"),
        ),
        (
            oxmark::DEFAULT_DARK_THEME,
            include_str!("fixtures/shiki/themes/github-dark.json"),
        ),
    ] {
        let mut theme: Value = serde_json::from_str(json).unwrap();
        theme["name"] = default.into();
        hl.load_theme_json(&theme.to_string()).unwrap();
    }

    for (light, dark, style) in [
        (
            None,
            Some("github-dark"),
            "background-color:#24292e;color:#e1e4e8",
        ),
        (
            Some("github-dark"),
            Some("github-dark"),
            "background-color:#24292e;color:#e1e4e8",
        ),
        (
            None,
            None,
            "background-color:#fff;color:#24292e;--shiki-dark-bg:#24292e;--shiki-dark:#e1e4e8",
        ),
    ] {
        let mut highlight = oxmark::Highlight::new(&hl);
        highlight.light = light;
        highlight.dark = dark;
        highlight.pre_styles = true;
        let html = HtmlOptions {
            highlight: Some(highlight),
            ..HtmlOptions::default()
        };
        let out = to_html_with("```ts\nlet a\n```\n", &Options::default(), &html);
        let (pre, _) = out.split_once('>').unwrap();
        assert!(pre.ends_with(&format!(" style=\"{style}\"")), "{pre}");
    }
}

/// Documents with enough code are tokenized on several threads: the HTML
/// must be the same as when each block is rendered on its own, below the
/// threshold, on the calling thread.
#[cfg(feature = "highlight")]
#[test]
fn parallel_highlighting_matches_serial() {
    parallel_matches_serial(&[]);
}

#[cfg(feature = "highlight")]
#[test]
fn parallel_transformed_highlighting_matches_serial() {
    parallel_matches_serial(&oxlight::Transformer::ALL);
}

#[cfg(feature = "highlight")]
fn parallel_matches_serial(transformers: &[oxlight::Transformer]) {
    let h = highlighter();
    let html = HtmlOptions {
        highlight: Some(
            oxmark::Highlight::new(&h)
                .themes("github-light", "github-dark")
                .transformers(transformers),
        ),
        ..Default::default()
    };
    let sources = [
        ("rust", include_str!("../src/slug.rs")),
        (
            "typescript",
            "const a: number = 1; // [!code ++]\n// [!code focus]\nexport function f(x: string) { return x.length + a; }\n",
        ),
        ("rust", include_str!("../src/stream.rs")),
        ("unknown-lang", "plain <text> & more\n"),
        ("", "no language\n"),
        ("json", "{\"a\": [1, 2, {\"b\": null}]}\n"),
    ];
    let blocks: Vec<String> = sources
        .iter()
        .map(|(lang, code)| format!("```{lang} {{1}}\n{code}```\n"))
        .collect();
    assert!(blocks.iter().map(String::len).sum::<usize>() > 8 * 1024);
    let whole = to_html_with(&blocks.join("\n"), &Options::default(), &html);
    let separate: String = blocks
        .iter()
        .map(|b| to_html_with(b, &Options::default(), &html))
        .collect();
    assert_eq!(whole, separate);
    let serial = HtmlOptions {
        highlight: html.highlight.map(|h| h.parallel(false)),
        ..html
    };
    assert_eq!(
        to_html_with(&blocks.join("\n"), &Options::default(), &serial),
        whole
    );
}
