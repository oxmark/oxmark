//! Streaming: whatever the chunk boundaries, `finish` gives the same document
//! as parsing the whole text, and `preview` never panics.
#![no_main]

use libfuzzer_sys::fuzz_target;
use oxmark::{HtmlOptions, Options, StreamParser};

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    let options = Options {
        footnotes: true,
        ..Options::default()
    };
    let html = HtmlOptions::default();
    let mut stream = StreamParser::new(options);
    // Chunk lengths come from the bytes themselves, cut on char boundaries.
    let mut rest = src;
    let mut i = 0;
    while !rest.is_empty() {
        let mut cut = (data[i % data.len()] as usize % 7 + 1).min(rest.len());
        while !rest.is_char_boundary(cut) {
            cut += 1;
        }
        stream.push(&rest[..cut]);
        let _ = oxmark::render_html(&stream.preview(), &html);
        rest = &rest[cut..];
        i += 1;
    }
    let streamed = oxmark::render_html(&stream.finish(), &html);
    let whole = oxmark::render_html(&oxmark::parse_with(src, &options), &html);
    assert_eq!(streamed, whole);
});
