import { testAccount } from '../test/account'
import { describe, expect, it } from 'bun:test'
import { getSchema } from '@tiptap/core'
import { StarterKit } from '@tiptap/starter-kit'
import type { Account } from '../types'
import { ResizableImage } from '../components/composer/composerImage'
import {
  APP_SIGNATURE_KEY,
  LEGACY_SIGNATURE_ID,
  accountSignaturePayload,
  accountSignatures,
  bodyWithSignature,
  bodyWithSwappedSignature,
  isBlankSignature,
  resolveSignature,
  savedSignatureHtml,
  signatureSwitch,
  switchedSignature,
  quickReplyDraftSignature,
  quickReplyDraftSignatureAmong,
  reopenedSignatureTracking,
  reopenedSignatureTrackingAmong,
  selectedSignatureOption,
  signatureForms,
  signatureOptions,
  trailingSignatureTracking,
  textWithoutTrailingSignature,
  textWithTrailingSignature,
  unsupportedSignatureMarkup,
  withConvertedRestoreAnchor,
  withRestoreAnchor,
} from './signature'

const account = (overrides: Partial<Account> = {}): Account =>
  testAccount({
    id: 'acc',
    email: 'me@example.com',
    display_name: 'Me',
    provider: 'custom',
    auth_type: 'password',
    imap_host: 'imap.example.com',
    imap_port: 993,
    smtp_host: 'smtp.example.com',
    smtp_port: 465,
    tls: true,
    ...overrides,
  })

describe('isBlankSignature', () => {
  it('treats empty markup as blank', () => {
    expect(isBlankSignature('')).toBe(true)
    expect(isBlankSignature('<p></p>')).toBe(true)
    expect(isBlankSignature('<p>&nbsp;</p>')).toBe(true)
  })

  it('keeps text and images', () => {
    expect(isBlankSignature('<p>Ping</p>')).toBe(false)
    expect(isBlankSignature('<p><img src="/media/logo.png"></p>')).toBe(false)
  })
})

describe('resolveSignature', () => {
  it('falls back to the app-wide signature when the account has no override', () => {
    expect(resolveSignature(account(), '<p>App</p>')).toBe('<p>App</p>')
  })

  it('honours the account override', () => {
    expect(resolveSignature(account({ signature: { mode: 'custom', html: '<p>Mine</p>' } }), '<p>App</p>')).toBe(
      '<p>Mine</p>',
    )
    expect(resolveSignature(account({ signature: { mode: 'none', html: '<p>Mine</p>' } }), '<p>App</p>')).toBe('')
    expect(resolveSignature(account({ signature: { mode: 'global', html: '<p>Mine</p>' } }), '<p>App</p>')).toBe(
      '<p>App</p>',
    )
  })

  it('resolves a blank signature to nothing', () => {
    expect(resolveSignature(account(), '<p></p>')).toBe('')
    expect(resolveSignature(undefined, '')).toBe('')
  })
})

describe('bodyWithSignature', () => {
  const rich = { rich: true, html: '', text: '' }
  const plain = { rich: false, html: '', text: '' }

  const sig = (html: string, text: string) => ({ html, text })

  it('leaves the body alone without a signature', () => {
    expect(bodyWithSignature(rich, sig('', ''))).toEqual(rich)
  })

  it('appends to a blank rich body with a line to type on', () => {
    expect(bodyWithSignature(rich, sig('<p>Ping</p>', 'Ping')).html).toBe('<p></p><p>Ping</p>')
  })

  it('puts the signature above a forwarded quote', () => {
    const quoted = { rich: true, html: '<blockquote>old</blockquote>', text: '' }
    expect(bodyWithSignature(quoted, sig('<p>Ping</p>', 'Ping'), 'aboveQuote').html).toBe(
      '<p></p><p>Ping</p><blockquote>old</blockquote>',
    )
  })

  it('keeps carried-over text above the signature', () => {
    const typed = { rich: true, html: '<p>typed</p>', text: '' }
    expect(bodyWithSignature(typed, sig('<p>Ping</p>', 'Ping')).html).toBe('<p>typed</p><p></p><p>Ping</p>')
  })

  it('uses the plaintext form for a plaintext draft', () => {
    expect(bodyWithSignature(plain, sig('<p>Ping</p><p>Pong</p>', 'Ping\n\nPong')).text).toBe('\n\nPing\n\nPong')
    expect(bodyWithSignature({ ...plain, text: 'typed' }, sig('<p>Ping</p>', 'Ping')).text).toBe('typed\n\nPing')
    expect(bodyWithSignature({ ...plain, text: '> quoted' }, sig('<p>Ping</p>', 'Ping'), 'aboveQuote').text).toBe(
      '\n\nPing\n\n> quoted',
    )
  })
})

