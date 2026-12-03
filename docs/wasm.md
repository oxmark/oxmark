# WebAssembly feasibility

A WebAssembly build of oxmark would bring the same rendering to browser
previews, edge functions and JavaScript runtimes. This note records what
builds today, what blocks syntax highlighting, and a proposed path. It was
checked on 2026-12-03 with Rust 1.97.0.

## What builds today

| Features | `wasm32-unknown-unknown` | `wasm32-wasip1` |
| --- | --- | --- |
| none (core parser and renderer) | builds | builds |
| `mermaid` (oxmaid) | builds | builds |
| `highlight` (oxlight) | fails: `onig_sys` needs C headers (`stdlib.h`) | fails without a WASI C sysroot |

The core and oxmaid are pure Rust with no I/O, so they compile for both
targets without changes.

A probe `cdylib` exposed `oxmark::to_html` through three `extern "C"`
functions, built with `opt-level = "s"`, LTO, one codegen unit,
`panic = "abort"` and stripped symbols:

| Build | `.wasm` | gzip -9 |
| --- | ---: | ---: |
| core | 413 KB | 173 KB |
| core + `mermaid` | 2.7 MB | 1.0 MB |

In Node 22, the core module rendered the 835 KB README corpus of
[the engine comparison](performance.md#comparison-with-other-rust-engines) in
15.8 ms (54 MB/s), about half the native speed of the same options
(7.9 ms). The probe optimized for size; `opt-level = 3` should narrow the
gap.

## The highlighting blocker

oxlight runs TextMate grammars on Oniguruma, a C library built by `onig_sys`
through the `cc` crate. Compiling it for WebAssembly needs a C toolchain with
a libc for the target:

- **`wasm32-wasip1`**: [wasi-sdk](https://github.com/WebAssembly/wasi-sdk)
  provides clang and wasi-libc. Pointing `CC_wasm32_wasip1` and
  `CFLAGS_wasm32_wasip1="--sysroot=…/wasi-sysroot"` at it should build
  Oniguruma. This was not verified here: the probe environment could not run
  the downloaded toolchain. The module then needs a WASI host, which Node,
  Deno, Wasmtime and most edge runtimes provide, and browsers do through a
  shim.
- **`wasm32-unknown-unknown`** (wasm-bindgen, plain browsers): there is no
  libc. Oniguruma needs `malloc`, `free`, `memcpy` and a few string
  functions, which a small shim can provide on top of Rust's allocator. This
  is what `vscode-oniguruma` does with Emscripten, which is how Shiki runs
  Oniguruma in browsers.
- **Pure Rust**: replacing Oniguruma with a Rust engine would remove the C
  dependency everywhere. No Rust engine supports the full Oniguruma syntax
  that TextMate grammars use (lookbehind, backreferences, `\G`, possessive
  quantifiers, Unicode properties). Shiki's JavaScript engine shows the size
  of that work: it rewrites each pattern for another engine and still lists
  unsupported grammars.

## Proposed path

1. Publish an `oxmark` npm package built with `wasm-bindgen` for
   `wasm32-unknown-unknown` with the core and, as a separate build, Mermaid.
   It needs no C toolchain and works in every JavaScript runtime.
2. Add `cargo build --target wasm32-unknown-unknown --features mermaid` to CI
   so that the core and oxmaid keep compiling for WebAssembly.
3. For highlighting, try the `wasm32-wasip1` build of `onig_sys` with
   wasi-sdk first, because it needs no code changes. Then decide between a
   WASI package and a libc shim for `wasm32-unknown-unknown`. Until then,
   JavaScript users can highlight with Shiki itself, which oxlight matches.
