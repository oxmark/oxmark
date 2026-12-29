# Changelog

## [0.9.0](https://github.com/oxmark/oxmark/compare/v0.8.1...v0.9.0) (2026-12-29)


### ⚠ BREAKING CHANGES

* **mermaid:** the `mermaid` feature draws diagrams like Mermaid 13. The `mermaid13` feature is replaced by `mermaid12`, for `oxmaid::RenderOptions::mermaid12()`.

### Features

* **mermaid:** draw diagrams like Mermaid 13 ([#67](https://github.com/oxmark/oxmark/issues/67)) ([f4834bf](https://github.com/oxmark/oxmark/commit/f4834bfcf0a2f10c2a1aed601b1a2f38c5c9218b))
* **mermaid:** update to oxmaid 0.9 ([#70](https://github.com/oxmark/oxmark/issues/70)) ([ed10434](https://github.com/oxmark/oxmark/commit/ed10434c548e7056e4c6f8e49e80cc81b65cbf24))

## [0.8.1](https://github.com/oxmark/oxmark/compare/v0.8.0...v0.8.1) (2026-12-26)


### Bug Fixes

* bound copied output, align both rendering paths and read more YAML ([#63](https://github.com/oxmark/oxmark/issues/63)) ([58b6cda](https://github.com/oxmark/oxmark/commit/58b6cda95eae8425cb67599a10026cb392a8575f)), refs [#49](https://github.com/oxmark/oxmark/issues/49)
* **deps:** require oxmaid 0.7.1 and oxlight 0.3.4 ([#65](https://github.com/oxmark/oxmark/issues/65)) ([c02c0da](https://github.com/oxmark/oxmark/commit/c02c0dadeb95745e333c2629fbb3bc25906d2757))

## [0.8.0](https://github.com/oxmark/oxmark/compare/v0.7.0...v0.8.0) (2026-12-22)


### Features

* **mermaid:** update to oxmaid 0.7 and add the mermaid13 feature ([#61](https://github.com/oxmark/oxmark/issues/61)) ([074e888](https://github.com/oxmark/oxmark/commit/074e8887945d2e5d5491fa99e3b73c7ccfc8d1f0))


### Performance Improvements

* **html:** render to_html directly from the block and inline trees ([#58](https://github.com/oxmark/oxmark/issues/58)) ([f7d14b1](https://github.com/oxmark/oxmark/commit/f7d14b157ef9aa760d5930398e815fdc5cb9b4d2))

## [0.7.0](https://github.com/oxmark/oxmark/compare/v0.6.0...v0.7.0) (2026-12-15)


### Features

* **highlight:** let callers turn off parallel highlighting ([#52](https://github.com/oxmark/oxmark/issues/52)) ([041f3fc](https://github.com/oxmark/oxmark/commit/041f3fcae05b6e551715586376b267aa8294df91))
* report the code that the renderer highlights with for_each_code ([#50](https://github.com/oxmark/oxmark/issues/50)) ([fa61b92](https://github.com/oxmark/oxmark/commit/fa61b9252832407066bc41c9f5cfb02c7cafa626))


### Bug Fixes

* **deps:** require oxlight 0.3.2 ([#56](https://github.com/oxmark/oxmark/issues/56)) ([43f3c78](https://github.com/oxmark/oxmark/commit/43f3c78f8ade9bf8908ed1273050ea2f54ab64fb))
* **deps:** require oxmaid 0.6.1 ([#57](https://github.com/oxmark/oxmark/issues/57)) ([1e00338](https://github.com/oxmark/oxmark/commit/1e00338ae0b087d137bbdc96832662bfc3cbf40f))
* **yaml:** read anchors, aliases, tags and multi-line flow collections ([#51](https://github.com/oxmark/oxmark/issues/51)) ([987da18](https://github.com/oxmark/oxmark/commit/987da18e075357c674cd13319fa4d2811841f5e7))


### Performance Improvements

* **stream:** hash arena indexes without SipHash in previews ([#55](https://github.com/oxmark/oxmark/issues/55)) ([70c097e](https://github.com/oxmark/oxmark/commit/70c097ead8306f78df906183fb4da7a8bbd3c8f7))

## [0.6.0](https://github.com/oxmark/oxmark/compare/v0.5.1...v0.6.0) (2026-12-14)


### ⚠ BREAKING CHANGES

* render Mermaid diagrams with oxmaid 0.6 ([#46](https://github.com/oxmark/oxmark/issues/46))

### Features

* render Mermaid diagrams with oxmaid 0.6 ([#46](https://github.com/oxmark/oxmark/issues/46)) ([eb62bcd](https://github.com/oxmark/oxmark/commit/eb62bcd951a5b1a3353ae5ae5c3913a59f506aed))

## [0.5.1](https://github.com/oxmark/oxmark/compare/v0.5.0...v0.5.1) (2026-12-14)


### Bug Fixes

* catch up with Comark 0.10.1 ([#44](https://github.com/oxmark/oxmark/issues/44)) ([c08223e](https://github.com/oxmark/oxmark/commit/c08223ef422e08ef01555d187e23283c05fa1b79))

## [0.5.0](https://github.com/oxmark/oxmark/compare/v0.4.0...v0.5.0) (2026-12-13)


### ⚠ BREAKING CHANGES

* the minimum supported Rust version is now 1.94.

### Features

* highlight with oxlight 0.2 ([#37](https://github.com/oxmark/oxmark/issues/37)) ([61e4363](https://github.com/oxmark/oxmark/commit/61e436347ca2fc87c997338e3b96f5d98fc4bf81))
* render every transformer of @shikijs/transformers like Comark ([#40](https://github.com/oxmark/oxmark/issues/40)) ([00610fb](https://github.com/oxmark/oxmark/commit/00610fb9cc57cb14586837f6a16ef794303b9c8d))
* render Mermaid diagrams with oxmaid 0.5 ([#41](https://github.com/oxmark/oxmark/issues/41)) ([0e0a22b](https://github.com/oxmark/oxmark/commit/0e0a22be31fc23c9768fada4b40e4bc920d20e26))

## [0.4.0](https://github.com/oxmark/oxmark/compare/v0.3.0...v0.4.0) (2026-12-11)


### Features

* apply Shiki notation transformers to highlighted code blocks ([#33](https://github.com/oxmark/oxmark/issues/33)) ([c96405b](https://github.com/oxmark/oxmark/commit/c96405bd60bcffe349cf4f66def9ccd203fa6b8a))
* render highlighted lines like Comark 0.10 ([#35](https://github.com/oxmark/oxmark/issues/35)) ([11e21f7](https://github.com/oxmark/oxmark/commit/11e21f7ebf0ead21fcdc130a4245b8aac1bc714f))

## [0.3.0](https://github.com/oxmark/oxmark/compare/v0.2.0...v0.3.0) (2026-12-09)


### ⚠ BREAKING CHANGES

* **deps:** oxmark re-exports oxmaid, so oxmark::oxmaid types now come from oxmaid 0.4.

### Features

* **deps:** update oxmaid to 0.4 and oxlight to 0.1.2 ([#31](https://github.com/oxmark/oxmark/issues/31)) ([05afe4f](https://github.com/oxmark/oxmark/commit/05afe4fcc8fa459680681f2f50bfd162a8529e7f))


### Bug Fixes

* **mermaid:** fall back to a code block when oxmaid panics ([#30](https://github.com/oxmark/oxmark/issues/30)) ([7f8b91c](https://github.com/oxmark/oxmark/commit/7f8b91cb91ef1934225688cae59a823043c3a619))


### Performance Improvements

* cut heading id, escaping, arena and link destination costs ([#27](https://github.com/oxmark/oxmark/issues/27)) ([ac50a18](https://github.com/oxmark/oxmark/commit/ac50a18011fc19e55c9a735ef6e07598a309daa7))
* reuse parser buffers, presize output and highlight code blocks in parallel ([#28](https://github.com/oxmark/oxmark/issues/28)) ([2846a4f](https://github.com/oxmark/oxmark/commit/2846a4f26dc98375325b2519d96e3717488567ee))
* speed up CRLF line splitting, heading ids and short paragraphs ([#25](https://github.com/oxmark/oxmark/issues/25)) ([700d116](https://github.com/oxmark/oxmark/commit/700d1160b97c3eac90de26e3116a5ced6807928b))

## [0.2.0](https://github.com/oxmark/oxmark/compare/v0.1.0...v0.2.0) (2026-12-06)


### Features

* expose the frontmatter as JSON and the headings of a document ([#14](https://github.com/oxmark/oxmark/issues/14)) ([c448540](https://github.com/oxmark/oxmark/commit/c4485409212c5b732b4a9bf5d234935fb7072496))


### Bug Fixes

* render Mermaid with oxmaid 0.3 and enforce its size limits ([#24](https://github.com/oxmark/oxmark/issues/24)) ([6851d35](https://github.com/oxmark/oxmark/commit/6851d35aa284f928c4a65f6235bc038d1cd6ce83))


### Performance Improvements

* speed up bracket pairing and compare with other engines ([#16](https://github.com/oxmark/oxmark/issues/16)) ([3c09795](https://github.com/oxmark/oxmark/commit/3c0979547dd9b2c5c639044c6a015b2a6c8c0496))

## 0.1.0 (2026-12-01)


### Features

* add Comark components, attributes and spans ([#4](https://github.com/oxmark/oxmark/issues/4)) ([6cb7cdf](https://github.com/oxmark/oxmark/commit/6cb7cdfd50fabf603a25db60f937004edd311c31))
* add the Markdown core with GFM, heading ids and footnotes ([#2](https://github.com/oxmark/oxmark/issues/2)) ([e9e59c4](https://github.com/oxmark/oxmark/commit/e9e59c49cb0b11856bfade9526efcb4931b15cb6))
* highlight code with oxlight and draw Mermaid diagrams with oxmaid ([#6](https://github.com/oxmark/oxmark/issues/6)) ([83f4f47](https://github.com/oxmark/oxmark/commit/83f4f47d4b9cbd84bb439f3f085941567dbf9ffb))
* parse raw HTML into elements like Comark ([#5](https://github.com/oxmark/oxmark/issues/5)) ([4cffc42](https://github.com/oxmark/oxmark/commit/4cffc42fe26553c52f639c2ff72efd33de347ac0))
* **parser:** add incremental Markdown streaming ([#10](https://github.com/oxmark/oxmark/issues/10)) ([7ba48b2](https://github.com/oxmark/oxmark/commit/7ba48b2aad290f6bcd37df92f153df719950c613))


### Bug Fixes

* address the Oxmark audit findings ([#7](https://github.com/oxmark/oxmark/issues/7)) ([1d4131f](https://github.com/oxmark/oxmark/commit/1d4131fed43ba749463238e430e6f2db0270ab1f))


### Performance Improvements

* speed up Markdown parsing and HTML rendering ([#8](https://github.com/oxmark/oxmark/issues/8)) ([ddb3697](https://github.com/oxmark/oxmark/commit/ddb36976a281344058b94acade43592977a486ae))
