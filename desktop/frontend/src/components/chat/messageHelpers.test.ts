import { clockOptions } from '../../lib/dateLocale'
import { afterEach, beforeEach, describe, expect, it, setSystemTime } from 'bun:test'
import { Calendar, Contact, File, FileImage, FileKey, FileText, Mail } from 'lucide-react'
import {
  bodyContentKey,
  extractAddr,
  fileIconFor,
  formatFileSize,
  formatMessageStamp,
  formatRecipientSummary,
  getShortenedLinkText,
  getVisibleMedia,
  htmlHasRemoteMedia,
  htmlReferencesMedia,
  isImage,
  isVideo,
  mediaFilename,
  imageSource,
  mediaKeyFromSrc,
  mediaSrc,
  messageSearchText,
  normalizeBodySection,
  normalizeBodyText,
  normalizeUrl,
  readerAttachmentImages,
  readerAttachmentVideos,
  parseAddressList,
  parseInlineMessageContent,
  plainBodyLinks,
  plainBodySections,
  standaloneAttachmentImages,
  splitFencedCodeBlocks,
} from './messageHelpers'

const NOW = new Date(2026, 5, 10, 15, 30, 0)
const sec = (d: Date) => Math.floor(d.getTime() / 1000)

beforeEach(() => {
  setSystemTime(NOW)
})

afterEach(() => {
  setSystemTime()
})

describe('messageHelpers file and media helpers', () => {
  it('formats byte sizes across units', () => {
    expect(formatFileSize(0)).toBe('0 KB')
    expect(formatFileSize(Number.NaN)).toBe('0 KB')
    expect(formatFileSize(12)).toBe('12 B')
    expect(formatFileSize(1536)).toBe('2 KB')
    expect(formatFileSize(3.25 * 1024 * 1024)).toBe('3.3 MB')
    expect(formatFileSize(2 * 1024 * 1024 * 1024)).toBe('2 GB')
  })

  it('classifies and resolves media sources', () => {
    expect(isImage({ mime: 'IMAGE/PNG' } as any)).toBe(true)
    expect(isVideo({ mime: 'video/mp4' } as any)).toBe(true)
    expect(isImage({ mime: 'application/pdf' } as any)).toBe(false)
    expect(mediaSrc({ key: 'acct/file.png' } as any)).toBe('/media/acct/file.png')
    expect(mediaSrc({ url: 'https://example.com/file.png' } as any)).toBe('https://example.com/file.png')
  })

  it('detects media already present in html bodies', () => {
    expect(
      htmlReferencesMedia('<img src="/media/account/image.png">', {
        key: 'account/image.png',
        url: null,
      } as any),
    ).toBe(true)
    expect(
      htmlReferencesMedia('<img src="https://example.com/image.jpg?width=600&amp;height=400">', {
        key: null,
        url: 'https://example.com/image.jpg?width=600&height=400',
      } as any),
    ).toBe(true)
    expect(
      htmlReferencesMedia('<img src="https://example.com/other.jpg">', {
        key: null,
        url: 'https://example.com/image.jpg',
      } as any),
    ).toBe(false)
  })

  it('keeps only HTML message image attachments that are not embedded in the body', () => {
    const embedded = { key: 'account/embedded.jpg', mime: 'image/jpeg' } as any
    const attached = { key: 'account/attached.jpg', mime: 'image/jpeg' } as any
    const html = '<p>Message body</p><img src="/media/account/embedded.jpg">'

    expect(standaloneAttachmentImages([embedded], true, html)).toEqual([])
    expect(standaloneAttachmentImages([attached], true, html)).toEqual([attached])
    expect(standaloneAttachmentImages([embedded, attached], true, html)).toEqual([attached])
    expect(standaloneAttachmentImages([embedded], false, html)).toEqual([embedded])
  })

  it('hides remote media until account settings or reveal allow them', () => {
    const message = {
      from_addr: 'news@example.com',
      attachments: [
        { key: 'local.png', mime: 'image/png' },
        { url: 'data:image/png;base64,abc', mime: 'image/png' },
        { url: 'https://example.com/remote.png', mime: 'image/png' },
        { key: 'local.mp4', mime: 'video/mp4' },
        { url: 'https://example.com/remote.mp4', mime: 'video/mp4' },
        { filename: 'doc.pdf', mime: 'application/pdf' },
      ],
    } as any

    const hidden = getVisibleMedia(message, { load_remote_images: false } as any, false, [])
    expect(hidden.attachmentImages).toHaveLength(2)
    expect(hidden.videos).toHaveLength(1)
    expect(hidden.hiddenRemoteCount).toBe(2)
    expect(hidden.files).toHaveLength(1)

    const revealed = getVisibleMedia(message, { load_remote_images: false } as any, true, [])
    expect(revealed.attachmentImages).toHaveLength(3)
    expect(revealed.videos).toHaveLength(2)
    expect(revealed.hiddenRemoteCount).toBe(0)

    const accountAllowed = getVisibleMedia(message, { load_remote_images: true } as any, false, [])
    expect(accountAllowed.attachmentImages).toHaveLength(3)
    expect(accountAllowed.videos).toHaveLength(2)

    // An allowed sender lifts the block for that sender only.
    const senderAllowed = getVisibleMedia(message, { load_remote_images: false } as any, false, ['news@example.com'])
    expect(senderAllowed.attachmentImages).toHaveLength(3)
    expect(senderAllowed.hiddenRemoteCount).toBe(0)
    const otherSender = getVisibleMedia(message, { load_remote_images: false } as any, false, ['someone@else.test'])
    expect(otherSender.hiddenRemoteCount).toBe(2)
  })

  it('spots remote references in an HTML body', () => {
    expect(htmlHasRemoteMedia('<img src="https://tracker.example/pixel.gif">')).toBe(true)
    expect(htmlHasRemoteMedia('<td background="//cdn.example/bg.png">')).toBe(true)
    expect(htmlHasRemoteMedia('<div style="background:url(http://cdn.example/bg.png)">')).toBe(true)
    // A poster is fetched under `img-src`, so it is blocked and needs a reveal.
    expect(htmlHasRemoteMedia('<video poster="https://cdn.example/poster.jpg" src="/media/abc"></video>')).toBe(true)
    expect(htmlHasRemoteMedia('<img src="/media/abc123"><a href="https://example.com">link</a>')).toBe(false)
    expect(htmlHasRemoteMedia(undefined)).toBe(false)
  })
})