describe('bodyWithSwappedSignature', () => {
  const sig = (html: string, text: string) => ({ html, text })
  const mine = sig('<p>Mine</p>', 'Mine')
  const theirs = sig('<p>Theirs</p>', 'Theirs')
  const none = sig('', '')
  const below = (s: { html: string; text: string }) => ({ ...s, placement: 'belowText' as const })
  const above = (s: { html: string; text: string }) => ({ ...s, placement: 'aboveQuote' as const })

  it('replaces the signature the draft was seeded with', () => {
    const body = { rich: true, html: '<p>typed</p><p></p><p>Mine</p>', text: '' }
    const out = bodyWithSwappedSignature(body, below(mine), theirs)

    expect(out.body.html).toBe('<p>typed</p><p></p><p>Theirs</p>')
    expect(out.tracking).toEqual(below(theirs))
  })

  it('adds one to a draft the app left without a signature', () => {
    const body = { rich: true, html: '<p>typed</p>', text: '' }
    const out = bodyWithSwappedSignature(body, null, theirs)

    expect(out.body.html).toBe('<p>typed</p><p></p><p>Theirs</p>')
    expect(out.tracking).toEqual(below(theirs))
  })

  it('never touches a body it did not compose', () => {
    // A reopened draft already ends in whatever signature it was written with:
    // appending here is how a message ends up with two.
    const body = { rich: true, html: '<p>hello</p><p>Mine</p>', text: '' }
    const out = bodyWithSwappedSignature(body, undefined, theirs)

    expect(out.body).toEqual(body)
    expect(out.tracking).toBeUndefined()
  })

  it('stops tracking a signature the user has edited, and leaves it alone', () => {
    const body = { rich: true, html: '<p>typed</p><p></p><p>Mine, edited</p>', text: '' }
    const out = bodyWithSwappedSignature(body, below(mine), theirs)

    expect(out.body).toEqual(body)
    expect(out.tracking).toBeUndefined()
  })

  it('removes the signature and the blank line it came with', () => {
    const body = { rich: true, html: '<p>typed</p><p></p><p>Mine</p>', text: '' }
    const out = bodyWithSwappedSignature(body, below(mine), none)

    expect(out.body.html).toBe('<p>typed</p>')
    // Not simply "none": the placement survives, so the next account's
    // signature goes back where this one was.
    expect(out.tracking).toEqual({ html: '', text: '', placement: 'belowText' })
  })

  it('does not accumulate blank paragraphs across a round trip', () => {
    const start = { rich: true, html: '<p>typed</p>', text: '' }
    const added = bodyWithSwappedSignature(start, null, mine)
    const removed = bodyWithSwappedSignature(added.body, added.tracking, none)
    const readded = bodyWithSwappedSignature(removed.body, removed.tracking, theirs)

    expect(added.body.html).toBe('<p>typed</p><p></p><p>Mine</p>')
    expect(removed.body.html).toBe('<p>typed</p>')
    expect(readded.body.html).toBe('<p>typed</p><p></p><p>Theirs</p>')
  })

  it('appends without reformatting whitespace the user left in the body', () => {
    const body = { rich: false, html: '', text: '  indented start\n\nand a trailing space \n' }
    const out = bodyWithSwappedSignature(body, null, mine)

    expect(out.body.text).toBe('  indented start\n\nand a trailing space \n\nMine')
  })

  it('swaps the plaintext form for a plaintext draft', () => {
    const body = { rich: false, html: '', text: 'typed\n\nMine' }
    expect(bodyWithSwappedSignature(body, below(mine), theirs).body.text).toBe('typed\n\nTheirs')
    expect(bodyWithSwappedSignature(body, below(mine), none).body.text).toBe('typed')
  })

  it('leaves a plaintext signature that has been written into alone', () => {
    const body = { rich: false, html: '', text: 'typed\n\nMine, but edited' }
    expect(bodyWithSwappedSignature(body, below(mine), theirs).body).toEqual(body)
  })

  it('remembers where a signature belongs even when the account had none', () => {
    // A forward opened under an account with no signature: the quote is the
    // whole body, and the mark remembers that a signature goes above it.
    const forwarded = { rich: false, html: '', text: '\n\n> Forwarded message' }
    const out = bodyWithSwappedSignature(forwarded, { html: '', text: '', placement: 'aboveQuote' }, mine)

    expect(out.body.text).toBe('\n\nMine\n\n> Forwarded message')
    expect(out.tracking).toEqual(above(mine))
  })

  it('refuses to rewrite anything when the body holds a second identical block', () => {
    // The user pasted their signature into the message as well. Which copy is
    // ours is a guess, and guessing wrong rewrites their words — so neither is
    // touched, and the draft stops being managed.
    const body = { rich: false, html: '', text: 'Mine\n\nis how I sign off\n\nMine\n\nPS. one more thing' }
    const out = bodyWithSwappedSignature(body, below(mine), theirs)

    expect(out.body).toEqual(body)
    expect(out.tracking).toBeUndefined()
  })

  it('still swaps an ambiguous body when its own copy is untouched at the edge', () => {
    // Same duplication, but ours is still the last block, exactly where it was
    // inserted: that is unambiguous enough to swap.
    const body = { rich: false, html: '', text: 'Mine\n\nis how I sign off\n\nMine' }
    const out = bodyWithSwappedSignature(body, below(mine), theirs)

    expect(out.body.text).toBe('Mine\n\nis how I sign off\n\nTheirs')
  })

  it('does not reach inside the user’s own blocks to swap nested markup', () => {
    // The signature's markup also appears inside a quote the user is replying
    // to. That copy is their content, not ours, and must survive untouched.
    const body = {
      rich: true,
      html: '<blockquote><p>Mine</p></blockquote><p></p><p>Mine</p>',
      text: '',
    }
    const out = bodyWithSwappedSignature(body, below(mine), theirs)

    expect(out.body.html).toBe('<blockquote><p>Mine</p></blockquote><p></p><p>Theirs</p>')
  })

  it('leaves a signature alone when only a nested copy of it remains', () => {
    // The real one was deleted; what is left looks identical but belongs to the
    // quote around it, so nothing is rewritten.
    const body = { rich: true, html: '<blockquote><p>Mine</p></blockquote>', text: '' }
    const out = bodyWithSwappedSignature(body, below(mine), theirs)

    expect(out.body).toEqual(body)
    expect(out.tracking).toBeUndefined()
  })

  it('does not rewrite a container-wrapped rich fragment', () => {
    const wrapped = { html: '<div><p>Mine</p></div>', text: 'Mine' }
    const body = { rich: true, html: '<div><p>Mine</p></div>', text: '' }
    const out = bodyWithSwappedSignature(body, below(wrapped), theirs)

    expect(out.body).toEqual(body)
    expect(out.tracking).toBeUndefined()
  })

  it('swaps a multi-block signature as a unit', () => {
    const twoBlocks = { html: '<p>Mine</p><p>Team</p>', text: 'Mine\nTeam' }
    const body = { rich: true, html: '<p>typed</p><p></p><p>Mine</p><p>Team</p>', text: '' }
    const out = bodyWithSwappedSignature(body, { ...twoBlocks, placement: 'belowText' }, theirs)

    expect(out.body.html).toBe('<p>typed</p><p></p><p>Theirs</p>')
  })

  it('swaps the copy it inserted, not an identical one in the quote', () => {
    // Forward of a message that ends in the same signature: ours is the one
    // above the quote, and the quoted copy must survive untouched.
    const body = { rich: false, html: '', text: '\n\nMine\n\n> Forwarded\n> Mine' }
    const out = bodyWithSwappedSignature(body, above(mine), theirs)

    expect(out.body.text).toBe('\n\nTheirs\n\n> Forwarded\n> Mine')
  })

  it('swaps the last copy when the signature sits below the text', () => {
    const body = { rich: false, html: '', text: 'Mine\n\nis what I always write\n\nMine' }
    const out = bodyWithSwappedSignature(body, below(mine), theirs)

    expect(out.body.text).toBe('Mine\n\nis what I always write\n\nTheirs')
  })

  it('closes only the seam it cut, leaving other blank lines alone', () => {
    const body = { rich: false, html: '', text: 'one\n\n\n\ntwo\n\nMine\n\n> quoted\n\n\n> lines' }
    const out = bodyWithSwappedSignature(body, below(mine), none)

    expect(out.body.text).toBe('one\n\n\n\ntwo\n\n> quoted\n\n\n> lines')
  })

  it('keeps the blank line above a quote when the signature goes', () => {
    const body = { rich: false, html: '', text: '\n\nMine\n\n> quoted' }
    expect(bodyWithSwappedSignature(body, above(mine), none).body.text).toBe('\n\n> quoted')
  })
})

