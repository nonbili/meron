// Serves "remote" pictures for messages to load once remote content is shown:
// /<width>x<height>.png is a solid PNG of that size.
import http from 'node:http'
import type { AddressInfo } from 'node:net'
import zlib from 'node:zlib'
import { onCleanup } from './cleanup'

export async function startImageServer(): Promise<string> {
  const server = http.createServer((request, response) => {
    const size = /^\/(\d{1,4})x(\d{1,4})\.png(?:\?|$)/.exec(request.url ?? '')
    if (!size) {
      response.writeHead(404).end()
      return
    }
    response.writeHead(200, { 'Content-Type': 'image/png', 'Cache-Control': 'no-store' })
    response.end(solidPng(Number(size[1]), Number(size[2])))
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  onCleanup(
    () => new Promise<void>((resolve) => server.close(() => resolve())),
    () => {
      server.closeAllConnections()
      server.close()
    },
  )
  return `http://127.0.0.1:${(server.address() as AddressInfo).port}`
}

export function solidPng(width: number, height: number): Buffer {
  const chunk = (type: string, data: Buffer) => {
    const body = Buffer.concat([Buffer.from(type, 'ascii'), data])
    const length = Buffer.alloc(4)
    length.writeUInt32BE(data.length)
    const crc = Buffer.alloc(4)
    crc.writeUInt32BE(zlib.crc32(body))
    return Buffer.concat([length, body, crc])
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header[8] = 8 // bit depth
  header[9] = 2 // truecolor RGB
  // Each row: filter byte 0, then RGB pixels.
  const row = Buffer.alloc(1 + width * 3)
  for (let x = 0; x < width; x++) row.set([70, 130, 180], 1 + x * 3)
  const pixels = Buffer.concat(Array.from({ length: height }, () => row))
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', header),
    chunk('IDAT', zlib.deflateSync(pixels)),
    chunk('IEND', Buffer.alloc(0)),
  ])
}
