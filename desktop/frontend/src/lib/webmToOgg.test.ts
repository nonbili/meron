import { expect, it } from 'bun:test'
import { webmToOgg } from './webmToOgg'

const text = (value: string) => [...new TextEncoder().encode(value)]
const UNKNOWN = [0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]
const sized = (id: number[], body: number[]) => [...id, 0x40 | (body.length >> 8), body.length & 0xff, ...body]

/** One channel, 312 samples to skip. */
const HEAD = [...text('OpusHead'), 1, 1, 0x38, 1, 0x80, 0xbb, 0, 0, 0, 0, 0]
/** 20 ms in one frame. */
const packet = (length: number, fill = 7) => [0xf8, ...Array<number>(length - 1).fill(fill)]

/** As GStreamer writes one: neither the segment nor its clusters say how long they are. */
const recording = (packets: number[][], flags = 0x80) =>
  new Uint8Array([
    ...sized([0x1a, 0x45, 0xdf, 0xa3], [0x42, 0x82, 0x84, ...text('webm')]),
    ...[0x18, 0x53, 0x80, 0x67, ...UNKNOWN],
    ...sized([0x16, 0x54, 0xae, 0x6b], sized([0xae], [0xd7, 0x81, 1, ...sized([0x63, 0xa2], HEAD)])),
    ...[0x1f, 0x43, 0xb6, 0x75, ...UNKNOWN, 0xe7, 0x84, 0x01, 0xec, 0x4d, 0x34],
    ...packets.flatMap((data, index) =>
      // The last one is in a group, as it says how long it is.
      index < packets.length - 1
        ? sized([0xa3], [0x81, 0, 0, flags, ...data])
        : sized([0xa0], [...sized([0xa1], [0x81, 0, 0, 0, ...data]), 0x9b, 0x81, 20]),
    ),
  ])

const pagesOf = async (ogg: Blob) => {
  const bytes = new Uint8Array(await ogg.arrayBuffer())
  const view = new DataView(bytes.buffer)
  const pages = []
  for (let at = 0; at < bytes.length;) {
    expect([...bytes.subarray(at, at + 4)]).toEqual(text('OggS'))
    const packets: number[][] = [[]]
    let from = at + 27 + bytes[at + 26]
    for (const length of bytes.subarray(at + 27, from)) {
      packets.at(-1)!.push(...bytes.subarray(from, from + length))
      from += length
      if (length < 255) packets.push([])
    }
    expect(packets.pop()).toEqual([])
    pages.push({ flags: bytes[at + 5], samples: Number(view.getBigUint64(at + 6, true)), packets })
    at = from
  }
  return pages
}

it('puts the packets of a recording in Ogg', async () => {
  const packets = [packet(3), packet(255), packet(600), ...Array.from({ length: 60 }, (_, i) => packet(80, i))]
  const [head, tags, ...sound] = await pagesOf(webmToOgg(recording(packets))!)
  expect(head).toEqual({ flags: 2, samples: 0, packets: [HEAD] })
  expect(tags.packets[0].slice(0, 8)).toEqual(text('OpusTags'))
  expect(sound.flatMap((page) => page.packets)).toEqual(packets)
  expect(sound.map(({ flags, samples }) => [flags, samples])).toEqual([
    [0, 50 * 960],
    [4, 63 * 960],
  ])
})

it('does not guess at what it cannot read', () => {
  for (const bytes of [
    new Uint8Array(),
    new Uint8Array([0, 0, 0]),
    new Uint8Array(text('hello')),
    recording([]),
    // Several packets in a block.
    recording([packet(3), packet(3)], 0x82),
  ])
    expect(webmToOgg(bytes)).toBeNull()
})
