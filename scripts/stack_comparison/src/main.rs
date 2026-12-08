//! Times one workload of the Oxmark stack and prints `median-ms output-hash`.
//!
//! usage: stack-comparison <workload> <runs> [args...]
//!   md <file>               oxmark::to_html (Comark defaults)
//!   gfm <file>              oxmark::to_html_with(Options::gfm())
//!   mdhl <file>             oxmark with oxlight, github-light and github-dark
//!   light <lang> <file>     oxlight::code_to_html, github-dark
//!   light2 <lang> <file>    oxlight::code_to_html, github-light and github-dark
//!   maid <fixtures-dir>     oxmaid::render on every `>>> ` source of the SVG fixtures
//!
//! `OXLIGHT_FIXTURES` names oxlight's `tests/fixtures` (grammars and themes).
//! Files under 1 KB are rendered 1,000 times per run.
use std::hash::{Hash, Hasher};
use std::hint::black_box;

fn hash(s: &str) -> u64 {
    let mut d = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut d);
    d.finish()
}

fn time(runs: usize, reps: usize, mut f: impl FnMut() -> String) {
    let first = f();
    for _ in 0..2 {
        black_box(f());
    }
    let mut t: Vec<f64> = (0..runs)
        .map(|_| {
            let s = std::time::Instant::now();
            for _ in 0..reps {
                black_box(f());
            }
            s.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    t.sort_by(|a, b| a.total_cmp(b));
    println!("{:.4} {:016x}", t[runs / 2], hash(&first));
}

fn highlighter() -> (oxlight::Highlighter, String, String) {
    let dir = std::env::var("OXLIGHT_FIXTURES").expect("OXLIGHT_FIXTURES");
    let mut h = oxlight::Highlighter::new();
    for l in std::fs::read_dir(format!("{dir}/langs")).unwrap() {
        h.load_language_json(&std::fs::read_to_string(l.unwrap().path()).unwrap())
            .unwrap();
    }
    let theme = |name: &str| std::fs::read_to_string(format!("{dir}/themes/{name}.json")).unwrap();
    let dark = h.load_theme_json(&theme("github-dark")).unwrap();
    let light = h.load_theme_json(&theme("github-light")).unwrap();
    (h, light, dark)
}

fn read(path: &str) -> (String, usize) {
    let s = std::fs::read_to_string(path).unwrap();
    let reps = if s.len() < 1024 { 1000 } else { 1 };
    (s, reps)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let runs: usize = a[2].parse().unwrap();
    match a[1].as_str() {
        "md" => {
            let (s, reps) = read(&a[3]);
            time(runs, reps, || oxmark::to_html(&s));
        }
        "gfm" => {
            let (s, reps) = read(&a[3]);
            let o = oxmark::Options::gfm();
            time(runs, reps, || {
                oxmark::to_html_with(&s, &o, &Default::default())
            });
        }
        "mdhl" => {
            let (s, reps) = read(&a[3]);
            let (h, _, _) = highlighter();
            let html = oxmark::HtmlOptions {
                highlight: Some(oxmark::Highlight::new(&h).themes("github-light", "github-dark")),
                ..Default::default()
            };
            time(runs, reps, || {
                oxmark::to_html_with(&s, &Default::default(), &html)
            });
        }
        "light" | "light2" => {
            let (code, reps) = read(&a[4]);
            let (h, light, dark) = highlighter();
            let o = if a[1] == "light2" {
                oxlight::HighlightOptions::with_themes(
                    a[3].as_str(),
                    vec![("light", light.as_str()), ("dark", dark.as_str())],
                )
            } else {
                oxlight::HighlightOptions::new(a[3].as_str(), dark)
            };
            time(runs, reps, || h.code_to_html(&code, &o).unwrap());
        }
        "maid" => {
            let mut srcs = vec![];
            for e in std::fs::read_dir(&a[3]).unwrap() {
                for line in std::fs::read_to_string(e.unwrap().path()).unwrap().lines() {
                    if let Some(s) = line.strip_prefix(">>> ") {
                        srcs.push(
                            s.replace("\\n", "\n")
                                .replace("\\t", "\t")
                                .replace("\\\\", "\\"),
                        );
                    }
                }
            }
            srcs.sort();
            time(runs, 1, || {
                let bytes: usize = srcs
                    .iter()
                    .map(|s| oxmaid::render(s).map_or(0, |x| x.len()))
                    .sum();
                bytes.to_string()
            });
        }
        w => panic!("unknown workload {w}"),
    }
}
