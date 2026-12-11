# Test fixtures

- `commonmark-0.31.2.json`: every example of the
  [CommonMark Spec 0.31.2](https://spec.commonmark.org/0.31.2/), by John MacFarlane,
  licensed under [CC-BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
- `gfm-0.29-extensions.json`: the extension examples (tables, task lists,
  strikethrough, autolinks, tag filter) of the
  [GitHub Flavored Markdown Spec 0.29](https://github.github.com/gfm/), licensed under
  [CC-BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).

Both were extracted from the `spec.txt` sources with `scripts/extract_spec.py`.
- `comark.json`: HTML rendered by [Comark](https://comark.dev) 0.9.2 (MIT) for
  heading ids and footnotes, generated with `scripts/comark_fixtures.mjs`.
- `comark-highlight.json`: HTML rendered by Comark 0.10.0 with
  `@comark/plugin-shiki` 0.10.0 (Shiki 4.6, `@shikijs/transformers` 4.6),
  generated with `scripts/comark_highlight_fixtures.mjs`.
- `comark-mermaid.json`: HTML rendered by Comark 0.9.2 with its mermaid plugin
  (dropped in Comark 0.10), generated with `scripts/comark_mermaid_fixtures.mjs`.
- `shiki/`: the grammars and themes those cases use, copied from oxlight's
  fixtures; see `shiki/LICENSES.md` for their licenses.
