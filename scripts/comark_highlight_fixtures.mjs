// Renders code blocks with Comark 0.10 and `@comark/plugin-shiki`, to build
// tests/fixtures/comark-highlight.json. (Mermaid fences: see
// scripts/comark_mermaid_fixtures.mjs.)
//
// Usage (in a folder with `comark`, `@comark/html`, `@comark/plugin-shiki`,
// `shiki` and `@shikijs/transformers` installed):
//   node scripts/comark_highlight_fixtures.mjs > tests/fixtures/comark-highlight.json
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { renderHtml } from '@comark/html'
import highlight from '@comark/plugin-shiki/core'
import {
  transformerMetaHighlight,
  transformerNotationDiff,
  transformerNotationErrorLevel,
  transformerNotationFocus,
  transformerNotationHighlight,
} from '@shikijs/transformers'

const fixtures = join(dirname(fileURLToPath(import.meta.url)), '../tests/fixtures/shiki')
const load = (path) => JSON.parse(readFileSync(join(fixtures, path), 'utf8'))
const theme = (name) => load(`themes/${name}.json`)
const languages = ['css', 'html', 'javascript', 'json', 'rust', 'typescript'].map((l) =>
  load(`langs/${l}.json`),
)

const ts = 'interface User {\n  name: string // the name\n  age?: number\n}\n\nconst user: User = { name: "Ada" }\n'
const rust = '/// Docs.\nfn main() {\n    let s = "a < b && c";\n    println!("{s}");\n}\n'

const transformers = {
  'notation-diff': transformerNotationDiff,
  'notation-highlight': transformerNotationHighlight,
  'notation-focus': transformerNotationFocus,
  'notation-error-level': transformerNotationErrorLevel,
  'meta-highlight': transformerMetaHighlight,
}
const notations = ['notation-diff', 'notation-highlight', 'notation-focus', 'notation-error-level']
const annotated = [
  'const a = 1 // [!code ++]',
  'const b = 2 // [!code --]',
  'const c = 3 // [!code highlight]',
  '// [!code focus:2]',
  'let d = a + b',
  'let e = "<x>" && c // [!code error]',
  'let f = 0 /* [!code warning] */',
  'let g // [!code info] keep',
  'let h // [!code hl:2]',
  'let i',
  'let j',
].join('\n') + '\n'

const cases = [
  { name: 'typescript', markdown: '```ts\n' + ts + '```\n' },
  { name: 'rust', markdown: '```rust\n' + rust + '```\n' },
  { name: 'json', markdown: '```json\n{"a": [1, true, null], "b": "x"}\n```\n' },
  { name: 'html with embedded css and js', markdown: '```html\n<style>a { color: red }</style>\n<script>let a = 1 < 2</script>\n<p class="x">Hi &amp; bye</p>\n```\n' },
  { name: 'html with embedded js', markdown: '```html\n<script>let a = 1 < 2</script>\n<p class="x">Hi & bye</p>\n<style>\n  .a { color: red }\n</style>\n```\n' },
  { name: 'filename, highlights and meta', markdown: '```ts [src/user.ts] {1,3-4} meta=1\n' + ts + '```\n' },
  { name: 'no language', markdown: '```\nplain <b> & text\n  indented\n```\n' },
  { name: 'text language', markdown: '```text\nplain <b>\n```\n' },
  { name: 'unknown language', markdown: '```nope\nfoo <bar>\n```\n' },
  { name: 'empty block', markdown: '```ts\n```\n' },
  { name: 'blank lines', markdown: '```ts\nconst a = 1\n\n\nconst b = 2\n```\n' },
  { name: 'indented code', markdown: '    let x = 1;\n' },
  { name: 'alias', markdown: '```rs\nfn x() {}\n```\n' },
  { name: 'tabs and whitespace', markdown: '```ts\n\tif (a) {\n\t\treturn   b\n\t}  \n```\n' },
  { name: 'nested in list and quote', markdown: '- item\n\n  ```ts\n  let a = 1\n  ```\n\n> ```json\n> [1]\n> ```\n' },
  { name: 'pre component with class', markdown: '::pre{.foo #bar}\n```ts\nlet a = 1\n```\n::\n' },
  { name: 'inline code', markdown: 'Run `const a = 1`{lang="ts"} or `x`{language=rust} but not `y` or `z`{lang=nope}.\n' },
  { name: 'single theme', themes: { light: 'github-light' }, markdown: '```ts\n' + ts + '```\n\nAnd `let a`{lang=ts}.\n' },
  { name: 'pre styles', preStyles: true, markdown: '```ts\nlet a = 1\n```\n' },
  { name: 'pre styles single theme', preStyles: true, themes: { light: 'github-light' }, markdown: '```ts\nlet a = 1\n```\n' },
  { name: 'italic theme', themes: { light: 'one-dark-pro' }, markdown: '```ts\n// comment\nthis.a = 1 // x\n```\n' },
  { name: 'inline code off', inlineCode: false, markdown: 'Run `let a`{lang=ts}.\n' },
  { name: 'transformers', transformers: notations, markdown: '```ts\n' + annotated + '```\n' },
  { name: 'transformers with highlights', transformers: notations, markdown: '```ts [a.ts] {1,3} meta\n' + annotated + '```\n' },
  { name: 'transformers remove the last line', transformers: notations, markdown: '```ts\nlet a\n// [!code focus]\n```\n\n```ts\n// [!code ++]\n```\n' },
  { name: 'transformers one theme', transformers: ['notation-diff'], themes: { light: 'github-light' }, markdown: '```rust\nfn a() {} // [!code ++]\n```\n' },
  { name: 'transformers jsx and plain', transformers: notations, markdown: '```js\nconst a = 1 // [!code --]\n```\n\n```\nplain // [!code ++]\n```\n\n```nope\nx // [!code ++]\n```\n' },
  { name: 'transformers meta highlight', transformers: ['meta-highlight', 'notation-diff'], markdown: '```ts {2} lines={1}\nlet a\nlet b // [!code ++]\n```\n' },
  { name: 'transformers keep inline code', transformers: notations, markdown: 'See `let a // [!code ++]`{lang=ts}.\n' },
  { name: 'transformers pre styles and class', transformers: notations, preStyles: true, markdown: '::pre{.foo}\n```ts\nlet a // [!code ++]\n```\n::\n' },
]

const out = []
for (const c of cases) {
  const themes = c.themes ?? { light: 'github-light', dark: 'github-dark' }
  const plugin = highlight({
    themes: Object.fromEntries(Object.entries(themes).map(([k, v]) => [k, theme(v)])),
    languages,
    preStyles: c.preStyles ?? false,
    inlineCode: c.inlineCode ?? true,
    transformers: c.transformers?.map((name) => transformers[name]()),
  })
  const html = await renderHtml(c.markdown, { plugins: [plugin] })
  out.push({
    name: c.name,
    markdown: c.markdown,
    highlight: { themes, preStyles: !!c.preStyles, inlineCode: c.inlineCode ?? true, transformers: c.transformers ?? [] },
    html,
  })
}
console.log(JSON.stringify(out, null, 1))
