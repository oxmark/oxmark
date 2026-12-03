//! Times Markdown to HTML for oxmark, pulldown-cmark and comrak on one file.
//!
//! ```sh
//! cargo run --release -- corpus.md
//! ```
//!
//! Each engine renders the whole file 3 times to warm up, then 15 times; the
//! best run is reported. GFM extensions (tables, strikethrough, task lists,
//! autolinks) are enabled where the engine has them.
use std::hint::black_box;
use std::time::Instant;

fn bench(name: &str, input: &str, f: &dyn Fn(&str) -> usize) {
    for _ in 0..3 {
        black_box(f(input));
    }
    let mut best = f64::MAX;
    for _ in 0..15 {
        let start = Instant::now();
        black_box(f(input));
        best = best.min(start.elapsed().as_secs_f64());
    }
    println!(
        "| {name} | {:.2} ms | {:.0} MB/s |",
        best * 1e3,
        input.len() as f64 / best / 1e6
    );
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: engine-comparison <file.md>");
    let doc = std::fs::read_to_string(path).expect("cannot read the input");
    println!("Input: {} KB\n", doc.len() / 1024);
    println!("| Engine | Time | Throughput |\n| --- | ---: | ---: |");

    bench("oxmark, default options", &doc, &|s| {
        oxmark::to_html(s).len()
    });
    let gfm = oxmark::Options::gfm();
    let html = oxmark::HtmlOptions::default();
    bench("oxmark, `Options::gfm()`", &doc, &|s| {
        oxmark::to_html_with(s, &gfm, &html).len()
    });
    bench("pulldown-cmark 0.13", &doc, &|s| {
        use pulldown_cmark::Options as O;
        let options = O::ENABLE_TABLES | O::ENABLE_STRIKETHROUGH | O::ENABLE_TASKLISTS;
        let mut out = String::new();
        pulldown_cmark::html::push_html(&mut out, pulldown_cmark::Parser::new_ext(s, options));
        out.len()
    });
    bench("comrak 1.3", &doc, &|s| {
        let mut options = comrak::Options::default();
        options.extension.table = true;
        options.extension.strikethrough = true;
        options.extension.tasklist = true;
        options.extension.autolink = true;
        comrak::markdown_to_html(s, &options).len()
    });
}
