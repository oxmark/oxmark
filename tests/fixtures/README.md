# Test fixtures

- `commonmark-0.31.2.json`: every example of the
  [CommonMark Spec 0.31.2](https://spec.commonmark.org/0.31.2/), by John MacFarlane,
  licensed under [CC-BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
- `gfm-0.29-extensions.json`: the extension examples (tables, task lists,
  strikethrough, autolinks, tag filter) of the
  [GitHub Flavored Markdown Spec 0.29](https://github.github.com/gfm/), licensed under
  [CC-BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).

Both were extracted from the `spec.txt` sources with `scripts/extract_spec.py`.
- `comark-spec.json`: the SPEC examples of [Comark](https://comark.dev) 0.10.1
  (MIT), extracted from `packages/comark/SPEC` with
  `scripts/extract_comark_spec.py`.
- `comark.json`: HTML rendered by Comark 0.10.1 for heading ids, footnotes,
  tight list items and raw HTML in components, generated with
  `scripts/comark_fixtures.mjs`.
- `comark-highlight.json`: HTML rendered by Comark 0.10.1 with
  `@comark/plugin-shiki` 0.10.1 (Shiki 4.6.1, `@shikijs/transformers` 4.6.1),
  generated with `scripts/comark_highlight_fixtures.mjs`.
- `comark-mermaid.json`: HTML rendered by Comark 0.9.2 with its mermaid plugin
  (dropped in Comark 0.10), generated with `scripts/comark_mermaid_fixtures.mjs`.
- `shiki/`: the grammars and themes those cases use, copied from oxlight's
  fixtures; see `shiki/LICENSES.md` for their licenses.