describe('accountSignaturePayload', () => {
  const en = { id: 'en', name: 'English', html: '<p>Ping</p>' }
  const es = { id: 'es', name: 'Español', html: '<p>Ping (ES)</p>' }

  it('sends the whole list, with html mirroring the default', () => {
    expect(accountSignaturePayload({ mode: 'custom', signatures: [en, es], defaultId: 'es' })).toEqual({
      mode: 'custom',
      html: '<p>Ping (ES)</p>',
      signatures: [en, es],
      defaultId: 'es',
    })
  })

  it('keeps the signatures when the account starts without one', () => {
    expect(accountSignaturePayload({ mode: 'none', signatures: [en], defaultId: 'en' })).toEqual({
      mode: 'none',
      html: '<p>Ping</p>',
      signatures: [en],
      defaultId: 'en',
    })
  })

  it('drops a default that is no longer in the list', () => {
    expect(accountSignaturePayload({ mode: 'global', signatures: [], defaultId: 'en' })).toEqual({
      mode: 'global',
      html: '',
      signatures: [],
    })
  })
})

describe('accountSignatures', () => {
  it('reads a single signature saved by an older build as a list of one', () => {
    expect(accountSignatures({ mode: 'custom', html: '<p>Mine</p>' })).toEqual({
      signatures: [{ id: LEGACY_SIGNATURE_ID, name: '', html: '<p>Mine</p>' }],
      defaultId: LEGACY_SIGNATURE_ID,
    })
    // Still the default while the account opted out, so the `html` copy that
    // single-signature builds read keeps its text.
    expect(accountSignatures({ mode: 'none', html: '<p>Mine</p>' })).toEqual({
      signatures: [{ id: LEGACY_SIGNATURE_ID, name: '', html: '<p>Mine</p>' }],
      defaultId: LEGACY_SIGNATURE_ID,
    })
    expect(accountSignatures({ mode: 'global', html: '' })).toEqual({ signatures: [] })
    expect(accountSignatures(null)).toEqual({ signatures: [] })
  })
})

