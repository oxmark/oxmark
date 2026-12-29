//! Mermaid diagrams drawn to SVG with oxmaid.
#![cfg(feature = "mermaid")]

use oxmark::oxmaid::RenderOptions;
use oxmark::{to_html_with, HtmlOptions, Mermaid, Options};

fn render(md: &str) -> String {
    let svg = RenderOptions::default();
    let html = HtmlOptions {
        mermaid: Mermaid::Svg(&svg),
        ..HtmlOptions::default()
    };
    to_html_with(md, &Options::default(), &html)
}

#[test]
fn draws_svg_in_the_markup_of_comarks_component() {
    let html = render("```mermaid\nflowchart LR\n  A[Start] --> B{Ok?}\n```\n\nAfter.");
    assert!(
        html.starts_with(
            r#"<div class="mermaid" style="display: flex; justify-content: center; width: 100%; height: auto;"><svg xmlns="http://www.w3.org/2000/svg" id="oxmaid-0" class="mermaid mermaid-flowchart""#
        ),
        "{html}"
    );
    assert!(html.contains(">Start<"));
    assert!(html.ends_with("</svg></div>\n<p>After.</p>\n"), "{html}");
}

#[test]
fn gives_each_diagram_its_own_id() {
    let html =
        render("```mermaid\ngraph TD\n  A --> B\n```\n\n```mermaid\ngraph TD\n  C --> D\n```\n");
    assert!(html.contains(r#" id="oxmaid-0" class="mermaid"#));
    assert!(html.contains(r#" id="oxmaid-1" class="mermaid"#));
}

#[test]
fn uses_the_props_of_the_fence() {
    let html = render(
        "```mermaid {.wide #flow title=\"Flow\" STYLE=\"width:10px\" width=50% height=\"20rem\"}\ngraph TD\n  A --> B\n```\n",
    );
    assert!(
        html.starts_with(
            r#"<div class="mermaid wide" style="display: flex; justify-content: center; width: 50%; height: 20rem;" id="flow" title="Flow"><svg"#
        ),
        "{html}"
    );
}

#[test]
fn falls_back_to_a_code_block() {
    let html = render("```mermaid\nnotADiagram\n  A->>B: hi\n```\n");
    assert_eq!(
        html,
        "<pre data-language=\"mermaid\"><code class=\"language-mermaid\">notADiagram\n  A-&gt;&gt;B: hi</code></pre>\n"
    );
    let html = render("```mermaid\nflowchart LR\n  A --> \n```\n");
    assert!(
        html.starts_with("<pre data-language=\"mermaid\">"),
        "{html}"
    );
}

#[test]
fn keeps_other_code_blocks() {
    assert_eq!(
        render("```js\ngraph TD\n```\n\n    graph TD\n"),
        "<pre data-language=\"js\"><code class=\"language-js\">graph TD</code></pre>\n<pre><code>graph TD</code></pre>\n"
    );
}

/// Checks the tags of `html` (not its text) for what could run code or
/// load content: blocked elements, event handlers, unsafe URLs and styles.
/// Like Mermaid (DOMPurify), labels may keep an `<img>`, as Markdown images
/// can, but never with a script or `data:` source.
fn assert_safe(html: &str) {
    let lower = html.to_ascii_lowercase();
    if lower.starts_with("<pre") {
        // The source shown as a code block: only escaped text.
        let tags = lower.matches('<').count();
        assert_eq!(tags, 4, "{html}");
        return;
    }
    for needle in [
        "expression(",
        "@import",
        "<script",
        "<iframe",
        "<object",
        "<embed",
    ] {
        assert!(!lower.contains(needle), "{needle} in {html}");
    }
    // Only references to the diagram's own markers and filters.
    for (i, _) in lower.match_indices("url(") {
        assert!(lower[i + 4..].starts_with("#oxmaid"), "{}", &html[i..]);
    }
    let mut rest = lower.as_str();
    while let Some(start) = rest.find('<') {
        let tag = &rest[start + 1..];
        let end = tag.find('>').expect("unclosed tag");
        let inner = &tag[..end];
        rest = &tag[end..];
        if inner.starts_with('/') {
            continue;
        }
        // Split at the spaces outside of quotes.
        let mut quoted = false;
        let mut parts = inner
            .split(|c: char| {
                quoted ^= c == '"';
                !quoted && c.is_whitespace()
            })
            .filter(|part| !part.is_empty());
        let name = parts.next().unwrap_or("");
        assert!(
            !["image", "use", "animate", "set", "style"].contains(&name)
                || (name == "style" && inner == "style"),
            "<{inner}> in {html}"
        );
        for attr in parts {
            let attr_name = attr.split('=').next().unwrap();
            assert!(!attr_name.starts_with("on"), "{attr} in <{inner}>");
            assert!(
                !["srcdoc", "formaction", "xlink:href"].contains(&attr_name),
                "{attr}"
            );
            if ["href", "src", "srcset"].contains(&attr_name) {
                let value = attr.split_once('=').map_or("", |(_, v)| v);
                let value = value.trim_matches('"').trim();
                assert!(!value.contains("script:"), "{attr}");
                assert!(!value.starts_with("data:"), "{attr}");
            }
        }
    }
}

const PAYLOADS: &[&str] = &[
    "flowchart LR\n  A[\"<img src=x onerror=alert(1)>\"] --> B[\"<script>alert(1)</script>\"]",
    "flowchart LR\n  A[\"<b onclick=alert(1)>x</b>\"] --> B",
    "flowchart LR\n  A[\"<img src=javascript:alert(1)>\"] --> B[\"<img src='data:text/html,x'>\"]",
    "flowchart LR\n  A[\"`**<img src=x onerror=alert(1)>**`\"] --> B",
    "flowchart LR\n  A --> B\n  click A \"javascript:alert(1)\"\n  click B href \" JaVaScRiPt:alert(1)\" _blank",
    "flowchart LR\n  A --> B\n  click A callback \"tooltip\"\n  click B call alert(1)",
    "flowchart LR\n  A --> B\n  style A fill:url(javascript:alert(1)),stroke:red",
    "flowchart LR\n  A --> B\n  classDef x fill:red}</style><script>alert(1)</script>\n  class B x",
    "flowchart LR\n  A --> B\n  classDef x</style><script>alert(1)</script> fill:red\n  linkStyle 0 stroke:expression(alert(1))",
    "flowchart LR\n  A -->|\"<iframe srcdoc=x>\"| B\n  subgraph s [\"<svg onload=alert(1)>\"]\n  C\n  end",
    "%%{init: {\"themeCSS\": \"</style><script>alert(1)</script>\", \"fontFamily\": \"</style><script>\"}}%%\nflowchart LR\n  A --> B",
    "---\nconfig:\n  themeCSS: \"@import url(x)\"\n---\nflowchart LR\n  A --> B",
    "flowchart LR\n  A[\"fa:fa-car&quot; onclick=&quot;alert(1)\"] --> B",
    "flowchart LR\n  A --> B@{ shape: rect, label: \"<img src=x onerror=alert(1)>\" }",
    "flowchart LR\n  accTitle: </title><script>alert(1)</script>\n  accDescr: <img src=x onerror=alert(1)>\n  A --> B",
];

/// Diagram types that only Mermaid 13 has, or draws in its own way.
const MERMAID_13_PAYLOADS: &[&str] = &[
    "yaml\ntitle: <script>alert(1)</script>\nurl: \"javascript:alert(1)\"\nimg: \"<img src=x onerror=alert(1)>\"",
    "json\n{\"<svg onload=alert(1)>\": \"<img src=x onerror=alert(1)>\", \"a\": \"javascript:alert(1)\"}",
    "zenuml\n  title <script>alert(1)</script>\n  A->B: <img src=x onerror=alert(1)>\n  // <iframe srcdoc=x>\n  B->A: [x](javascript:alert(1))",
    "C4Context\n  title <script>alert(1)</script>\n  Person(a, \"<img src=x onerror=alert(1)>\", \"<iframe srcdoc=x>\", $link=\"javascript:alert(1)\")",
    "flowchart LR\n  mermaid one[\"<img src=x onerror=alert(1)>\"] {\n    flowchart LR\n      A[\"<script>alert(1)</script>\"] --> B\n      click A \"javascript:alert(1)\"\n  }\n  one --> C",
];

fn render_payload(payload: &str, svg: &RenderOptions) -> String {
    let md = format!("```mermaid {{onclick=\"alert(1)\" :onload=\"x\" style=\"background:url(javascript:alert(1))\"}}\n{payload}\n```\n");
    let html = HtmlOptions {
        mermaid: Mermaid::Svg(svg),
        ..HtmlOptions::default()
    };
    to_html_with(&md, &Options::default(), &html)
}

#[test]
fn diagrams_are_safe() {
    let mut drawn = 0;
    for p in PAYLOADS {
        let html = render_payload(p, &RenderOptions::default());
        drawn += usize::from(html.contains("<svg"));
        assert_safe(&html);
    }
    // Mermaid 13 rejects some of them: they stay code blocks.
    assert!(drawn > PAYLOADS.len() / 2, "{drawn} drawn");
    for p in MERMAID_13_PAYLOADS {
        let html = render_payload(p, &RenderOptions::default());
        assert!(
            html.starts_with("<div class=\"mermaid\""),
            "not drawn: {p}\n{html}"
        );
        assert_safe(&html);
    }
}

#[cfg(feature = "mermaid12")]
#[test]
fn mermaid12_diagrams_are_safe() {
    for p in PAYLOADS {
        let html = render_payload(p, &RenderOptions::mermaid12());
        assert!(
            html.starts_with("<div class=\"mermaid\""),
            "not drawn: {p}\n{html}"
        );
        assert_safe(&html);
    }
}

#[test]
fn component_props_are_sanitized() {
    let html = to_html_with(
        "```mermaid {onclick=\"alert(1)\" .a}\ngraph TD\n  A[\"</mermaid><script>x</script>\"]\n```\n",
        &Options::default(),
        &HtmlOptions {
            mermaid: Mermaid::COMPONENT,
            ..HtmlOptions::default()
        },
    );
    assert_eq!(
        html,
        "<mermaid class=\"a\" content=\"graph TD\n  A[&quot;&lt;/mermaid&gt;&lt;script&gt;x&lt;/script&gt;&quot;]\n\"></mermaid>\n"
    );
}

#[test]
fn falls_back_to_a_code_block_past_mermaids_limits() {
    let svg = RenderOptions {
        max_edges: 2,
        ..RenderOptions::default()
    };
    let html = HtmlOptions {
        mermaid: Mermaid::Svg(&svg),
        ..HtmlOptions::default()
    };
    let md = "```mermaid\ngraph TD\n  A --> B\n  B --> C\n  C --> D\n```\n";
    let out = to_html_with(md, &Options::default(), &html);
    assert!(!out.contains("<svg"), "{out}");
    assert!(out.contains("A --&gt; B"), "{out}");
}

/// oxmaid 0.3 panicked on a namespace named like its class (oxmaid#75). Any
/// panic in oxmaid must leave the rest of the document intact.
#[test]
fn survives_a_panicking_diagram() {
    let html = render(
        "# Title\n\n```mermaid\nclassDiagram\n  namespace Foo {\n    class Foo\n  }\n```\n\nAfter\n",
    );
    assert!(html.contains("<h1"), "{html}");
    assert!(html.contains("<p>After</p>"), "{html}");
    assert!(
        html.contains("<svg") || html.contains("<pre data-language=\"mermaid\">"),
        "{html}"
    );
}
