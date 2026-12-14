import { expect, it } from 'bun:test'
import { dirname } from 'node:path'
import { compile } from '@tailwindcss/node'
import { Scanner } from '@tailwindcss/oxide'

// Tailwind's space-x/y-* and divide-x/y select `> :not(:last-child)`, which in
// WebKit restyles everything beside each newly added element (index.css). Use
// stack-y-* and divide-rows-* instead. Tailwind picks class names up from any
// text it scans, comments and tests included, so this checks the stylesheet it
// builds, scanning sources as @tailwindcss/vite does from the Vite root.
it('builds no stylesheet rule WebKit restyles every sibling for', async () => {
  const css = await Bun.file(`${import.meta.dir}/index.css`).text()
  const compiler = await compile(css, { base: import.meta.dir, onDependency: () => {} })
  const root =
    compiler.root === 'none'
      ? []
      : compiler.root === null
        ? [{ base: dirname(import.meta.dir), pattern: '**/*', negated: false }]
        : [{ ...compiler.root, negated: false }]
  const scanner = new Scanner({ sources: [...root, ...compiler.sources] })
  const built = compiler.build(scanner.scan())

  expect(built).toContain('.stack-y-2')
  const offenders = built.split('}').filter((rule) => rule.includes(':not(:last-child)'))
  expect(offenders).toEqual([])
})