describe('signatureOptions', () => {
  const en = { id: 'en', name: 'English', html: '<p>Ping</p>' }
  const es = { id: 'es', name: '', html: '<p>Ping (ES)</p>' }
  const blank = { id: 'blank', name: 'Blank', html: '<p></p>' }

  it("offers the account's own signatures, and the app's while it follows that", () => {
    const options = signatureOptions(
      account({ signature: { mode: 'global', html: '', signatures: [en, blank, es] } }),
      '<p>App</p>',
    )
    expect(options).toEqual([
      { key: 'own:en', name: 'English', index: 0, html: '<p>Ping</p>' },
      { key: 'own:es', name: '', index: 2, html: '<p>Ping (ES)</p>' },
      { key: APP_SIGNATURE_KEY, name: '', index: -1, html: '<p>App</p>' },
    ])
    const custom = account({ signature: { mode: 'custom', html: '<p>Ping</p>', signatures: [en], defaultId: 'en' } })
    expect(signatureOptions(custom, '<p>App</p>').map((option) => option.key)).toEqual(['own:en'])
    expect(signatureOptions(account(), '')).toEqual([])
  })

  // The settings API takes any id: one named "app" is still the account's own.
  it('keeps a signature with the id "app" apart from the app-wide one', () => {
    const own = { id: 'app', name: 'Mine', html: '<p>Mine</p>' }
    const options = signatureOptions(
      account({ signature: { mode: 'global', html: '', signatures: [own] } }),
      '<p>App</p>',
    )
    expect(new Set(options.map((option) => option.key)).size).toBe(2)
    expect(options.find((option) => option.key === APP_SIGNATURE_KEY)?.html).toBe('<p>App</p>')
  })

  it('finds the option a draft carries by what it inserted', () => {
    const options = signatureOptions(account({ signature: { mode: 'none', html: '', signatures: [en, es] } }), '')
    expect(selectedSignatureOption(options, { ...signatureForms(es.html), placement: 'belowText' })?.key).toBe('own:es')
    expect(selectedSignatureOption(options, { html: '', text: '', placement: 'belowText' })).toBeNull()
  })
})

describe('resolveSignature with several signatures', () => {
  it('starts with the default one', () => {
    const signature = {
      mode: 'custom' as const,
      html: '<p>stale</p>',
      signatures: [
        { id: 'en', name: 'English', html: '<p>Ping</p>' },
        { id: 'es', name: 'Español', html: '<p>Ping (ES)</p>' },
      ],
      defaultId: 'es',
    }
    expect(resolveSignature(account({ signature }), '<p>App</p>')).toBe('<p>Ping (ES)</p>')
    expect(resolveSignature(account({ signature: { ...signature, mode: 'none' } }), '<p>App</p>')).toBe('')
  })
})

