//! XSS protections of the default HTML options.

use oxmark::{render_html, to_html, to_html_with, HtmlOptions, Options, RawHtml, StreamParser};

fn html(md: &str) -> String {
    to_html(md)
}

/// Raw HTML kept as written, rendered by `HtmlOptions::raw_html`.
fn raw(md: &str, opts: &HtmlOptions) -> String {
    let options = Options {
        html: false,
        ..Options::default()
    };
    to_html_with(md, &options, opts)
}

#[test]
fn raw_html_is_escaped_without_html_elements() {
    let opts = HtmlOptions::default();
    assert_eq!(
        raw("<script>alert(1)</script>", &opts),
        "&lt;script&gt;alert(1)&lt;/script&gt;\n"
    );
    assert_eq!(
        raw("a <img src=x onerror=alert(1)> b", &opts),
        "<p>a &lt;img src=x onerror=alert(1)&gt; b</p>\n"
    );
    assert_eq!(
        raw("<div onclick=\"alert(1)\">\n\n*x*\n\n</div>", &opts),
        "&lt;div onclick=\"alert(1)\"&gt;\n<p><em>x</em></p>\n&lt;/div&gt;\n"
    );
    assert_eq!(
        raw("<!-- <script> -->", &opts),
        "&lt;!-- &lt;script&gt; --&gt;\n"
    );
}

#[test]
fn raw_html_can_be_omitted() {
    let opts = HtmlOptions {
        raw_html: RawHtml::Omit,
        ..HtmlOptions::default()
    };
    assert_eq!(
        raw("a <b>c</b>\n\n<div>x</div>", &opts),
        "<p>a <!-- raw HTML omitted -->c<!-- raw HTML omitted --></p>\n<!-- raw HTML omitted -->\n"
    );
}

#[test]
fn allowed_raw_html_keeps_the_tag_filter() {
    let opts = HtmlOptions {
        raw_html: RawHtml::Allow,
        ..HtmlOptions::default()
    };
    assert_eq!(
        raw("<b>ok</b> <script>x</script> <IFRAME src=y>", &opts),
        "<p><b>ok</b> &lt;script>x&lt;/script> &lt;IFRAME src=y></p>\n"
    );
}

#[test]
fn html_elements_are_parsed_like_comark() {
    assert_eq!(
        html("<div>\nHello **World**\n</div>"),
        "<div>Hello <strong>World</strong></div>\n"
    );
    assert_eq!(html("a <b>x</b> c"), "<p>a <b>x</b> c</p>\n");
    assert_eq!(html("<!-- c --> x"), "<p><!-- c --> x</p>\n");
    assert_eq!(
        html("<details>\n<summary>S</summary>\n\n- a\n\n</details>"),
        "<details><summary>S</summary>\n<ul>\n<li>a</li>\n</ul>\n</details>\n"
    );
}

#[test]
fn html_attributes_are_sanitized() {
    for (md, expected) in [
        ("<a href=\"javascript:alert(1)\">x</a>", "<a>x</a>\n"),
        ("<A HREF=\"JAVASCRIPT:alert(1)\">x</A>", "<a>x</a>\n"),
        ("<a href=\" javascript:alert(1)\">x</a>", "<a>x</a>\n"),
        ("<a href=\"&#106;avascript:alert(1)\">x</a>", "<a>x</a>\n"),
        ("<a href=\"jav&#x09;ascript:alert(1)\">x</a>", "<a>x</a>\n"),
        ("<a href=\"javascript&colon;alert(1)\">x</a>", "<a>x</a>\n"),
        (
            "<a href=\"data:text/html,<script>alert(1)</script>\">x</a>",
            "<a>x</a>\n",
        ),
        ("<img src=x onerror=alert(1)>", "<img src=\"x\">\n"),
        (
            "<img srcset=\"javascript:alert(1) 1x\" src=ok.png>",
            "<img src=\"ok.png\">\n",
        ),
        ("<input autofocus onfocus=alert(1)>", "<input autofocus>\n"),
        (
            "<details open ontoggle=alert(1)>x</details>",
            "<details open>x</details>\n",
        ),
        (
            "<svg onload=alert(1)><circle r=1></circle></svg>",
            "<svg><circle r=\"1\"></circle></svg>\n",
        ),
        (
            "<svg><a xlink:href=\"javascript:alert(1)\"><text>x</text></a></svg>",
            "<svg><a><text>x</text></a></svg>\n",
        ),
        (
            "<form action=\"javascript:x\"><button formaction=\"javascript:y\">b</button></form>",
            "<form><button>b</button></form>\n",
        ),
        (
            "<div style=\"background:url(javascript:alert(1))\">x</div>",
            "<div>x</div>\n",
        ),
        (
            "<x-foo onclick=alert(1) v-html=x :innerHTML=y>z</x-foo>",
            "<x-foo>z</x-foo>\n",
        ),
        (
            "<a href=\"https://ok.com\" target=_blank>ok</a>",
            "<a href=\"https://ok.com\" target=\"_blank\">ok</a>\n",
        ),
    ] {
        assert_eq!(html(md), expected, "{md}");
    }
}

