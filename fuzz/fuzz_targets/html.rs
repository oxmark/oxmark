//! Markdown to HTML with Comark, GFM and CommonMark options: no panic, no
//! input slower than libFuzzer's `-timeout`, and `to_html_with`, which
//! renders most blocks without building the syntax tree, gives the HTML of
//! the syntax tree.
#![no_main]

use libfuzzer_sys::fuzz_target;
use oxmark::{HtmlOptions, HtmlStyle, Options};

fn check(src: &str, options: &Options, html: &HtmlOptions<'_>) {
    let direct = oxmark::to_html_with(src, options, html);
    let tree = oxmark::render_html(&oxmark::parse_with(src, options), html);
    assert_eq!(direct, tree, "to_html_with differs from render_html");
}

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    let comark = Options {
        footnotes: true,
        ..Options::default()
    };
    check(src, &comark, &HtmlOptions::default());
    check(src, &Options::default(), &HtmlOptions::default());
    check(src, &Options::gfm(), &HtmlOptions::default());
    let commonmark = HtmlOptions {
        style: HtmlStyle::CommonMark,
        ..HtmlOptions::default()
    };
    check(src, &Options::commonmark(), &commonmark);
});
