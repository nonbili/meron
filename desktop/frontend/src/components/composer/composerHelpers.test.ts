import { expect, it } from 'bun:test'
import { mediaKeyOf, prepareInlineImages } from './composerHelpers'

it('reads the media key of an image source, and none from a malformed one', () => {
  expect(mediaKeyOf('/media/outgoing/a%20b.png')).toBe('outgoing/a b.png')
  expect(mediaKeyOf('/media/acct/%E0%A4%A.png')).toBeNull()
  expect(mediaKeyOf('/media/../meron.db')).toBeNull()
  expect(mediaKeyOf('https://example.com/media/a.png')).toBeNull()
})

it('leaves the type of a quoted image it cannot name to the file', async () => {
  const { attachments } = await prepareInlineImages(
    '<p><img src="/media/acct/photo.jxl"><img src="/media/acct/b.bmp"></p>',
    [],
  )
  expect(attachments.map((a) => a.mime)).toEqual(['', 'image/bmp'])
})
