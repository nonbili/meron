import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import type { MessageCrypto } from '../lib/crypto'
import type { Message } from '../types'
import { forwardedHtmlBody, replyQuote } from './compose'
import { settings$ } from './settings'

const crypto = (overrides: Partial<MessageCrypto> = {}): MessageCrypto => ({
  encrypted: true,
  signed: true,
  trust: 'known',
  signer: 'C0FFEE',
  issuer: null,
  partial: false,
  problem: null,
  weak_hash: false,
  key_changed: false,
  verified_conflict: false,
  on_list: false,
  own: false,
  signer_stored: true,
  offer: false,
  ...overrides,
})

const message = (overrides: Partial<Message> = {}): Message => ({
  id: 'm1',
  account_id: 'acc',
  folder_id: 'inbox',
  thread_id: 't1',
  from_name: 'Mallory',
  from_addr: 'mallory@example.com',
  to: 'me@example.com',
  subject: 'Topic',
  preview: '',
  body: 'the secret',
  date: 100,
  unread: false,
  starred: false,
  has_attachments: false,
  ...overrides,
})

// "Re: What's up Johnny?": an attacker can resend a ciphertext once
// sent to us from their own address. Our reply would be encrypted to them, so
// "only quote into encrypted replies" doesn't help: the quote itself must stay
// out unless the sender is shown to have written it.
describe('replyQuote and decrypted mail', () => {
  let before: boolean
  beforeEach(() => {
    before = settings$.quoteReplies.peek()
    settings$.quoteReplies.set(true)
  })
  afterEach(() => settings$.quoteReplies.set(before))

  it('quotes plain mail and encrypted mail signed by the sender', () => {
    expect(replyQuote(message({ crypto: null }))?.text).toContain('> the secret')
    expect(replyQuote(message({ crypto: crypto() }))?.text).toContain('> the secret')
    expect(replyQuote(message({ crypto: crypto({ trust: 'verified', own: true }) }))?.text).toContain('> the secret')
  })

  it('never quotes a decrypted message the sender is not shown to have written', () => {
    // Unsigned: a replayed ciphertext looks exactly like this.
    expect(
      replyQuote(message({ crypto: crypto({ signed: false, signer: null, trust: 'unconfirmed' }) })),
    ).toBeUndefined()
    // Signed by someone other than From: the replay of a signed message.
    expect(
      replyQuote(message({ crypto: crypto({ trust: 'unconfirmed', problem: 'signer_mismatch' }) })),
    ).toBeUndefined()
    // Signed by a key we don't know (no Autocrypt, nothing stored).
    expect(
      replyQuote(message({ crypto: crypto({ signer: null, issuer: 'ABCD', trust: 'unconfirmed' }) })),
    ).toBeUndefined()
  })
})

// #244: a quoted original's `<style>` isn't scoped to the blockquote, so a
// `p { margin: 0 }` reset in it would collapse the reply's own paragraphs.
describe('quoting an HTML original', () => {
  let before: boolean
  beforeEach(() => {
    before = settings$.quoteReplies.peek()
    settings$.quoteReplies.set(true)
  })
  afterEach(() => settings$.quoteReplies.set(before))

  const body_html =
    '<!DOCTYPE html><html><head><meta http-equiv="Content-Security-Policy" content="default-src \'none\'">' +
    '<style>p { margin: 0; padding: 0; }</style><link rel="stylesheet"></head>' +
    '<body><style>p { margin: 0; }</style><p style="color: red">Hello</p></body></html>'

  it('leaves the original stylesheets and head out of a reply quote', () => {
    const html = replyQuote(message({ crypto: null, body_html }))?.html ?? ''
    expect(html).not.toContain('<style')
    expect(html).not.toContain('<link')
    expect(html).not.toContain('<meta')
    expect(html).toContain('<blockquote type="cite"><p style="color: red">Hello</p></blockquote>')
  })

  it('leaves them out of a forward too', () => {
    const html = forwardedHtmlBody(message({ crypto: null, body_html }))
    expect(html).not.toContain('<style')
    expect(html).not.toContain('<link')
    expect(html).toContain('<p style="color: red">Hello</p></div>')
  })

  it('keeps what the original stylesheets hid hidden', () => {
    const html =
      replyQuote(
        message({
          crypto: null,
          body_html:
            '<html><head><style>.preheader { display: none } .shown { display: none } .alt { display: none !important }' +
            ' @media (max-width: 600px) { .wide { display: none } }</style></head><body>' +
            '<div class="preheader">Preview</div><div class="shown" style="display: block">Shown</div>' +
            '<div class="alt" style="display: block">Alt</div><div class="wide">Wide</div></body></html>',
        }),
      )?.html ?? ''
    expect(html).toContain('<div class="preheader" style="display: none;">Preview</div>')
    expect(html).toContain('<div class="shown" style="display: block">Shown</div>')
    expect(html).toContain('<div class="alt" style="display: none !important;">Alt</div>')
    expect(html).toContain('<div class="wide">Wide</div>')
  })

  it('leaves visible what a later or more specific rule shows', () => {
    const html =
      replyQuote(
        message({
          crypto: null,
          body_html:
            '<html><head><style>.m { display: none } .m.on { display: block } #x { display: none } div { display: block }' +
            '</style><style media="print">.screen { display: none }</style></head><body>' +
            '<div class="m on">On</div><div class="m">Off</div><div id="x">X</div><div class="screen">Screen</div>' +
            '</body></html>',
        }),
      )?.html ?? ''
    expect(html).toContain('<div class="m on">On</div>')
    expect(html).toContain('<div class="m" style="display: none;">Off</div>')
    expect(html).toContain('<div id="x" style="display: none;">X</div>')
    expect(html).toContain('<div class="screen">Screen</div>')
  })

  it('ranks :is() and :where() selectors and keeps a visible child of a hidden one', () => {
    const html =
      replyQuote(
        message({
          crypto: null,
          body_html:
            '<html><head><style>.a:is(.b, .c) { display: none } .a { display: block }' +
            ' .w:where(.x) { display: none } .w { display: block }' +
            ' .h { visibility: hidden } .h .v { visibility: visible }</style></head><body>' +
            '<div class="a c">A</div><div class="w x">W</div><div class="h"><span class="v">V</span></div>' +
            '</body></html>',
        }),
      )?.html ?? ''
    expect(html).toContain('<div class="a c" style="display: none;">A</div>')
    expect(html).toContain('<div class="w x">W</div>')
    expect(html).toContain(
      '<div class="h" style="visibility: hidden;"><span class="v" style="visibility: visible;">V</span></div>',
    )
  })

  it('keeps an !important rule that shows what the inline style hid', () => {
    const html =
      replyQuote(
        message({
          crypto: null,
          body_html:
            '<html><head><style>.on { display: block !important }</style></head><body>' +
            '<div class="on" style="display: none">On</div></body></html>',
        }),
      )?.html ?? ''
    expect(html).toContain('<div class="on" style="display: block !important;">On</div>')
  })

  it('falls back to the plain body when the HTML holds nothing but styles', () => {
    const html = replyQuote(message({ crypto: null, body: 'plain', body_html: '<style>p{}</style>' }))?.html
    expect(html).toContain('<blockquote type="cite"><p>plain</p></blockquote>')
  })
})