describe('messageHelpers text and link helpers', () => {
  it('normalizes and shortens URLs for display', () => {
    expect(normalizeUrl('example.com/path')).toBe('https://example.com/path')
    expect(normalizeUrl('www.example.com')).toBe('https://www.example.com')
    expect(normalizeUrl('mailto:me@example.com')).toBe('mailto:me@example.com')
    expect(getShortenedLinkText('https://www.example.com/a/short/path')).toBe('example.com/a/short/path')
    expect(getShortenedLinkText('https://example.com/this/path/is/definitely/longer/than/twenty-four')).toBe(
      'example.com/this/path/is/definitely…',
    )
    expect(getShortenedLinkText('not a url that is long enough to shorten')).toBe('not a url that is long enough …')
  })

  it('normalizes body text', () => {
    expect(normalizeBodyText('\n- one\n* two\n+ three\n\n\n')).toBe('• one\n• two\n• three')
  })

  it('keys body content by more than its length', () => {
    expect(bodyContentKey('abc')).toBe(bodyContentKey('abc'))
    expect(bodyContentKey('abc')).not.toBe(bodyContentKey('abd'))
  })

  it('splits text at the links it is given', () => {
    const text = 'See [docs](example.com/docs) and https://example.com/raw'
    expect(
      parseInlineMessageContent(text, [
        { start: 4, end: 28, href: 'https://example.com/docs', label: 'docs' },
        { start: 33, end: 56, href: 'https://example.com/raw' },
      ]),
    ).toEqual([
      { type: 'text', content: 'See ' },
      { type: 'link', content: 'https://example.com/docs', label: 'docs' },
      { type: 'text', content: ' and ' },
      { type: 'link', content: 'https://example.com/raw' },
    ])
    expect(parseInlineMessageContent('', [])).toEqual([])
  })

  it('finds bare URLs itself only for a body the core never saw', () => {
    const body = 'Join https://beta.example/join/AbCd1234, ok'
    expect(plainBodyLinks(body, undefined)).toEqual([{ start: 5, end: 39, href: 'https://beta.example/join/AbCd1234' }])
    expect(plainBodyLinks(body, [])).toEqual([])
    expect(plainBodyLinks('[mail](mailto:a@x.example)', undefined)).toEqual([
      { start: 0, end: 26, href: 'mailto:a@x.example', label: 'mail' },
    ])
    expect(plainBodyLinks('[docs](https://x.example/d) and https://x.example/raw', undefined)).toEqual([
      { start: 0, end: 27, href: 'https://x.example/d', label: 'docs' },
      { start: 32, end: 53, href: 'https://x.example/raw' },
    ])
    expect(plainBodyLinks(body, [{ start: 5, end: 39 }])).toEqual([
      { start: 5, end: 39, href: 'https://beta.example/join/AbCd1234' },
    ])
  })

  it('moves links along with the text normalization shifts', () => {
    const text = '\n  - see https://x.example/a\n\n\n\n* and https://x.example/b '
    const links = [
      { start: 9, end: 28, href: 'https://x.example/a' },
      { start: 38, end: 57, href: 'https://x.example/b' },
    ]
    const normalized = normalizeBodySection(text, links)
    expect(normalized.text).toBe('• see https://x.example/a\n\n• and https://x.example/b')
    expect(normalized.links.map((link) => normalized.text.slice(link.start, link.end))).toEqual([
      'https://x.example/a',
      'https://x.example/b',
    ])
    expect(normalizeBodyText(text)).toBe(normalized.text)
  })

  it('moves the links of a long list in linear time', () => {
    const line = '- https://x.example/a\n'
    const text = line.repeat(40_000)
    const links = Array.from({ length: 40_000 }, (_, i) => ({
      start: i * line.length + 2,
      end: i * line.length + 21,
      href: 'https://x.example/a',
    }))
    const started = performance.now()
    const normalized = normalizeBodySection(text, links)
    const blocks = splitFencedCodeBlocks(`${normalized.text}\n\`\`\`\ncode\n\`\`\``, normalized.links)
    expect(performance.now() - started).toBeLessThan(1000)
    expect(normalized.links).toHaveLength(40_000)
    expect(blocks[0].type === 'inline' && blocks[0].parts.filter((part) => part.type === 'link')).toHaveLength(40_000)
  })

  it('splits a body into reply and quote, each with its links', () => {
    const body = 'see https://x.example/a\n> was https://x.example/b'
    const links = [
      { start: 4, end: 23, href: 'https://x.example/a' },
      { start: 30, end: 49, href: 'https://x.example/b' },
    ]
    expect(plainBodySections(body, 24, links)).toEqual({
      reply: { text: 'see https://x.example/a\n', links: [links[0]] },
      quote: {
        text: '> was https://x.example/b',
        links: [{ ...links[1], start: 6, end: 25 }],
      },
    })
  })

  it('splits fenced code blocks while keeping inline links', () => {
    const text = 'before https://example.com\n```\nhttps://code.example\n```\nafter https://example.org'
    const links = [
      { start: 7, end: 26, href: 'https://example.com' },
      { start: 31, end: 51, href: 'https://code.example' },
      { start: 62, end: 81, href: 'https://example.org' },
    ]
    expect(splitFencedCodeBlocks(text, links)).toEqual([
      {
        type: 'inline',
        parts: [
          { type: 'text', content: 'before ' },
          { type: 'link', content: 'https://example.com' },
        ],
      },
      { type: 'code', content: 'https://code.example' },
      {
        type: 'inline',
        parts: [
          { type: 'text', content: 'after ' },
          { type: 'link', content: 'https://example.org' },
        ],
      },
    ])
    expect(
      splitFencedCodeBlocks('```\nunclosed https://x.example', [{ start: 13, end: 30, href: 'https://x.example' }]),
    ).toEqual([
      {
        type: 'inline',
        parts: [
          { type: 'text', content: '```\nunclosed ' },
          { type: 'link', content: 'https://x.example' },
        ],
      },
    ])
  })

  it('extracts address data and searchable message text', () => {
    expect(parseAddressList('"Doe; Jane" <jane@x.com>; bob@y.com')).toEqual([
      {
        name: 'Doe; Jane',
        email: 'jane@x.com',
        original: '"Doe; Jane" <jane@x.com>',
      },
      { name: 'bob@y.com', email: 'bob@y.com', original: 'bob@y.com' },
    ])
    // The core escapes a quote or backslash inside a quoted name.
    expect(parseAddressList('"Jane \\"JJ\\" Smith" <jj@x.com>')[0].name).toBe('Jane "JJ" Smith')
    expect(parseAddressList('"a\\\\b" <ab@x.com>')[0].name).toBe('a\\b')
    expect(extractAddr('Ada Lovelace <ada@example.com>')).toBe('ada@example.com')
    expect(extractAddr('plain@example.com')).toBe('plain@example.com')
    expect(parseAddressList('"Ada Lovelace" <ada@example.com>, bob@example.com')).toEqual([
      {
        name: 'Ada Lovelace',
        email: 'ada@example.com',
        original: '"Ada Lovelace" <ada@example.com>',
      },
      {
        name: 'bob@example.com',
        email: 'bob@example.com',
        original: 'bob@example.com',
      },
    ])
    expect(parseAddressList('Display Name <display@example.com>')).toEqual([
      {
        name: 'Display Name',
        email: 'display@example.com',
        original: 'Display Name <display@example.com>',
      },
    ])
    expect(parseAddressList('Alice <alice@example.com>, Bob Jones <bob@example.com>')).toEqual([
      {
        name: 'Alice',
        email: 'alice@example.com',
        original: 'Alice <alice@example.com>',
      },
      {
        name: 'Bob Jones',
        email: 'bob@example.com',
        original: 'Bob Jones <bob@example.com>',
      },
    ])
    expect(parseAddressList('"Doe, Jane" <jane@example.com>, john@example.com')).toEqual([
      {
        name: 'Doe, Jane',
        email: 'jane@example.com',
        original: '"Doe, Jane" <jane@example.com>',
      },
      {
        name: 'john@example.com',
        email: 'john@example.com',
        original: 'john@example.com',
      },
    ])
    expect(parseAddressList("O'Brien <obrien@example.com>, Pat <pat@example.com>")).toHaveLength(2)
    expect(
      messageSearchText({
        subject: 'Hello',
        from_name: 'Ada',
        from_addr: 'ada@example.com',
        body: 'World',
      } as any),
    ).toBe('hello\nada\nada@example.com\nworld')
  })
})