#[test]
fn dangerous_html_elements_are_dropped() {
    for md in [
        "<script>alert(1)</script>",
        "<SCRIPT>alert(1)</SCRIPT>",
        "<svg><script>alert(1)</script></svg>",
        "<style>body{display:none}</style>",
        "<iframe src=\"https://evil.example\"></iframe>",
        "<object data=x></object><embed src=x>",
        "<meta http-equiv=\"refresh\" content=\"0;url=javascript:x\">",
        "<base href=\"https://evil.example/\">",
        "<link rel=stylesheet href=x>",
        "<textarea><script>x</script></textarea>",
        "<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\">",
        "<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>",
        "<div is=\"script\">x</div>",
        "<span as=\"iframe\">x</span>",
    ] {
        let out = html(md);
        for bad in [
            "script", "style", "iframe", "object", "embed", "meta", "base", "link", "onerror",
            "noscript",
        ] {
            assert!(!out.to_ascii_lowercase().contains(bad), "{md} gave {out}");
        }
    }
}

#[test]
fn html_comments_cannot_end_early() {
    // Browsers also end a comment at `--!>`.
    assert_eq!(
        html("<!-- a --!> <img src=x onerror=alert(1)> -->"),
        "<!-- a --!&gt; <img src=x onerror=alert(1)&gt; -->\n"
    );
}

#[test]
fn data_images_only_load_where_an_image_is_expected() {
    for (md, expected) in [
        (
            "<video src=\"data:image/png;base64,AA\" poster=\"data:image/png;base64,AA\"></video>",
            "<video poster=\"data:image/png;base64,AA\"></video>\n",
        ),
        (
            "::video{src=\"data:image/png;base64,AA\"}\n::",
            "<video></video>\n",
        ),
        ("<a href=\"data:image/png;base64,AA\">x</a>", "<a>x</a>\n"),
        ("<img src=\"data:image/svg+xml;base64,AA\">", "<img>\n"),
        (
            "<img src=\"data:image/avif;base64,AA\">",
            "<img src=\"data:image/avif;base64,AA\">\n",
        ),
    ] {
        assert_eq!(html(md), expected, "{md}");
    }
}

#[test]
fn processing_instructions_and_declarations_are_text() {
    assert_eq!(
        html("<![CDATA[ x ]]> <?php x ?>"),
        "<p>&lt;![CDATA[ x ]]&gt; &lt;?php x ?&gt;</p>\n"
    );
    assert_eq!(
        html("a <?x --><script>alert(1)</script> ?> b"),
        "<p>a &lt;?x --&gt;&lt;script&gt;alert(1)&lt;/script&gt; ?&gt; b</p>\n"
    );
    assert_eq!(html("<!DOCTYPE html>"), "<p>&lt;!DOCTYPE html&gt;</p>\n");
}

#[test]
fn trusted_mode_keeps_html_elements() {
    assert_eq!(
        to_html_with(
            "<a href=\"javascript:b\" onclick=\"c\">x</a> <script>d</script>",
            &Options::default(),
            &HtmlOptions::trusted()
        ),
        "<p><a href=\"javascript:b\" onclick=\"c\">x</a> <script>d</script></p>\n"
    );
}

#[test]
fn dangerous_schemes_are_dropped() {
    for url in [
        "javascript:alert(1)",
        "JaVaScRiPt:alert(1)",
        "vbscript:msgbox(1)",
        "file:///etc/passwd",
        "data:text/html;base64,PHNjcmlwdD4=",
        "&#106;avascript:alert(1)",
        "&#x6A;avascript&colon;alert(1)",
        "java&#x09;script:alert(1)",
        "<java\tscript:alert(1)>",
        "<\u{1}javascript:alert(1)>",
    ] {
        let out = html(&format!("[x]({url})"));
        assert!(
            out.contains("href=\"\"") || !out.contains("href"),
            "{url} gave {out}"
        );
        assert!(
            !out.to_ascii_lowercase().contains("script:"),
            "{url} gave {out}"
        );
    }
    assert_eq!(
        html("<javascript:alert(1)>"),
        "<p><a href=\"\">javascript:alert(1)</a></p>\n"
    );
    assert_eq!(
        html("[x]: javascript:alert(1)\n\n[x][]"),
        "<p><a href=\"\">x</a></p>\n"
    );
    assert_eq!(
        html("![x](javascript:alert(1))"),
        "<p><img src=\"\" alt=\"x\"></p>\n"
    );
}

