import { expect, it } from 'bun:test'
import { gzipSync } from 'node:zlib'
import { LARGEST_DRAWING, readDrawing } from './drawing'

const drawing = { w: 512, h: 512, layers: [{ ty: 4 }], assets: [{ id: 'comp', layers: [] }] }
const file = (what: unknown) => new Blob([JSON.stringify(what)])
const packed = (what: string) => new Blob([gzipSync(what)])

it('reads a drawing, packed or not', async () => {
  expect(await readDrawing(packed(JSON.stringify(drawing)))).toEqual(drawing)
  expect(await readDrawing(file(drawing))).toEqual(drawing)
})

it('refuses what unpacks to too much, or to nothing of use', async () => {
  expect(readDrawing(packed(' '.repeat(LARGEST_DRAWING + 1)))).rejects.toThrow('too large')
  expect(readDrawing(new Blob(['nope']))).rejects.toThrow()
  expect(readDrawing(file({}))).rejects.toThrow()
})

it('refuses a drawing that would fetch something', async () => {
  const picture = { id: 'i', u: 'https://example.com/', p: 'seen.png' }
  const font = { list: [{ fPath: 'https://example.com/a.woff', origin: 3 }] }
  for (const more of [{ assets: [picture] }, { fonts: font }, { assets: [null] }])
    expect(readDrawing(file({ ...drawing, ...more }))).rejects.toThrow('other files')
})