describe('messageHelpers timestamp helpers', () => {
  it('formats bubble stamps with Gmail-style dates', () => {
    expect(formatMessageStamp(0, false)).toBe('')
    expect(formatMessageStamp(sec(new Date(2026, 5, 10, 9, 5)), false)).toBe(
      new Date(2026, 5, 10, 9, 5).toLocaleTimeString([], clockOptions()),
    )
    expect(formatMessageStamp(sec(new Date(2026, 5, 9, 9, 0)), false)).toMatch(/Jun 9/)
    expect(formatMessageStamp(sec(new Date(2025, 11, 31, 9, 0)), false)).toMatch(/2025/)
  })
})

describe('messageHelpers recipient summary', () => {
  it('summarizes To and Cc the way an outgoing bubble header shows them', () => {
    // The reply: named recipients, To plus Cc, in order.
    expect(
      formatRecipientSummary('"nonbili/meron" <reply+abc@reply.github.com>', '"Comment" <comment@noreply.github.com>'),
    ).toBe('nonbili/meron, Comment')
    // The forward: empty display name falls back to the address local part.
    expect(formatRecipientSummary('"" <alex.smith@example.com>', undefined)).toBe('alex.smith')
    expect(formatRecipientSummary('ada@example.com, "Ada" <ada@example.com>')).toBe('ada')
    expect(formatRecipientSummary('Alice <alice@example.com>, Bob Jones <bob@example.com>')).toBe('Alice, Bob Jones')
    expect(formatRecipientSummary('', null)).toBe('')
  })
})

