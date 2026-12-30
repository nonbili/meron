const SEGMENT = 0x18538067
const TRACKS = 0x1654ae6b
const TRACK = 0xae
const CODEC_PRIVATE = 0x63a2
const CLUSTER = 0x1f43b675
const BLOCK_GROUP = 0xa0
const BLOCK = 0xa1
const SIMPLE_BLOCK = 0xa3
const HOLDERS = [SEGMENT, TRACKS, TRACK, CLUSTER, BLOCK_GROUP]

type Bytes = Uint8Array<ArrayBuffer>

/** The number at `at` that says its own length, as EBML has them: an id with the
 *  marker of that length, a size without. */
function readNumber(bytes: Bytes, at: number, marked: boolean) {
  const length = at < bytes.length ? Math.clz32(bytes[at]) - 23 : 9
  if (length > 8 || at + length > bytes.length) return null
  let value = marked ? bytes[at] : bytes[at] & (0xff >> length)
  for (let i = 1; i < length; i++) value = value * 256 + bytes[at + i]
  return { value, length }
}

/** The Opus header and packets of a WebM recording, which has one track. */
function readWebm(bytes: Bytes) {
  let head: Bytes | null = null
  const packets: Bytes[] = []
  let at = 0
  while (at < bytes.length) {
    const id = readNumber(bytes, at, true)
    const size = id && readNumber(bytes, at + id.length, false)
    if (!id || !size) break
    at += id.length + size.length
    // What these hold comes next. Not all of them say how long they are.
    if (HOLDERS.includes(id.value)) continue
    const end = at + size.value
    if (end > bytes.length) break
    if (id.value === CODEC_PRIVATE) head = bytes.subarray(at, end)
    if (id.value === BLOCK || id.value === SIMPLE_BLOCK) {
      const track = readNumber(bytes, at, false)
      // After its track are two bytes of time and one of flags.
      const start = at + (track?.length ?? 0) + 3
      if (!track || start >= end) return null
      // Several packets in one, which recorders don't write.
      if (bytes[start - 1] & 0x06) return null
      packets.push(bytes.subarray(start, end))
    }
    at = end
  }
  if (!head || new TextDecoder().decode(head.subarray(0, 8)) !== 'OpusHead' || !packets.length) return null
  return { head, packets }
}

/** How long a packet lasts, in samples at 48 kHz (RFC 6716, section 3.1). */
function samplesOf(packet: Bytes) {
  const config = packet[0] >> 3
  const frame =
    config < 12 ? [480, 960, 1920, 2880][config & 3] : config < 16 ? [480, 960][config & 1] : 120 << (config & 3)
  const frames = [1, 2, 2, (packet[1] ?? 0) & 0x3f][packet[0] & 3]
  return frame * frames
}

const CRC = Uint32Array.from({ length: 256 }, (_, index) => {
  let crc = index << 24
  for (let bit = 0; bit < 8; bit++) crc = (crc << 1) ^ (crc < 0 ? 0x04c11db7 : 0)
  return crc
})

const FIRST = 2
const LAST = 4

function oggPage(
  packets: Bytes[],
  { flags, samples, serial, index }: Record<'flags' | 'samples' | 'serial' | 'index', number>,
) {
  const lacing = packets.flatMap(({ length }) => [...Array<number>(Math.floor(length / 255)).fill(255), length % 255])
  const page = new Uint8Array(27 + lacing.length + packets.reduce((sum, { length }) => sum + length, 0))
  const view = new DataView(page.buffer)
  page.set(new TextEncoder().encode('OggS'))
  page[5] = flags
  view.setBigUint64(6, BigInt(samples), true)
  view.setUint32(14, serial, true)
  view.setUint32(18, index, true)
  page[26] = lacing.length
  page.set(lacing, 27)
  let at = 27 + lacing.length
  for (const packet of packets) {
    page.set(packet, at)
    at += packet.length
  }
  let crc = 0
  for (const byte of page) crc = (crc << 8) ^ CRC[(crc >>> 24) ^ byte]
  view.setUint32(22, crc, true)
  return page
}

/** What is in a page: about a second, and no more than one has room for. */
const PAGE_PACKETS = 50
const PAGE_LACING = 255

/** Puts the sound of a WebM recording in Ogg, as voice messages are everywhere:
 *  not all apps play WebM, and WebKitGTK's go by the clock of the computer, so
 *  that players take them for hours long. Null when it can't be read. */
export function webmToOgg(webm: Bytes): Blob | null {
  const read = readWebm(webm)
  if (!read) return null
  const serial = crypto.getRandomValues(new Uint32Array(1))[0]
  const vendor = new TextEncoder().encode('Meron')
  // The vendor's length and name, then no comments.
  const tags = new Uint8Array([...new TextEncoder().encode('OpusTags'), vendor.length, 0, 0, 0, ...vendor, 0, 0, 0, 0])
  const pages = [
    oggPage([read.head], { flags: FIRST, samples: 0, serial, index: 0 }),
    oggPage([tags], { flags: 0, samples: 0, serial, index: 1 }),
  ]
  let held: Bytes[] = []
  let lacing = 0
  let samples = 0
  const flush = (flags: number) => {
    pages.push(oggPage(held, { flags, samples, serial, index: pages.length }))
    held = []
    lacing = 0
  }
  for (const packet of read.packets) {
    const needed = Math.floor(packet.length / 255) + 1
    if (held.length === PAGE_PACKETS || lacing + needed > PAGE_LACING) flush(0)
    held.push(packet)
    lacing += needed
    samples += samplesOf(packet)
  }
  flush(LAST)
  return new Blob(pages, { type: 'audio/ogg' })
}
