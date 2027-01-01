/** Telegram's are at most 64 KB packed, and a few hundred unpacked. */
export const LARGEST_DRAWING = 8 * 1024 * 1024

async function read(stream: ReadableStream<Uint8Array>): Promise<Uint8Array<ArrayBuffer>> {
  const parts: Uint8Array[] = []
  let size = 0
  const reader = stream.getReader()
  for (let part = await reader.read(); !part.done; part = await reader.read()) {
    size += part.value.length
    if (size > LARGEST_DRAWING) {
      void reader.cancel().catch(() => {})
      throw new Error('The sticker is too large')
    }
    parts.push(part.value)
  }
  const whole = new Uint8Array(size)
  let at = 0
  for (const part of parts) {
    whole.set(part, at)
    at += part.length
  }
  return whole
}

/** The Lottie drawing in a sticker's file, which Telegram packs with gzip. */
export async function readDrawing(file: Blob): Promise<object> {
  const start = new Uint8Array(await file.slice(0, 2).arrayBuffer())
  const packed = start[0] === 0x1f && start[1] === 0x8b
  const stream = packed ? file.stream().pipeThrough(new DecompressionStream('gzip')) : file.stream()
  const drawing = JSON.parse(new TextDecoder().decode(await read(stream)))
  if (!isSelfContained(drawing)) throw new Error('The sticker needs other files')
  return drawing
}

/**
 * Whether a drawing is all lines and shapes, as Telegram's are. Lottie's can
 * name pictures, sounds and fonts to be fetched from anywhere, which would tell
 * the sender when it is looked at.
 */
function isSelfContained(drawing: any): boolean {
  if (!Array.isArray(drawing?.layers)) return false
  const assets = drawing.assets ?? []
  return !drawing.fonts && !drawing.chars && Array.isArray(assets) && assets.every((one) => Array.isArray(one?.layers))
}
