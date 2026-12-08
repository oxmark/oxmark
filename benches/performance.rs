use std::hint::black_box;
use std::time::{Duration, Instant};

use oxmark::{parse_with, render_html_to, to_html_with, HtmlOptions, Options};

fn fixtures(json: &str) -> Vec<String> {
    let examples: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
    examples
        .into_iter()
        .filter_map(|example| example["markdown"].as_str().map(str::to_owned))
        .collect()
}

fn measure(mut run: impl FnMut(), minimum: Duration) -> f64 {
    let start = Instant::now();
    let mut batch = 1;
    while start.elapsed() < Duration::from_millis(2) {
        for _ in 0..batch {
            run();
        }
        batch *= 2;
    }
    let start = Instant::now();
    let mut batches = 0;
    loop {
        for _ in 0..batch {
            run();
        }
        batches += 1;
        let elapsed = start.elapsed();
        if elapsed >= minimum {
            return elapsed.as_secs_f64() * 1e9 / (batches * batch) as f64;
        }
    }
}

fn fingerprint(hash: u64, s: &str) -> u64 {
    // 0xFF cannot occur in UTF-8, so adjacent documents stay distinguishable.
    s.bytes().chain([0xff]).fold(hash, |hash, b| {
        (hash ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

fn main() {
    let filter = std::env::args().skip(1).find(|arg| !arg.starts_with('-'));
    let minimum = Duration::from_millis(
        std::env::var("OXMARK_BENCH_MS")
            .map_or(40, |value| value.parse::<u64>().expect("OXMARK_BENCH_MS"))
            .max(1),
    );
    let workloads = [
        ("tiny", vec!["Hello world.".into()], Options::default()),
        (
            "prose",
            vec!["Café visitors read the documentation and discuss their plans.\n\n".repeat(256)],
            Options::default(),
        ),
        (
            "short_paragraphs",
            vec!["One.\n\n".repeat(4096)],
            Options::default(),
        ),
        (
            "readme",
            vec![std::fs::read_to_string("README.md").expect("run from the repository root")],
            Options::default(),
        ),
        (
            "headings",
            vec![(0..256)
                .map(|n| format!("## Section {} about things\n\nText.\n\n", n % 64))
                .collect()],
            Options::default(),
        ),
        (
            "crlf_readme",
            vec![std::fs::read_to_string("README.md")
                .expect("run from the repository root")
                .replace('\n', "\r\n")],
            Options::default(),
        ),
        (
            "commonmark",
            fixtures(include_str!("../tests/fixtures/commonmark-0.31.2.json")),
            Options::commonmark(),
        ),
        (
            "comark",
            fixtures(include_str!("../tests/fixtures/comark-spec.json")),
            Options::default(),
        ),
        (
            "lists",
            vec![
                "- [x] A task with *emphasis*\n  - Nested **item**\n- Another task\n\n".repeat(256),
            ],
            Options::default(),
        ),
        (
            "tables",
            vec![format!(
                "| Name | Status | Count |\n| :--- | :---: | ---: |\n{}",
                "| Café | **Ready** | 42 |\n| a\\|b | ok | 7 |\n".repeat(256)
            )],
            Options::default(),
        ),
        (
            "autolinks",
            vec!["Visit https://example.org/a, www.example.org or a@example.org.\n\n".repeat(256)],
            Options::default(),
        ),
        (
            "code_spans",
            vec!["Use `cargo build` and `` a ` b `` for a snippet.\n\n".repeat(512)],
            Options::default(),
        ),
        (
            "html",
            vec![
                "<div class=\"card\">\n\nText with <span>**markup**</span>.\n\n</div>\n\n"
                    .repeat(256),
            ],
            Options::default(),
        ),
        (
            "components",
            vec![
                "::callout{type=\"note\" .wide}\n#title\nA :badge[New]{.green}.\n::\n\n"
                    .repeat(256),
            ],
            Options::default(),
        ),
        (
            "footnotes",
            vec![
                "A claim[^source] and another[^source].\n\n".repeat(256)
                    + "[^source]: *Citation*.\n",
            ],
            Options {
                footnotes: true,
                ..Options::default()
            },
        ),
        (
            "unmatched_backticks",
            vec![(1..257).map(|n| format!("x{}", "`".repeat(n))).collect()],
            Options::default(),
        ),
    ];

    println!("case,phase,documents,bytes,fingerprint,ns");
    let mut matched = false;
    for (name, inputs, opts) in workloads {
        if filter.as_ref().is_some_and(|filter| name != filter) {
            continue;
        }
        matched = true;
        assert!(!inputs.is_empty(), "empty benchmark case: {name}");
        let html = if name == "commonmark" {
            HtmlOptions::commonmark_trusted()
        } else {
            HtmlOptions::default()
        };
        let docs: Vec<_> = inputs.iter().map(|s| parse_with(s, &opts)).collect();
        let mut buffer = String::new();
        let mut ast_hash = 0xcbf29ce484222325;
        let mut html_hash = ast_hash;
        for (input, doc) in inputs.iter().zip(&docs) {
            ast_hash = fingerprint(ast_hash, &format!("{doc:?}"));
            buffer.clear();
            render_html_to(doc, &html, &mut buffer);
            assert_eq!(buffer, to_html_with(input, &opts, &html));
            html_hash = fingerprint(html_hash, &buffer);
        }

        let count = inputs.len();
        let bytes: usize = inputs.iter().map(String::len).sum();
        let parse = measure(
            || {
                for input in &inputs {
                    black_box(parse_with(black_box(input), black_box(&opts)));
                }
            },
            minimum,
        );
        let render = measure(
            || {
                for doc in &docs {
                    buffer.clear();
                    render_html_to(black_box(doc), black_box(&html), &mut buffer);
                    black_box(&buffer);
                }
            },
            minimum,
        );
        let end_to_end = measure(
            || {
                for input in &inputs {
                    black_box(to_html_with(
                        black_box(input),
                        black_box(&opts),
                        black_box(&html),
                    ));
                }
            },
            minimum,
        );
        println!("{name},parse,{count},{bytes},{ast_hash:016x},{parse:.1}");
        println!("{name},render,{count},{bytes},{html_hash:016x},{render:.1}");
        println!("{name},end_to_end,{count},{bytes},{html_hash:016x},{end_to_end:.1}");
    }
    assert!(matched, "unknown benchmark case: {filter:?}");
}