describe('readerAttachmentImages', () => {
  const attachments = [
    { key: 'inline.png', mime: 'image/png', filename: 'inline.png' },
    {
      url: 'data:image/png;base64,abc',
      mime: 'image/png',
      filename: 'pasted.png',
    },
    {
      url: 'https://tracking.example/pixel.png',
      mime: 'image/png',
      filename: 'pixel.png',
    },
    { key: 'doc.pdf', mime: 'application/pdf', filename: 'doc.pdf' },
  ] as any[]

  it('holds remote images back while remote content is blocked', () => {
    // They render outside the iframe, so the body's CSP does not cover them.
    expect(readerAttachmentImages(attachments, undefined, false).map((a) => a.filename)).toEqual([
      'inline.png',
      'pasted.png',
    ])
  })

  it('shows them once remote content is allowed', () => {
    expect(readerAttachmentImages(attachments, undefined, true).map((a) => a.filename)).toEqual([
      'inline.png',
      'pasted.png',
      'pixel.png',
    ])
  })

  it('skips images the body already renders', () => {
    const html = '<img src="/media/inline.png">'
    expect(readerAttachmentImages(attachments, html, true).map((a) => a.filename)).toEqual(['pasted.png', 'pixel.png'])
  })
})

describe('readerAttachmentVideos', () => {
  const attachments = [
    { key: 'clip.mp4', mime: 'video/mp4', filename: 'clip.mp4' },
    {
      url: 'https://cdn.example/remote.mp4?a=1&b=2',
      mime: 'video/mp4',
      filename: 'remote.mp4',
    },
    { key: 'image.png', mime: 'image/png', filename: 'image.png' },
    { mime: 'video/mp4', filename: 'missing.mp4' },
  ] as any[]

  it('gates remote videos while allowing cached clips', () => {
    expect(readerAttachmentVideos(attachments, undefined, false).map((a) => a.filename)).toEqual(['clip.mp4'])
    expect(readerAttachmentVideos(attachments, undefined, true).map((a) => a.filename)).toEqual([
      'clip.mp4',
      'remote.mp4',
    ])
  })

  it('avoids duplicating videos already in the HTML', () => {
    const html = '<video src="https://cdn.example/remote.mp4?a=1&amp;b=2"></video>'
    expect(readerAttachmentVideos(attachments, html, true).map((a) => a.filename)).toEqual(['clip.mp4'])
  })
})