#[test]
fn safe_urls_are_kept() {
    assert_eq!(
        html("[a](https://example.com/?q=1&r=2) [b](/relative) [c](#frag) [d](mailto:a@b.c)"),
        "<p><a href=\"https://example.com/?q=1&amp;r=2\">a</a> <a href=\"/relative\">b</a> \
         <a href=\"#frag\">c</a> <a href=\"mailto:a@b.c\">d</a></p>\n"
    );
    assert_eq!(
        html("![p](data:image/png;base64,iVBORw0KGgo=)"),
        "<p><img src=\"data:image/png;base64,iVBORw0KGgo=\" alt=\"p\"></p>\n"
    );
    // A data URL is only allowed for images.
    assert_eq!(
        html("[p](data:image/png;base64,iVBORw0KGgo=)"),
        "<p><a href=\"\">p</a></p>\n"
    );
    // A colon after a slash is not a scheme.
    assert_eq!(
        html("[a](./javascript:x)"),
        "<p><a href=\"./javascript:x\">a</a></p>\n"
    );
}

#[test]
fn attributes_cannot_be_broken_out_of() {
    assert_eq!(
        html("[x](<a\" onmouseover=\"alert(1)> \"t\\\" onclick=\\\"y\")"),
        "<p><a href=\"a%22%20onmouseover=%22alert(1)\" title=\"t&quot; onclick=&quot;y\">x</a></p>\n"
    );
    assert_eq!(
        html("![a\" onerror=\"alert(1)](i.png)"),
        "<p><img src=\"i.png\" alt=\"a&quot; onerror=&quot;alert(1)\"></p>\n"
    );
    assert_eq!(
        html("```x\"onclick=\"alert(1)\ncode\n```"),
        "<pre data-language=\"x\" data-meta=\"&quot;onclick=&quot;alert(1)\">\
         <code class=\"language-x\">code</code></pre>\n"
    );
    assert_eq!(html("`<script>`"), "<p><code>&lt;script&gt;</code></p>\n");
}

#[test]
fn nul_is_replaced() {
    assert_eq!(html("a\0b"), "<p>a\u{FFFD}b</p>\n");
    assert_eq!(html("&#0;"), "<p>\u{FFFD}</p>\n");
}

#[test]
fn trusted_mode_renders_everything() {
    assert_eq!(
        to_html_with(
            "<script>x</script>\n\n[a](javascript:b)",
            &Options::default(),
            &HtmlOptions::trusted()
        ),
        "<script>x</script>\n<p><a href=\"javascript:b\">a</a></p>\n"
    );
}

#[test]
fn character_references_cannot_hide_a_scheme() {
    // Browsers decode references in attributes: the sanitizer does too.
    for href in [
        "&#106;avascript:alert(1)",
        "&#x6A;avascript&colon;alert(1)",
        "&#0000106;avascript:alert(1)",
    ] {
        let out = html(&format!(":a[x]{{href=\"{href}\"}}"));
        assert_eq!(out, "<a>x</a>\n", "{href}");
    }
    // A reference in a link destination is escaped, not decoded twice.
    assert_eq!(
        html("[x](&amp;#106;avascript:alert(1))"),
        "<p><a href=\"&amp;#106;avascript:alert(1)\">x</a></p>\n"
    );
    assert_eq!(html("AT&T &copy &amp;"), "<p>AT&amp;T &amp;copy &</p>\n");
}

#[test]
fn component_attributes_are_sanitized() {
    assert_eq!(
        html(":a[x]{href=\"javascript:alert(1)\" onclick=\"alert(1)\"}"),
        "<a>x</a>\n"
    );
    assert_eq!(
        html("::div{srcdoc=\"<script>\" formaction=\"j\" v-html=\"x\" :innerHTML=\"y\" @click=\"z\" data-ok=\"1\"}\nx\n::"),
        "<div data-ok=\"1\">x</div>\n"
    );
    assert_eq!(
        html("::div{style=\"background:url(javascript:alert(1))\"}\nx\n::"),
        "<div>x</div>\n"
    );
    assert_eq!(
        html(":img{srcset=\"javascript:alert(1) 1x\"} :a[s]{attributeName=\"href\"}"),
        "<p><img> <a>s</a></p>\n"
    );
    assert_eq!(html(":img{src=\"data:text/html,<script>\"}"), "<img>\n");
    assert_eq!(
        html(":img{src=\"data:image/png;base64,iVBORw0KGgo=\"}"),
        "<img src=\"data:image/png;base64,iVBORw0KGgo=\">\n"
    );
}

