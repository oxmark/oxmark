# Oxmark performance

This report compares the optimized parser and renderer with `main` at
`1d4131f`. The baseline was measured at `fec336b`, which has the same source
tree as `1d4131f`. It measures the default, dependency-free engine through its
public API.

## Rust optimization inventory

| Technique | Applied in Oxmark | What to measure when extending it |
| --- | --- | --- |
| Skip work on common inputs | Short, single-line paragraphs bypass the block arena. Plain inline text bypasses the inline arena. Table and HTML handling use cheap input checks before entering the slow paths. | Track short-document latency and long documents with sparse syntax. An extra full scan can cost more than the work it skips. |
| Borrow, then allocate on change | Inline literals and ordinary attribute names borrow source data. Component scopes borrow the AST's attributes, and footnote definition keys borrow source labels when possible. | Check how often `Cow` becomes owned. Inspect the remaining component and slot copies during block conversion and the copies needed for transformed text. [Rust `Cow`](https://doc.rust-lang.org/std/borrow/enum.Cow.html) |
| Use stack storage for bounded scratch | Component and slot rendering passes temporary arrays of attribute references. Footnote IDs format their numeric suffix in a 10-byte stack buffer and write into the output string. | Compare stack use and allocation counts. Keep document-sized or deeply recursive data off the stack. |
| Inline small collections in their owner | A block with one child stores its index inside the arena node. Only a second child requires a separate vector. | Compare node size, cache behavior, and allocation counts for flat and deeply nested inputs. Inline storage in a heap-allocated arena is still heap memory. |
| Reuse storage and reserve known sizes | Inline parsing borrows the document's scratch vectors directly. Table rows reserve the final column count and stream cells into it. `render_html_to` appends to a caller-owned string whose capacity can be reused. | Count reallocations and requested bytes. Reserve using known sizes or measured estimates to keep sparse input cheap. [Rust `Vec` capacity](https://doc.rust-lang.org/std/vec/struct.Vec.html#capacity-and-reallocation) |
| Replace temporary collections with iterators | Table detection counts cells without buffering them. Autolink hosts validate borrowed segments and reuse the first validation when path trimming leaves the host intact. | Check delimiter-heavy inputs, Unicode, and escaped separators. Iterator rewrites are useful when they remove work or let consumers stop early. |
| Keep expensive indexes off the common path | Adjacent matching backtick runs avoid a hash map. A run-length index is built on the first mismatch to keep unsuccessful searches bounded. Footnote definitions and reference positions share one hash lookup. | Benchmark successful and unmatched scans. Preserve the default hasher for keys derived from untrusted input unless equivalent protections are demonstrated. |
| Use byte scans for ASCII syntax | Inline dispatch inspects bytes and reuses the plain prefix already scanned. The existing word-at-a-time newline and HTML-escape scans remain useful for longer runs. | Compare scalar, word-at-a-time, and SIMD search separately on short lines, large documents, and other CPU families. Respect UTF-8 slice boundaries. |
| Specialize the build after measuring the algorithm | The comparison includes a separate ThinLTO, single-codegen-unit, native-CPU build. The default Cargo profile is the baseline for the source comparison. | Measure size, throughput, and compile time on the deployment target. A representative PGO run is a further experiment. [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) · [Rust PGO](https://doc.rust-lang.org/rustc/profile-guided-optimization.html) |

An experiment replacing the renderer's case-insensitive tag scans with a
binary search slowed HTML rendering by about 10% at that stage. The original
tag lookup performed better and was kept.

## Reproduce the comparison

From the optimized checkout, build the same benchmark driver against both
revisions. The comparison runs both binaries from this checkout, so the README
input is identical. The fixture JSON files used by the benchmark are the same
at both revisions.

```sh
baseline_dir=$(mktemp -d)
git archive 1d4131f | tar -xf - -C "$baseline_dir"
mkdir "$baseline_dir/benches"
cp benches/performance.rs "$baseline_dir/benches/"
printf '\n[[bench]]\nname = "performance"\nharness = false\n' >> "$baseline_dir/Cargo.toml"

bench_binary() {
  cargo bench --locked --bench performance --no-run --message-format=json "$@" |
    python3 -c 'import json, sys
for line in sys.stdin:
    item = json.loads(line)
    if item.get("executable") and item["target"]["name"] == "performance":
        print(item["executable"])'
}

before=$(CARGO_TARGET_DIR="$baseline_dir/target" bench_binary --manifest-path "$baseline_dir/Cargo.toml")
after=$(bench_binary)
python3 scripts/compare_performance.py "$before" "$after" \
  --rounds 10 --milliseconds 60 --raw /tmp/oxmark-performance-samples.csv
```

The driver warms up each workload, then times a batch of documents. Parse time
includes dropping the AST. Render time uses prebuilt ASTs and a reusable output
string. End-to-end time includes parsing, HTML allocation, and dropping the
result. The CommonMark corpus uses the reference rendering options. Other
cases use default safe rendering, with footnotes explicitly enabled for that
workload. The comparison alternates the order of the two binaries each round
and checks the input sizes and AST or HTML fingerprints before comparing timings.

## Source comparison

Apple M5 Max, arm64 macOS 27.2.1, Rust 1.98.1, default Cargo bench profile,
10 paired rounds with at least 60 ms per workload and phase. The percentages
are medians of paired elapsed-time changes. Negative values mean less time.
End-to-end timings are medians of the individual builds, in microseconds per
workload. A fixture workload contains multiple independent documents.

| Workload | Parse | Render | End to end, baseline → optimized | Paired change |
| --- | ---: | ---: | ---: | ---: |
| Tiny paragraph | -56.2% | -0.2% | 0.244 → 0.140 µs | -43.3% |
| Prose | -23.3% | +1.1% | 29.0 → 23.5 µs | -18.9% |
| 4,096 short paragraphs | -37.1% | -0.2% | 367.6 → 247.8 µs | -32.8% |
| Project README | -20.6% | -7.4% | 47.3 → 38.8 µs | -18.2% |
| 652 CommonMark examples | -11.5% | -1.3% | 296.4 → 269.2 µs | -9.4% |
| 288 Comark examples | -10.1% | -28.3% | 341.7 → 294.1 µs | -14.2% |
| Nested task lists | -11.8% | -37.5% | 202.4 → 169.7 µs | -16.2% |
| GFM tables | -36.7% | -2.0% | 188.7 → 125.5 µs | -33.6% |
| Extended autolinks | -35.7% | -0.1% | 150.3 → 106.4 µs | -29.4% |
| Code spans | -19.1% | +0.3% | 152.9 → 128.0 µs | -16.2% |
| Raw HTML | -0.6% | -26.2% | 259.4 → 246.8 µs | -4.6% |
| Comark components and slots | -8.5% | -65.5% | 235.3 → 151.0 µs | -35.8% |
| Repeated footnotes | -9.0% | -42.0% | 112.1 → 89.9 µs | -19.8% |
| Unmatched backticks | +0.1% | -0.3% | 38.2 → 38.4 µs | +0.6% |

End-to-end time fell in every pair for 13 workloads. Unmatched backticks
were effectively flat, with a median change of +0.6% and paired changes
from −3.4% to +6.7%. All 42 workload/phase fingerprints matched. A separate
seeded differential run matched the AST and HTML for 100,000 generated
documents in each of four modes (default, CommonMark, GFM, and footnotes).

### Allocation counts

A separate release diagnostic counted system allocator calls for one iteration
of the same end-to-end workloads. Calls include allocation, zeroed allocation,
and reallocation. Requested bytes sum the new size at each call and describe
allocation traffic. Peak memory usage was outside this measurement.

| Workload | Calls, baseline → optimized | Requested bytes, baseline → optimized |
| --- | ---: | ---: |
| Tiny paragraph | 7 → 4 | 1,485 → 253 |
| 4,096 short paragraphs | 4,115 → 4,115 | 3,961,088 → 2,584,528 |
| GFM tables | 3,868 → 2,840 | 1,202,061 → 705,213 |
| Extended autolinks | 3,597 → 2,062 | 867,648 → 798,032 |
| Comark components and slots | 8,976 → 3,601 | 952,192 → 854,672 |
| Repeated footnotes | 2,068 → 1,052 | 551,860 → 539,652 |
| Code spans | 1,550 → 1,551 | 990,656 → 990,672 |

The code-span workload incurred one additional allocation call and 16 bytes
of allocation traffic while its elapsed time fell.

### Compiler profile experiment

On the optimized source, eight additional paired rounds compared the default
build with this machine-specific profile:

```sh
CARGO_PROFILE_BENCH_LTO=thin CARGO_PROFILE_BENCH_CODEGEN_UNITS=1 \
  RUSTFLAGS='-C target-cpu=native' cargo bench --locked --bench performance
```

The combined profile cut end-to-end time by 4.9% for CommonMark, 4.3% for
raw HTML, and 3.0% for Comark. GFM tables took 3.7% longer, and unmatched
backticks took 2.1% longer. The benchmark executable shrank from 1.90 MB to
1.48 MB. The default project profile was retained because the results depend
on the workload and target CPU. Cargo applies profile settings from the
consumer's workspace root. [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)

The compatibility checks covered default and all-feature builds, including
CommonMark, GFM, Comark, HTML sanitization, pathological inputs, highlighting,
and Mermaid. The performance timings cover the core engine on this one host.

## Comparison with other Rust engines

`scripts/engine_comparison` is a separate crate (outside the package and the
workspace) that times Markdown to HTML for oxmark, pulldown-cmark and comrak
on one file. GFM extensions are enabled where the engine has them. It reports
the best of 15 runs after 3 warm-up runs.

```sh
cd scripts/engine_comparison
cargo run --release -- /path/to/corpus.md
```

Linux x86_64 cloud container (4 vCPU Xeon @ 2.30 GHz), Rust 1.97.0, release
profile, measured on 2026-12-03. Shared cloud hosts are noisy, so read the
ratios, not the absolute numbers.

**Real-world READMEs**: 835 KB, 400 `README.md` files from a Cargo registry
cache, concatenated.

| Engine | Time | Throughput |
| --- | ---: | ---: |
| oxmark, default options | 7.86 ms | 109 MB/s |
| oxmark, `Options::gfm()` | 5.79 ms | 148 MB/s |
| pulldown-cmark 0.13 | 3.65 ms | 234 MB/s |
| comrak 1.3 | 8.13 ms | 105 MB/s |

**CommonMark spec examples**: 316 KB, the spec examples repeated 20 times.

| Engine | Time | Throughput |
| --- | ---: | ---: |
| oxmark, default options | 13.91 ms | 23 MB/s |
| oxmark, `Options::gfm()` | 11.42 ms | 28 MB/s |
| pulldown-cmark 0.13 | 7.94 ms | 41 MB/s |
| comrak 1.3 | 15.09 ms | 22 MB/s |

The engines do different work, so this is a direction, not a verdict. oxmark
and comrak build a full tree before rendering; pulldown-cmark streams events
straight into HTML. oxmark's default options also run the Comark extensions
(components, attributes, heading ids, raw HTML sanitization), which explains
most of the gap between its two rows.

A callgrind profile of the README corpus (default options) shows no single
hotspot: HTML escaping is 6% of instructions, block line handling 7%,
allocator calls about 11% spread over many call sites, and bracket pairing
3.5%. Bracket pairing now skips 8-byte words without `[`, `]` or `\`, the
same word-at-a-time test the HTML escaper uses, which saves 1.1% of
instructions on that corpus. Closing most of the remaining gap to
pulldown-cmark would need a render path that does not build the tree for
`to_html`, a structural change left for later.

## Parser hot paths (2026-12-08)

A callgrind profile of 400 real `README.md` files from a Cargo registry
cache (318 KB) pointed at four costs that the synthetic workloads hid:

- **CRLF line splitting.** One `\r` anywhere in a document switched line
  splitting to a byte-by-byte search. It now tests 8-byte words for `\n` or
  `\r`, like the LF-only path.
- **Heading ids.** The id maps grew one heading at a time, so most inserts
  rehashed every key with SipHash. They are now sized from the heading count,
  each map is hashed once per heading, and ASCII heading text is lowercased
  while it is slugified instead of being copied first. The default hasher is
  kept, since the keys come from untrusted input.
- **Autolink prefilter.** Each paragraph ran three substring searches for
  `@`, `://` and `www.`. Below 20 bytes the standard library cannot use its
  vectorized search and the setup of the generic one dominates, so short
  paragraphs now use one pass over the bytes.
- **Inline vectors.** The inline children of a node are counted (a run of
  text counts once, since it is merged) and the output vector is sized up
  front instead of regrowing from 4.

Instructions per document (callgrind, `to_html` with default options, Linux
x86_64, Rust 1.97.0). Instruction counts are used because the shared cloud
host makes wall-clock medians swing by ±10% between identical builds.

| Input | Before | After | Change |
| --- | ---: | ---: | ---: |
| 400 READMEs, 318 KB | 28.04 M | 25.15 M | -10.3% |
| Project README with CRLF line ends | 1.409 M | 1.276 M | -9.4% |
| 256 headings (`headings` workload) | 2.924 M | 2.534 M | -13.3% |
| Project README | 1.127 M | 1.073 M | -4.8% |
| CommonMark spec examples, concatenated | 5.735 M | 5.490 M | -4.3% |
| Nested task lists (`lists`) | 5.510 M | 5.098 M | -7.5% |
| Raw HTML (`html`) | 6.915 M | 6.756 M | -2.3% |
| Prose (`prose`) | 0.847 M | 0.845 M | -0.2% |
| Components (`components`) | 5.001 M | 4.992 M | -0.2% |

On the README corpus, the median of six alternating wall-clock runs fell from
about 5.0 ms to 4.35 ms. The benchmark gained `headings` and `crlf_readme`
workloads for these paths.

## Second pass on the README profile (2026-12-08)

With the earlier costs gone, the README profile was flat. Four small fixes,
none of them changing the API or the output:

- **Heading ids, again.** The set of used ids and the per-slug counters are
  one map now, entered once for a new heading, so a new id costs one hash
  and one copy instead of three hashes and two copies. Suffixed ids are
  built without `format!`, and the heading text buffer is reused.
- **HTML escaping.** The word-at-a-time scan now jumps straight to the first
  byte to escape (the lowest set bit of the match mask) and also tests the
  last 1 to 7 bytes as one zero-padded word, instead of stepping byte by
  byte after a match and at the end of every text run.
- **Block arena.** Every node edit went through an out-of-line `IndexMut`
  that checked the streaming undo log. The check is inlined and the copy
  for the undo log moved to a cold function.
- **Link destinations.** Plain bytes of a destination are skipped with one
  table lookup each instead of a five-way `match`.

A rewrite of the raw-HTML transform to leave the blocks before the first
HTML block in place was tried and dropped: it cost more than it saved.

Instructions per document, as above:

| Input | Before | After | Change |
| --- | ---: | ---: | ---: |
| 400 READMEs, 318 KB | 25.16 M | 23.72 M | -5.7% |
| 256 headings (`headings` workload) | 2.531 M | 2.312 M | -8.7% |
| Project README with CRLF line ends | 1.277 M | 1.220 M | -4.5% |
| Project README | 1.074 M | 1.016 M | -5.4% |
| CommonMark spec examples, concatenated | 5.486 M | 5.356 M | -2.4% |
| Nested task lists (`lists`) | 5.097 M | 4.869 M | -4.5% |
| Prose (`prose`) | 0.845 M | 0.805 M | -4.7% |
| Raw HTML (`html`) | 6.758 M | 6.687 M | -1.1% |
| Components (`components`) | 4.989 M | 4.928 M | -1.2% |

The HTML output of every input above is byte-for-byte the same before and
after.

## Buffers, preallocation and threads (2026-12-08)

Each idea was measured on its own and kept only when it gained:

- **Preallocation.** The HTML output is sized at 1.5 times the input plus
  128 bytes (it is 1.2 to 2.2 times the input on the corpus above). The inline
  node buffer is sized from the block's text. The block arena starts at one
  node per 16 bytes, and a container's child list starts at four entries
  instead of growing from two.
- **Buffer reuse.** The block arena and the inline parser's node, delimiter
  and bracket buffers are kept per thread, emptied, for the next document.
  Buffers over 64 KB are freed instead, so a thread never keeps the memory
  of a huge document.
- **Threads.** With the `highlight` feature, a document with at least 8 KB
  of code in two or more blocks has its code blocks tokenized on up to
  8 threads (one per CPU) before rendering. Rendering then picks up each
  result, and any block that was not tokenized ahead is tokenized as before,
  so the HTML is the same. Mermaid diagrams stay serial, since their ids
  depend on rendering order.
- **Measured and dropped.** Data layout ideas (splitting hot and cold node
  fields, fewer indirections) were checked with cachegrind first. On the
  README corpus, the L1 data miss rate is 1.9% and the last-level rate is
  0.2%, so memory layout is not what limits the parser.

Instructions per document, as above:

| Input | Before | After | Change |
| --- | ---: | ---: | ---: |
| Short release note (143 bytes, 5 blocks) | 35.08 K | 31.30 K | -10.8% |
| 400 READMEs, 318 KB | 23.73 M | 23.70 M | -0.1% |
| CommonMark spec examples, concatenated | 5.356 M | 5.325 M | -0.6% |
| Project README | 1.016 M | 1.010 M | -0.6% |
| Other workloads | | | ±0.1% |

Wall clock with highlighting (median of 20 runs, 4 CPUs): six Rust files of
the crate in one 42 KB document take 24 ms instead of 67 ms. A document with
four one-line blocks stays below the threshold and does not change (0.25 ms).

## Whole-stack comparison (2026-12-08)

This section measures the whole day of optimizations at once, from the
revisions before it to `main` after it, and compares the result with Comark.

| Repository | Before | After | Pull requests |
| --- | --- | --- | --- |
| oxmark | `cb33435f` | `2846a4f2` | #25, #27, #28 |
| oxlight | `96672d3` | `8a789c8` | #23, #25, #26 |
| oxmaid | `7ba9553` | `075ab00` | #73 |

### Method

`scripts/stack_comparison` is a separate crate (outside the package and the
workspace) with one driver for the three crates. `run.py` checks out both
revisions of oxmark, oxlight and oxmaid as git worktrees, builds the driver
twice with `[patch.crates-io]` pointing at each set, and alternates the two
builds for 5 rounds. Each run reports the median of its iterations after 3
warm-up renders; the table shows the median over the rounds. Every row also
compares a hash of the output, so both revisions produced the same HTML or SVG.

```sh
# clones of oxmark, oxlight and oxmaid side by side in ..
python3 scripts/stack_comparison/run.py --repos .. \
    --before oxmark=cb33435f,oxlight=96672d3,oxmaid=7ba9553 \
    --after oxmark=2846a4f2,oxlight=8a789c8,oxmaid=075ab00
```

Inputs, built by `run.py` from the `before` checkouts:

- **READMEs**: every `README*.md` in the local Cargo registry cache, sorted by
  path and concatenated. Building `scripts/engine_comparison` and oxlight's
  `scripts/comparison` first fills the cache; here that gave 232 files, 964 KB.
- **Short document**: a 143-byte release note, rendered 1,000 times per run.
- **Markdown with Rust code**: six oxmark source files (220 KB) in fenced
  `rust` blocks, highlighted with `github-light` and `github-dark`.
- **Rust**: oxlight's own sources, 201 KB. **JSON**: four grammar files, 341 KB.
- **oxmaid**: the 2,077 diagram sources of oxmaid's SVG fixtures.

Instruction counts come from callgrind on the same driver: (instructions for
3 iterations − instructions for 1) / 2, with `tokenize_time_limit = None` for
oxlight so the time limit does not trip under valgrind. Wall clock on a shared
cloud host moves by ±10% between identical builds, so instruction counts are
the steadier figure where a workload runs on one thread.

### Results

Linux x86_64 cloud container (4 vCPU Xeon @ 2.30 GHz), Rust 1.97.0:

| Workload | Before | After | Wall clock | Instructions |
| --- | ---: | ---: | ---: | ---: |
| oxmark, READMEs, Comark defaults | 11.19 ms | 8.05 ms | −28% | −15.0% |
| oxmark, READMEs, `Options::gfm()` | 7.35 ms | 6.27 ms | −15% | −14.7% |
| oxmark, short document ×1000 | 2.51 ms | 2.03 ms | −19% | −21.1% |
| oxmark + oxlight, Markdown with Rust code, two themes | 345.81 ms | 110.46 ms | ×3.13 | threads |
| oxlight, Rust, one theme | 146.16 ms | 122.14 ms | −16% | −21.8% |
| oxlight, Rust, two themes | 300.83 ms | 150.04 ms | ×2.00 | threads |
| oxlight, JSON, one theme | 69.20 ms | 60.36 ms | −13% | −16.8% |
| oxmaid, every SVG fixture (2,077 diagrams) | 3161.93 ms | 1647.93 ms | ×1.92 | — |

Output is identical on every row (for oxmaid, the driver compares the total
SVG size, since nine fixtures draw with unseeded rough.js). "threads" marks rows whose gain comes
mostly from spreading work over CPUs, which an instruction count does not
show.

### Comparison with Comark

`scripts/stack_comparison/comark/bench-comark.mjs` times `@comark/html` on
the same input files, with `@comark/plugin-shiki` (Rust grammar, the same two
themes) for the highlighted document. It reports the median of N renders
after 3 warm-up renders. The oxmark column is the `after` driver from above,
run in the same session.

```sh
(cd scripts/stack_comparison/comark && npm ci)
node scripts/stack_comparison/comark/bench-comark.mjs /tmp/oxmark-stack-comparison/inputs/readmes.md 15
node scripts/stack_comparison/comark/bench-comark.mjs /tmp/oxmark-stack-comparison/inputs/small.md 9
node scripts/stack_comparison/comark/bench-comark.mjs /tmp/oxmark-stack-comparison/inputs/code.md 5 shiki
```

Comark 0.10.0 on Node 22.23, median of three alternated sessions:

| Input | oxmark before | oxmark after | Comark | oxmark after vs Comark |
| --- | ---: | ---: | ---: | ---: |
| READMEs, 964 KB | 11.2 ms | 8.4 ms | 151 ms | 18× faster |
| Short document ×1000 | 2.5 ms | 2.1 ms | 45 ms | 21× faster |
| Markdown with Rust code, two themes | 346 ms | 116 ms | 234 ms | 2.0× faster |

Before the optimizations, oxmark with oxlight was 1.5 times slower than
Comark with Shiki on the highlighted document. oxlight's cheaper Oniguruma
searches and the highlighting of code blocks on several threads turned that
into a 2× lead.

## Whole-stack comparison (2026-12-12)

This section measures oxlight 0.2.0 (oxlight #33 to #37: one tokenizing pass
for all themes, a Shiki-style prefilter, lazy capture resets, then
[ferroni](https://crates.io/crates/ferroni)'s multi-pattern scanner in place of
Oniguruma) under the same oxmark and oxmaid, and compares the result with
Comark again. The tool and method are those of the
[2026-12-08 comparison](#method); `scripts/stack_comparison/Cargo.toml` now
asks for oxmark 0.4 and oxmaid 0.4 so that `[patch.crates-io]` applies to
current checkouts.

| Repository | Before | After |
| --- | --- | --- |
| oxmark | `bc935959` (0.4.0) | `bc935959` (0.4.0) |
| oxlight | `06d2e00` (0.1.3) | `73efe10` (same code as 0.2.0) |
| oxmaid | `a98aa72` | `a98aa72` |

```sh
python3 scripts/stack_comparison/run.py --repos .. \
    --before oxmark=bc935959,oxlight=06d2e00,oxmaid=a98aa72 \
    --after oxmark=bc935959,oxlight=73efe10,oxmaid=a98aa72
```

The cargo registry of this container held other crates than on 2026-12-08,
so the READMEs input is 214 files, 899 KB. The Rust input is oxlight 0.1.3's
own sources (225 KB) and the code document 228 KB. The oxmaid row now covers
2,467 diagrams (2,077 on 2026-12-08). The host was also slower that day: the
same oxmaid revision ran about 1.4 times slower than on 2026-12-08, so compare
ratios within a table, not across dates.

### Results

Linux x86_64 cloud container (4 vCPU), Rust 1.97.0, median of 5 alternated
rounds:

| Workload | oxlight 0.1.3 | oxlight 0.2.0 | Change |
| --- | ---: | ---: | ---: |
| oxmark, READMEs, Comark defaults | 9.60 ms | 10.36 ms | noise (same code) |
| oxmark, READMEs, `Options::gfm()` | 7.99 ms | 7.68 ms | noise (same code) |
| oxmark, short document ×1000 | 2.70 ms | 2.73 ms | noise (same code) |
| oxmark + oxlight, Markdown with Rust code, two themes | 143.71 ms | 44.54 ms | **×3.23** |
| oxlight, Rust, one theme | 181.15 ms | 42.18 ms | **×4.30** |
| oxlight, Rust, two themes | 212.90 ms | 72.18 ms | **×2.95** |
| oxlight, JSON, one theme | 73.56 ms | 46.30 ms | **×1.59** |
| oxmaid, every SVG fixture (2,467 diagrams) | 2874.97 ms | 2914.54 ms | noise (same code) |

Output is identical on every row. The oxmark rows run the same code on both
sides and show the noise of the host (±8%).

### Comparison with Comark

Same commands as [on 2026-12-08](#comparison-with-comark), with the inputs
above. Comark 0.10.0, `@comark/plugin-shiki` 0.10.0 and Shiki 4.6.1 on Node
22.23; the oxmark column is the `after` driver. Median of three alternated
sessions:

| Input | oxmark 0.4 + oxlight 0.2 | Comark 0.10 | oxmark vs Comark |
| --- | ---: | ---: | ---: |
| READMEs, 899 KB | 10.7 ms | 164 ms | 15× faster |
| Short document ×1000 | 3.0 ms | 66 ms | 22× faster |
| Markdown with Rust code, two themes | 50 ms | 325 ms | 6.5× faster |

On the highlighted document, oxmark went from 2.0× faster than Comark with
Shiki (2026-12-08, oxlight 0.1.2) to 6.5× faster. oxmark 0.4.0 on crates.io
still depends on oxlight 0.1: the gain reaches users with the oxmark release
that moves to oxlight 0.2.