describe('signatures among several', () => {
  const en = signatureForms('<p>Me</p><p>Phone 123</p>')
  const es = signatureForms('<p>Yo</p><p>Teléfono 123</p>')
  const plain = (text: string) => ({ rich: false, html: '', text })

  // As the core writes it for an assistant's draft: the same bodies are in its
  // mcp_mail tests.
  it('knows the signature of a draft written over MCP', () => {
    const signature = signatureForms('<p>Ada</p><p>Room 4</p>')
    const rich = { rich: true, html: '<p>Hello</p><p></p><p>Ada</p><p>Room 4</p>', text: '' }
    const text = { rich: false, html: '', text: 'Hello\n\nAda\nRoom 4' }
    for (const body of [rich, text]) {
      expect(reopenedSignatureTrackingAmong(body, [signature])).toEqual({ ...signature, placement: 'belowText' })
    }
  })

  it("tracks a reopened draft ending in any of the account's signatures", () => {
    expect(reopenedSignatureTrackingAmong(plain('Hola\n\nYo\nTeléfono 123'), [en, es])).toEqual({
      ...es,
      placement: 'belowText',
    })
    expect(reopenedSignatureTrackingAmong(plain('Hola'), [en, es])).toEqual({
      html: '',
      text: '',
      placement: 'belowText',
      optedOut: true,
    })
    // An edited copy of any of them leaves the draft alone.
    expect(reopenedSignatureTrackingAmong(plain('Hola\n\nYo\nTeléfono 456'), [en, es])).toBeUndefined()
  })

  it('takes whichever one a quick reply draft ends in off, and says which', () => {
    expect(quickReplyDraftSignatureAmong('Hola\n\nYo\nTeléfono 123', [en, es])).toEqual({
      text: 'Hola',
      state: 'on',
      index: 1,
    })
    expect(quickReplyDraftSignatureAmong('Hola', [en, es])).toEqual({ text: 'Hola', state: 'off' })
    expect(quickReplyDraftSignatureAmong('Hola\n\nYo', [en, es]).state).toBe('unmanaged')
  })
})

describe('unsupportedSignatureMarkup', () => {
  // The signature editor's schema.
  const schema = getSchema([StarterKit, ResizableImage.configure({ allowBase64: true })])

  it('reports nothing for markup the editor keeps as written', () => {
    const html =
      '<div><p><strong>Ping</strong> · <a href="https://example.com" target="_blank">site</a><br>Tokyo</p></div>' +
      '<img src="https://example.com/logo.gif" alt="logo" width="80" class="logo">'
    expect(unsupportedSignatureMarkup(html, schema)).toEqual([])
  })

  it('names what a generated, table-based signature loses', () => {
    const html =
      '<style>td { padding: 0 }</style>' +
      '<table cellpadding="0"><tr><td style="color: #333">' +
      '<a href="https://example.com"><img src="https://example.com/logo.png" style="width: 80px"></a>' +
      '</td><td><font color="red">Ping</font></td></tr></table>'
    expect(unsupportedSignatureMarkup(html, schema).sort()).toEqual(
      ['<font>', '<style>', '<table>', 'cellpadding', 'color', 'style'].sort(),
    )
  })
})

describe('savedSignatureHtml', () => {
  it('drops the empty paragraphs at the end, and only those', () => {
    expect(savedSignatureHtml('<p>Ping</p><p></p><p>Tokyo</p><p></p><p></p>')).toBe('<p>Ping</p><p></p><p>Tokyo</p>')
    expect(savedSignatureHtml('<img src="https://example.com/logo.gif"><p></p>')).toBe(
      '<img src="https://example.com/logo.gif">',
    )
    expect(savedSignatureHtml('<p></p>')).toBe('')
  })

  it('still swaps an image signature once the composer has put its own trailing paragraph back', () => {
    const logo = '<img src="https://example.com/logo.gif">'
    const body = { rich: true, html: `<p>Hi</p><p></p>${logo}<p></p>`, text: '' }
    const swapped = bodyWithSwappedSignature(
      body,
      { html: logo, text: '', placement: 'belowText' },
      { html: '<p>B</p>', text: 'B' },
    )
    expect(swapped.body.html).toBe('<p>Hi</p><p></p><p>B</p><p></p>')
  })
})

describe('the quick reply signature, added on send', () => {
  it('goes below the text, under one blank line', () => {
    expect(textWithTrailingSignature('Thanks', 'Me')).toBe('Thanks\n\nMe')
  })

  it("keeps the user's own whitespace exactly as written", () => {
    expect(textWithTrailingSignature('  indented\n\ntrailing line\n', 'Me')).toBe('  indented\n\ntrailing line\n\n\nMe')
  })

  it('is the whole body when nothing was typed (an attachment-only reply)', () => {
    expect(textWithTrailingSignature('', 'Me')).toBe('Me')
    expect(textWithTrailingSignature('\n \n', 'Me')).toBe('Me')
  })

  it('adds nothing for an account without a signature', () => {
    expect(textWithTrailingSignature('Thanks', '')).toBe('Thanks')
  })
})

