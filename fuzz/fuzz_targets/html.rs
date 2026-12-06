//! Markdown to HTML with Comark, GFM and CommonMark options: no panic, and no
//! input slower than libFuzzer's `-timeout`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use oxmark::{HtmlOptions, HtmlStyle, Options};

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    let comark = Options {
        footnotes: true,
        ..Options::default()
    };
    let _ = oxmark::to_html_with(src, &comark, &HtmlOptions::default());
    let _ = oxmark::to_html_with(src, &Options::gfm(), &HtmlOptions::default());
    let commonmark = HtmlOptions {
        style: HtmlStyle::CommonMark,
        ..HtmlOptions::default()
    };
    let _ = oxmark::to_html_with(src, &Options::commonmark(), &commonmark);
});