describe('fileIconFor', () => {
  it('names invites, contact cards, forwarded mail and signatures by extension', () => {
    expect(fileIconFor('invite.ics', '')).toBe(Calendar)
    expect(fileIconFor('Dana Evans.vcf', '')).toBe(Contact)
    expect(fileIconFor('Fwd.eml', '')).toBe(Mail)
    expect(fileIconFor('smime.p7s', '')).toBe(FileKey)
    expect(fileIconFor('IMG_0001.HEIC', '')).toBe(FileImage)
  })

  it('checks specific text types before the text/ catch-all', () => {
    expect(fileIconFor('invite', 'text/calendar; method=REQUEST')).toBe(Calendar)
    expect(fileIconFor('card', 'text/x-vcard')).toBe(Contact)
    expect(fileIconFor('notes', 'text/plain')).toBe(FileText)
    expect(fileIconFor('forwarded', 'message/rfc822')).toBe(Mail)
  })

  it('falls back to a generic file, and ignores a name with no extension', () => {
    expect(fileIconFor('mystery.bin', 'application/octet-stream')).toBe(File)
    expect(fileIconFor('ics', 'application/octet-stream')).toBe(File)
  })

  it('uses the MIME type when the filename is missing', () => {
    expect(fileIconFor(undefined, 'image/png')).toBe(FileImage)
  })
})

describe('imageSource', () => {
  it('keeps malformed percent escapes usable and sanitizes decoded separators', () => {
    expect(imageSource('https://example.com/100%.png')?.filename).toBe('100%.png')
    expect(imageSource('https://example.com/caf%E9.jpg')?.filename).toBe('caf%E9.jpg')
    expect(imageSource('https://example.com/https%3A%2F%2Fhost%2Fa.jpeg')?.filename).toBe('https___host_a.jpeg')
    expect(imageSource('file:///private/a.png')).toBeNull()
  })
})

describe('mediaKeyFromSrc', () => {
  it('reads the key from a relative or same-origin media src', () => {
    expect(mediaKeyFromSrc('/media/a%20b/0.png')).toBe('a b/0.png')
    expect(mediaKeyFromSrc(`${window.location.origin}/media/msg/1.jpg`)).toBe('msg/1.jpg')
  })

  it('ignores remote and other sources', () => {
    expect(mediaKeyFromSrc('https://example.com/media/x.png')).toBeNull()
    expect(mediaKeyFromSrc(`${window.location.origin}/other/x.png`)).toBeNull()
    expect(mediaKeyFromSrc('data:image/png;base64,AAAA')).toBeNull()
    expect(mediaKeyFromSrc('not a url')).toBeNull()
  })
})

describe('mediaFilename', () => {
  it("prefers the attachment's name, else the key's file name", () => {
    const attachments = [{ filename: 'photo.png', mime: 'image/png', size: 1, key: 'msg/0.png' }]
    expect(mediaFilename('msg/0.png', attachments)).toBe('photo.png')
    expect(mediaFilename('msg/1.jpg', attachments)).toBe('1.jpg')
  })
})
