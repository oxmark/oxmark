// Times Comark's Markdown to HTML (@comark/html) on one file: 3 warm-up renders, then the median of N.
// usage: node bench-comark.mjs <file> [runs] [shiki]
// Files under 1 KB are rendered 1,000 times per run. `shiki` adds @comark/plugin-shiki
// with the Rust grammar and the github-light and github-dark themes.
import { readFileSync } from 'node:fs'
import { createHtmlRenderer } from '@comark/html'
import shiki from '@comark/plugin-shiki'
import rust from '@shikijs/langs/rust'
import githubLight from '@shikijs/themes/github-light'
import githubDark from '@shikijs/themes/github-dark'

const [file, runs = '15', mode] = process.argv.slice(2)
const md = readFileSync(file, 'utf8')
const reps = md.length < 1024 ? 1000 : 1
const render = createHtmlRenderer(mode === 'shiki'
  ? { plugins: [shiki({ languages: [rust], themes: { light: githubLight, dark: githubDark } })] }
  : {})
for (let i = 0; i < 3; i++) await render(md)
const times = []
for (let i = 0; i < Number(runs); i++) {
  const t = performance.now()
  for (let r = 0; r < reps; r++) await render(md)
  times.push(performance.now() - t)
}
times.sort((a, b) => a - b)
console.log(times[times.length >> 1].toFixed(3))
