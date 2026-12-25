//! `to_html_with` writes most blocks without building the syntax tree. It
//! must give the HTML of `render_html` on that tree, which the PHP and
//! JavaScript bindings use.

use oxmark::{parse_with, render_html, to_html_with, HtmlOptions, HtmlStyle, Options};

const FIXTURES: [&str; 6] = [
    include_str!("fixtures/commonmark-0.31.2.json"),
    include_str!("fixtures/gfm-0.29-extensions.json"),
    include_str!("fixtures/comark-spec.json"),
    include_str!("fixtures/comark.json"),
    include_str!("fixtures/comark-highlight.json"),
    include_str!("fixtures/comark-mermaid.json"),
];

fn check(markdown: &str) {
    let comark = HtmlOptions::default();
    let commonmark = HtmlOptions {
        style: HtmlStyle::CommonMark,
        ..comark
    };
    for options in [
        Options::default(),
        Options {
            nested_heading_ids: true,
            footnotes: true,
            ..Options::default()
        },
        Options::gfm(),
        Options::commonmark(),
    ] {
        for html in [
            comark,
            commonmark,
            HtmlOptions {
                unwrap: false,
                ..comark
            },
            HtmlOptions::trusted(),
        ] {
            assert_eq!(
                to_html_with(markdown, &options, &html),
                render_html(&parse_with(markdown, &options), &html),
                "{markdown:?}\n{options:?}\n{html:?}"
            );
        }
    }
}

#[test]
fn both_paths_give_the_same_html() {
    let mut examples = Vec::new();
    for fixture in FIXTURES {
        let value: serde_json::Value = serde_json::from_str(fixture).unwrap();
        for case in value.as_array().unwrap() {
            examples.push(case["markdown"].as_str().unwrap().to_owned());
        }
    }
    assert!(examples.len() > 900);
    for example in &examples {
        check(example);
    }
    // Found by mutating the examples.
    for example in [
        "> \\[!NOTE]\n> x",
        "> &#91;!NOTE]\n> x",
        "</b>![](u)\n\nx <b>y",
        "<div>\n\n*a</div>b*\n\nx\n</b><!-- y",
    ] {
        check(example);
    }
    // Blocks next to each other, inside containers, and after a stray tag.
    for pair in examples.windows(2) {
        let [a, b] = pair else { unreachable!() };
        check(&format!("{a}\n\n{b}"));
        check(&format!("</b>{a}\n\n{b}"));
        check(&format!(
            "> {}\n\n- {}",
            a.replace('\n', "\n> "),
            b.replace('\n', "\n  ")
        ));
    }
}
