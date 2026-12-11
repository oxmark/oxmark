// Renders Mermaid fences with Comark 0.9.2 and its mermaid plugin, to build
// tests/fixtures/comark-mermaid.json. Comark 0.10 no longer ships that plugin.
//
// Usage (in a folder with `comark@0.9.2` and `@comark/html@0.9.2` installed):
//   node scripts/comark_mermaid_fixtures.mjs > tests/fixtures/comark-mermaid.json
import { renderHtml } from '@comark/html'
import mermaid from 'comark/plugins/mermaid'

const cases = [
  { name: 'mermaid', mermaid: true, markdown: '```mermaid\nflowchart LR\n  A[Start] --> B{Ok?}\n```\n' },
  { name: 'mermaid props', mermaid: true, markdown: '```mermaid {.big #chart title="My chart" height=200px}\ngraph TD\n  A --> B\n```\n' },
  { name: 'mermaid theme', mermaid: { theme: 'forest', themeDark: 'dark' }, markdown: '```mermaid\ngraph TD\n  A["a < b & c"] --> B\n```\n' },
  { name: 'mermaid prefix', mermaid: true, markdown: '```mermaidjs\ngraph TD\n```\n\n    indented mermaid\n' },
  { name: 'mermaid in component', mermaid: true, markdown: '::note\n```mermaid\ngraph TD\n```\n::\n' },
]

const out = []
for (const c of cases) {
  const options = c.mermaid === true ? {} : c.mermaid
  const html = await renderHtml(c.markdown, { plugins: [mermaid(options)] })
  out.push({ name: c.name, markdown: c.markdown, mermaid: options, html })
}
console.log(JSON.stringify(out, null, 1))