#[test]
fn bindings_are_checked_after_decoding() {
    assert_eq!(html(":a[x]{:href='\"javascript:alert(1)\"'}"), "<a>x</a>\n");
    assert_eq!(
        html(":a[x]{:href='\"\\u006aavascript:alert(1)\"'}"),
        "<a>x</a>\n"
    );
    assert_eq!(
        html("---\nu: \"javascript:alert(1)\"\n---\n:a[x]{:href=\"frontmatter.u\"}"),
        "<a>x</a>\n"
    );
}

#[test]
fn attributes_on_markdown_are_sanitized() {
    assert_eq!(
        html("[x](https://a.b){onclick=\"alert(1)\" .c}"),
        "<p><a href=\"https://a.b\" class=\"c\">x</a></p>\n"
    );
    assert_eq!(
        html("[x]{onmouseover=\"alert(1)\" title=\"t\"}"),
        "<p><span title=\"t\">x</span></p>\n"
    );
    assert_eq!(
        html("# Title {onclick=\"alert(1)\" .c}"),
        "<h1 id=\"title\" class=\"c\">Title</h1>\n"
    );
    // A key that could break out of the attribute list is dropped.
    assert_eq!(html("[x]{a\"b=1 c=2}"), "<p><span c=\"2\">x</span></p>\n");
}

#[test]
fn dangerous_components_are_dropped() {
    for md in [
        "::script\nalert(1)\n::",
        ":script[alert(1)]",
        "::iframe{src=\"https://evil.example\"}\nx\n::",
        "::style\nbody{display:none}\n::",
        "::div{is=\"script\"}\nx\n::",
        ":span[x]{as=\"iframe\"}",
        "::object{data=\"x.swf\"}\n::",
    ] {
        let out = html(md);
        assert!(
            !out.contains("script")
                && !out.contains("iframe")
                && !out.contains("style")
                && !out.contains("object")
                && !out.contains("swf"),
            "{md} gave {out}"
        );
    }
    assert_eq!(html(":span[x]{as=\"b\"}"), "<span as=\"b\">x</span>\n");
}

#[test]
fn trusted_mode_keeps_components() {
    assert_eq!(
        to_html_with(
            ":a[x]{href=\"javascript:b\" onclick=\"c\"}",
            &Options::default(),
            &HtmlOptions::trusted()
        ),
        "<a href=\"javascript:b\" onclick=\"c\">x</a>\n"
    );
}

#[test]
fn edited_trees_require_valid_dynamic_tag_names() {
    use oxmark::ast::{Block, Inline};
    use oxmark::{parse, render_html};

    let options = HtmlOptions::default();
    for input in [
        "<div>block</div>",
        "before <small>inline</small> after",
        "::notice-box\nblock\n::",
        "before :notice[inline] after",
    ] {
        let mut doc = parse(input);
        let expected = render_html(&doc, &options);
        let name = match &mut doc.children[0] {
            Block::HtmlElement(element) => &mut element.tag,
            Block::Component(component) => &mut component.name,
            Block::Paragraph(paragraph) => paragraph
                .children
                .iter_mut()
                .find_map(|child| match child {
                    Inline::HtmlElement(element) => Some(&mut element.tag),
                    Inline::Component(component) => Some(&mut component.name),
                    _ => None,
                })
                .expect("expected an inline element or component"),
            other => panic!("expected a dynamic tag, got {other:?}"),
        };
        assert!(expected.contains(&format!("<{name}>")), "{expected:?}");
        *name = "invalid name".into();
        let rendered = render_html(&doc, &options);
        assert!(
            !rendered.contains("invalid")
                && !rendered.contains("inline")
                && !rendered.contains("block"),
            "{rendered:?}"
        );
    }
}

#[test]
fn preview_html_keeps_safe_rendering_defaults() {
    let mut parser = StreamParser::default();
    parser.push(concat!(
        "<img src=safe.png onerror=alert(1)>\n\n",
        "[safe](/docs) [unsafe](javascript:alert(1))\n\n",
        "::script\npreviewScript\n",
    ));
    let html = render_html(&parser.preview(), &HtmlOptions::default());
    assert!(html.contains("<img src=\"safe.png\">"), "{html}");
    assert!(html.contains("href=\"/docs\""), "{html}");
    for forbidden in ["onerror", "javascript:", "<script", "previewScript"] {
        assert!(!html.contains(forbidden), "{html}");
    }
}