describe('the quick reply signature, found in a saved draft', () => {
  it('takes the last block off when it is the signature', () => {
    expect(textWithoutTrailingSignature('Thanks\n\nMe\nPhone', 'Me\nPhone')).toBe('Thanks')
  })

  it('round-trips whatever was sent, whitespace included', () => {
    for (const typed of ['Thanks', '  indented\n\ntrailing line\n', '']) {
      expect(textWithoutTrailingSignature(textWithTrailingSignature(typed, 'Me'), 'Me')).toBe(typed.trim() ? typed : '')
    }
  })

  it('ignores blank lines a server added after it', () => {
    expect(textWithoutTrailingSignature('Thanks\n\nMe\n\n', 'Me')).toBe('Thanks')
  })

  it('leaves a draft with no signature alone', () => {
    expect(textWithoutTrailingSignature('Thanks', 'Me')).toBeNull()
  })

  it('leaves a signature with text after it alone (a quote below, say)', () => {
    expect(textWithoutTrailingSignature('Thanks\n\nMe\n\n> quoted', 'Me')).toBeNull()
  })

  it('leaves an edited signature alone', () => {
    expect(textWithoutTrailingSignature('Thanks\n\nMe, edited', 'Me')).toBeNull()
    expect(textWithoutTrailingSignature('Thanks\n\nNot Me', 'Me')).toBeNull()
  })

  it('leaves a signature that is not a block of its own alone', () => {
    expect(textWithoutTrailingSignature('Thanks\nMe', 'Me')).toBeNull()
  })

  it('finds nothing for an account without a signature', () => {
    expect(textWithoutTrailingSignature('Thanks', '')).toBeNull()
  })
})

describe("a reopened draft's signature", () => {
  const sig = { html: '<p>Me</p>', text: 'Me' }
  const plain = (text: string) => ({ rich: false, html: '', text })
  const rich = (html: string) => ({ rich: true, html, text: '' })

  it('is tracked when it is the last block, as the composer inserts it', () => {
    expect(trailingSignatureTracking(plain('Hi\n\nMe'), sig)).toEqual({ ...sig, placement: 'belowText' })
    expect(trailingSignatureTracking(plain('Hi\n\nMe\n\n'), sig)).toEqual({ ...sig, placement: 'belowText' })
    expect(trailingSignatureTracking(plain('\n\nMe'), sig)).toEqual({ ...sig, placement: 'belowText' })
    expect(trailingSignatureTracking(rich('<p>Hi</p><p></p><p>Me</p>'), sig)).toEqual({
      ...sig,
      placement: 'belowText',
    })
    expect(trailingSignatureTracking(rich('<p>Hi</p><p></p><p>Me</p><p></p>'), sig)).toEqual({
      ...sig,
      placement: 'belowText',
    })
  })

  it('is tracked in a rich draft whose separator was typed into', () => {
    // A new message starts as `<p></p>` + signature; the first words go into
    // that empty paragraph, so the saved draft has none left.
    expect(trailingSignatureTracking(rich('<p>Hi</p><p>Me</p>'), sig)).toEqual({ ...sig, placement: 'belowText' })
  })

  it('stays unmanaged when anything follows it, or it is not there as inserted', () => {
    expect(trailingSignatureTracking(plain('Hi\n\nMe\n\n> quoted'), sig)).toBeUndefined()
    expect(trailingSignatureTracking(plain('Hi\n\nMe, edited'), sig)).toBeUndefined()
    expect(trailingSignatureTracking(plain('Hi'), sig)).toBeUndefined()
    expect(
      trailingSignatureTracking(rich('<p>Hi</p><p></p><p>Me</p><blockquote><p>q</p></blockquote>'), sig),
    ).toBeUndefined()
  })

  it('is never invented for an account without a signature', () => {
    expect(trailingSignatureTracking(plain('Hi'), { html: '', text: '' })).toBeUndefined()
  })
})

