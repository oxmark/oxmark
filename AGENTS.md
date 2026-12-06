# Repository Guidelines

## Project Structure

Oxmark is a Rust library for parsing Comark, CommonMark, and GFM and rendering HTML. `src/lib.rs` exposes the public API, `src/ast.rs` defines the syntax tree, `src/block.rs` and `src/inline.rs` parse Markdown, and `src/html.rs` renders and sanitizes HTML. The `highlight` and `mermaid` Cargo features enable optional rendering integrations.

Integration tests live in `tests/`. Reference cases, grammars, and themes live in `tests/fixtures/`. Use `tests/fixtures/README.md` and the generators in `scripts/` when updating fixture data. Regenerate `src/tables.rs` with `scripts/gen_tables.py` when updating the entity or Unicode tables.

## Build and Development

CI uses stable Rust. Keep changes compatible with the Rust 1.87 minimum declared in `Cargo.toml`.

- `cargo build` builds the default library. Add `--all-features` to build both rendering integrations.
- `cargo run --example md2html < README.md` converts Markdown from stdin to HTML on stdout.
- `cargo fmt --check` checks formatting. Run `cargo fmt` to apply it.
- `cargo clippy --all-targets -- -D warnings` checks the default build. Repeat with `--all-features` before `--` to match CI.

## Coding Style

Use Rust 2021 conventions and four-space indentation. Name modules and functions in `snake_case` and types in `PascalCase`. Document public APIs with `///` comments. The crate forbids unsafe Rust. Preserve safe rendering defaults for untrusted Markdown.

## Testing

Run `cargo test` and `cargo test --all-features` before opening a PR. Add regression cases to the closest Rust integration suite, using descriptive `snake_case` names such as `repeated_footnote_references_get_unique_ids`. Use `cargo test --test comark` for a focused compatibility check. Put sanitization cases in `tests/security.rs` and adversarial input performance cases in `tests/pathological.rs`. Fuzz with `cargo +nightly fuzz run html -O fuzz/corpus/html fuzz/seeds/html -- -timeout=5` (or the `stream` target, which checks that streamed and whole-text parses agree); a weekly workflow runs both. For release script changes, run `python3 -B scripts/test_release_ready.py`. CI also verifies that the Cargo package includes the test fixtures.

## Commits and Pull Requests

Use imperative Conventional Commit subjects with a scope when helpful, such as `fix(html): give footnotes unique IDs`. In the PR description, summarize the behavior change, link the relevant issue when available, and list the checks you ran. Include a minimal Markdown input and expected HTML when parser or renderer output changes.