describe("a reopened draft's signature switch (#154 review)", () => {
  const sig = { html: '<p>Me</p><p>Phone 123</p>', text: 'Me\nPhone 123' }
  const plain = (text: string) => ({ rich: false, html: '', text })
  const rich = (html: string) => ({ rich: true, html, text: '' })

  it('is on when the draft ends in the signature as inserted', () => {
    expect(reopenedSignatureTracking(plain('Hi\n\nMe\nPhone 123'), sig)).toEqual({ ...sig, placement: 'belowText' })
  })

  it('is off and switchable when the draft holds no trace of it', () => {
    // A draft saved with the switch off: nothing of the signature in it.
    expect(reopenedSignatureTracking(plain('Hi'), sig)).toEqual({
      html: '',
      text: '',
      placement: 'belowText',
      optedOut: true,
    })
    expect(reopenedSignatureTracking(rich('<p>Hi</p>'), sig)).toEqual({
      html: '',
      text: '',
      placement: 'belowText',
      optedOut: true,
    })
    expect(signatureSwitch(plain('Hi'), reopenedSignatureTracking(plain('Hi'), sig))).toBe('off')
  })

  it('tracks the signature of a draft switched from rich to plaintext, a blank line between its paragraphs', () => {
    const two = { html: '<p>Me</p><p>Phone 123</p>', text: 'Me\nPhone 123' }
    expect(reopenedSignatureTracking(plain('Hi\n\nMe\n\nPhone 123'), two)).toEqual({
      html: two.html,
      text: 'Me\n\nPhone 123',
      placement: 'belowText',
    })
  })

  it('stays unmanaged when part of it is there but not as inserted', () => {
    // An edited signature: one line changed, the other still there.
    expect(reopenedSignatureTracking(plain('Hi\n\nMe\nPhone 456'), sig)).toBeUndefined()
    // Text after it.
    expect(reopenedSignatureTracking(plain('Hi\n\nMe\nPhone 123\n\nPS'), sig)).toBeUndefined()
    expect(reopenedSignatureTracking(rich('<p>Hi</p><p></p><p>Me</p><p>Phone 456</p>'), sig)).toBeUndefined()
  })

  it('ignores the signature inside a quote', () => {
    expect(reopenedSignatureTracking(plain('Hi\n\n> Me\n> Phone 123'), sig)).toEqual({
      html: '',
      text: '',
      placement: 'belowText',
      optedOut: true,
    })
    expect(reopenedSignatureTracking(rich('<p>Hi</p><blockquote><p>Me</p><p>Phone 123</p></blockquote>'), sig)).toEqual(
      { html: '', text: '', placement: 'belowText', optedOut: true },
    )
  })

  it('stays unmanaged for a reopened forward, where below the text is under the forwarded message', () => {
    const forwarded = '---------- Forwarded message ---------'
    expect(reopenedSignatureTracking(plain(`FYI\n\n${forwarded}\nFrom: Jane\n\nLunch?`), sig)).toBeUndefined()
    expect(
      reopenedSignatureTracking(rich(`<p>FYI</p><div><p>${forwarded}</p><div>From: Jane</div>Lunch?</div>`), sig),
    ).toBeUndefined()
    // A forward of my own message ends in my signature: it is the forwarded message's.
    expect(
      reopenedSignatureTracking(plain(`FYI\n\n${forwarded}\nFrom: Me\n\nOriginal\n\nMe\nPhone 123`), sig),
    ).toBeUndefined()
  })

  it("finds an image-only signature's image", () => {
    const image = { html: '<p><img src="https://example.com/logo.png"></p>', text: '' }
    expect(reopenedSignatureTracking(rich('<p>Hi</p>'), image)).toEqual({
      html: '',
      text: '',
      placement: 'belowText',
      optedOut: true,
    })
    expect(
      reopenedSignatureTracking(rich('<p>Hi</p><p><img src="https://example.com/logo.png" width="80"></p>'), image),
    ).toBeUndefined()
  })

  it('stays unmanaged for an account without a signature', () => {
    expect(reopenedSignatureTracking(plain('Hi'), { html: '', text: '' })).toBeUndefined()
  })
})

describe("a saved quick reply's signature switch (#154 review)", () => {
  const sig = 'Me\nPhone 123'

  it("is on for the full composer's plaintext form of it, a blank line between paragraphs", () => {
    const body = 'Hi\n\nMe\n\nPhone 123'
    expect(quickReplyDraftSignature(body, sig).state).toBe('unmanaged')
    expect(quickReplyDraftSignature(body, sig, '<p>Me</p><p>Phone 123</p>')).toEqual({ text: 'Hi', state: 'on' })
  })

  it('is on, with the signature taken off, when the draft ends in it', () => {
    expect(quickReplyDraftSignature('Thanks\n\nMe\nPhone 123', sig)).toEqual({ text: 'Thanks', state: 'on' })
  })

  it('is off when the draft holds none of it', () => {
    expect(quickReplyDraftSignature('Thanks', sig)).toEqual({ text: 'Thanks', state: 'off' })
  })

  it('is unmanaged, the box as saved, when an older or edited copy is there', () => {
    // Switching it on would put the current signature under the old one.
    expect(quickReplyDraftSignature('Thanks\n\nMe\nPhone 456', sig)).toEqual({
      text: 'Thanks\n\nMe\nPhone 456',
      state: 'unmanaged',
    })
  })

  it('is off for an account without a signature', () => {
    expect(quickReplyDraftSignature('Thanks', '')).toEqual({ text: 'Thanks', state: 'off' })
  })
})

describe("switching the composer's signature", () => {
  const sig = { html: '<p>Me</p>', text: 'Me' }
  const on = { ...sig, placement: 'belowText' as const }

  it('reports on, off, or not switchable', () => {
    expect(signatureSwitch({ rich: false, html: '', text: 'Hi\n\nMe' }, on)).toBe('on')
    expect(signatureSwitch({ rich: false, html: '', text: 'Hi' }, noSignature)).toBe('off')
    expect(signatureSwitch({ rich: false, html: '', text: 'Hi\n\nMe' }, undefined)).toBe('unmanaged')
    // Written into: no longer ours to take out.
    expect(signatureSwitch({ rich: false, html: '', text: 'Hi\n\nMe, edited' }, on)).toBe('unmanaged')
  })

  it('takes the signature out and puts it back where it goes', () => {
    const off = switchedSignature({ rich: false, html: '', text: 'Hi\n\nMe' }, on, sig, false)
    expect(off?.body.text).toBe('Hi')
    expect(off?.tracking).toEqual({ ...noSignature, optedOut: true })

    const back = switchedSignature(off!.body, off!.tracking, sig, true)
    expect(back?.body.text).toBe('Hi\n\nMe')
    expect(back?.tracking).toEqual(on)
  })

  it('works on a rich body', () => {
    const off = switchedSignature({ rich: true, html: '<p>Hi</p><p></p><p>Me</p>', text: '' }, on, sig, false)
    expect(off?.body.html).toBe('<p>Hi</p>')
    const back = switchedSignature(off!.body, off!.tracking, sig, true)
    expect(back?.body.html).toBe('<p>Hi</p><p></p><p>Me</p>')
  })

  it('puts it back above an unfolded quote or forwarded message, not under it', () => {
    const plain = { rich: false, html: '', text: 'Reply\n\nMe\n\n> original' }
    const off = switchedSignature(plain, on, sig, false)
    expect(off?.body.text).toBe('Reply\n\n> original')
    expect(switchedSignature(off!.body, off!.tracking, sig, true)?.body.text).toBe(plain.text)

    const rich = { rich: true, html: '<p>FYI</p><p></p><p>Me</p><div><p>Forwarded</p></div>', text: '' }
    const richOff = switchedSignature(rich, { ...on, placement: 'aboveQuote' }, sig, false)
    expect(richOff?.body.html).toBe('<p>FYI</p><div><p>Forwarded</p></div>')
    expect(switchedSignature(richOff!.body, richOff!.tracking, sig, true)?.body.html).toBe(rich.html)
  })

  it('carries the place to put it back through a change of format', () => {
    const mark = { html: '', text: '', placement: 'belowText' as const, optedOut: true, restoreBefore: '> original' }
    expect(
      withConvertedRestoreAnchor(mark, '<p>Reply</p><p>&gt; original</p>', (t) => `<p>${t.replace('>', '&gt;')}</p>`),
    ).toEqual({ ...mark, restoreBefore: '<p>&gt; original</p>' })
    // Not found in the converted body: the placement decides again.
    const { restoreBefore: _, ...plain } = mark
    expect(withConvertedRestoreAnchor(mark, '<p>Reply</p>', (t) => `<p>${t}</p>`)).toEqual(plain)
  })

  it('goes back above a quote unfolded while it was off', () => {
    const off = switchedSignature({ rich: false, html: '', text: 'Reply\n\nMe' }, on, sig, false)!
    const tracking = withRestoreAnchor(off.tracking, '> original')
    expect(switchedSignature({ ...off.body, text: 'Reply\n\n> original' }, tracking, sig, true)?.body.text).toBe(
      'Reply\n\nMe\n\n> original',
    )
    // A mark holding a signature, or none by the account's choice, is left alone.
    expect(withRestoreAnchor(on, '> original')).toBe(on)
    expect(withRestoreAnchor(noSignature, '> original')).toBe(noSignature)
  })

  it('keeps a switched-off signature off across a change of From account', () => {
    const off = switchedSignature({ rich: false, html: '', text: 'Hi\n\nMe' }, on, sig, false)!
    const moved = bodyWithSwappedSignature(off.body, off.tracking, { html: '<p>Other</p>', text: 'Other' })
    expect(moved.body.text).toBe('Hi')
    expect(moved.tracking).toEqual(off.tracking)
  })

  it('leaves an unmanaged or edited body alone', () => {
    expect(switchedSignature({ rich: false, html: '', text: 'Hi\n\nMe' }, undefined, sig, false)).toBeNull()
    expect(switchedSignature({ rich: false, html: '', text: 'Hi\n\nMe, edited' }, on, sig, false)).toBeNull()
  })
})

const noSignature = { html: '', text: '', placement: 'belowText' as const }
