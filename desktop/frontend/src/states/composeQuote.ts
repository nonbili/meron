import { t } from '../lib/i18n'
import { linkifyLine } from '../lib/linkify'
import type { ComposeDraft, Message } from '../types'
import { mayQuoteOriginal } from '../lib/crypto'
import { embeddableMailHtml, htmlToText, mailHtmlToText } from '../lib/html'
import { type ComposeBody, FORWARDED_MESSAGE_MARKER } from '../lib/signature'
import { settings$ } from './settings'
import { formatQuotedTimestamp } from '../components/chat/messageHelpers'

export function escapeHtml(value: string): string {
  return value.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')
}

export function textToHtml(text: string): string {
  if (!text.trim()) return ''
  return text
    .split(/\n{2,}/)
    .map((para) => `<p>${para.split('\n').map(linkifyLine).join('<br>')}</p>`)
    .join('')
}

function headerLine(label: string, value?: string): string {
  const trimmed = value?.trim()
  return trimmed ? `${label}: ${trimmed}` : ''
}

function formatMessageFrom(message: Message): string {
  return message.from_name ? `${message.from_name} <${message.from_addr}>` : message.from_addr
}

export function forwardedSubject(subject: string): string {
  const trimmed = subject.trim()
  if (!trimmed) return 'Fwd: (no subject)'
  return /^fwd?:/i.test(trimmed) ? trimmed : `Fwd: ${trimmed}`
}

/** The message as plain text: its HTML's where its own text part is empty. */
function plainBody(message: Message): string {
  const body = message.body ?? ''
  return body.trim() || !message.body_html ? body : mailHtmlToText(message.body_html)
}

export function forwardedPlainBody(message: Message): string {
  const header = [
    FORWARDED_MESSAGE_MARKER,
    headerLine('From', formatMessageFrom(message)),
    headerLine('Date', formatQuotedTimestamp(message.date)),
    headerLine('Subject', message.subject || '(no subject)'),
    headerLine('To', message.to),
    headerLine('Cc', message.cc),
  ].filter(Boolean)
  return `\n\n${header.join('\n')}\n\n${plainBody(message)}`
}

export function forwardedHtmlBody(message: Message): string {
  const rows: Array<[string, string | undefined]> = [
    ['From', formatMessageFrom(message)],
    ['Date', formatQuotedTimestamp(message.date)],
    ['Subject', message.subject || '(no subject)'],
    ['To', message.to],
    ['Cc', message.cc],
  ]
  const presentRows = rows.filter((row): row is [string, string] => !!row[1]?.trim())
  const header = presentRows
    .map(([label, value]) => `<div><strong>${escapeHtml(label)}:</strong> ${escapeHtml(value)}</div>`)
    .join('')
  const body = (message.body_html && embeddableMailHtml(message.body_html)) || textToHtml(message.body ?? '')
  return `<p><br></p><div class="meron-forwarded-message"><p>${FORWARDED_MESSAGE_MARKER}</p>${header}<br>${body}</div>`
}

/**
 * The message a reply answers, quoted under it, when the user quotes replies
 * (`settings.quoteReplies`): an "On …, Jane wrote:" line over the original,
 * `> `-prefixed in plain text and in a `<blockquote type="cite">` in HTML —
 * the Apple Mail and Thunderbird shape, which the conversation view folds in
 * our own sent replies as it does in theirs. `rich` says whether the original
 * was HTML. Undefined when quoting is off, the original has no body loaded, or
 * it is decrypted mail its sender isn't shown to have written (`mayQuoteOriginal`).
 */
/** Whether a reply to `message` would quote it but doesn't, because it is
 * decrypted mail its sender isn't shown to have written (`mayQuoteOriginal`).
 * The composer then says why the quote is missing. `chosen` as in {@link replyQuote}. */
export function replyQuoteWithheld(message: Message | null | undefined, chosen = false): boolean {
  if (!message || !(chosen || settings$.quoteReplies.peek())) return false
  if (!message.body_html && !(message.body ?? '').trim()) return false
  return !mayQuoteOriginal(message.crypto)
}

/** `chosen`: the user picked this very message to answer. It is then quoted
 * whatever the setting says, less the earlier mail it quotes itself. */
export function replyQuote(original: Message, chosen = false): ComposeBody | undefined {
  if (!chosen && !settings$.quoteReplies.peek()) return undefined
  const message = chosen ? withoutQuotedTail(original) : original
  if (!mayQuoteOriginal(message.crypto)) return undefined
  const body = plainBody(message)
  if (!message.body_html && !body.trim()) return undefined
  const attribution = `On ${formatQuotedTimestamp(message.date)}, ${formatMessageFrom(message)} wrote:`
  const quoted = body
    .replace(/\s+$/, '')
    .split('\n')
    .map((line) => (line ? `> ${line}` : '>'))
    .join('\n')
  return {
    rich: !!message.body_html,
    html: `<p>${escapeHtml(attribution)}</p><blockquote type="cite">${(message.body_html && embeddableMailHtml(message.body_html)) || textToHtml(body)}</blockquote>`,
    text: `${attribution}\n${quoted}`,
  }
}

/**
 * The message without the earlier mail it quotes under its own text, which the
 * core marks (`body_quote_start`, `data-meron-quote`), so a reply to it alone
 * doesn't carry the thread along. Left whole where nothing else would remain.
 */
export function withoutQuotedTail(message: Message): Message {
  const start = message.body_quote_start
  const own = start != null && start > 0 ? message.body.slice(0, start).replace(/\s+$/, '') : ''
  let html = message.body_html
  if (html?.includes('data-meron-quote')) {
    const doc = new DOMParser().parseFromString(html, 'text/html')
    for (const element of Array.from(doc.querySelectorAll('[data-meron-quote]'))) element.remove()
    if (doc.body.textContent?.trim() || doc.body.querySelector('img')) html = doc.documentElement.outerHTML
  }
  return { ...message, body: own || message.body, body_html: html, body_quote_start: own ? null : start }
}

/**
 * The quote a draft of a reply to the chosen `message` ends in, which is how it
 * is known again when reopened ({@link savedReplyChoice}). Empty for encrypted
 * mail, whose text stays out of the saved draft.
 */
function draftReplyQuote(message: Message): string {
  return message.crypto?.encrypted ? '' : (replyQuote(message, true)?.text ?? '')
}

/** The reply `text` as its draft holds it: with the chosen message's quote under it. */
export function withDraftReplyQuote(text: string, chosen: Message | null): string {
  const quote = chosen ? draftReplyQuote(chosen) : ''
  if (!quote || bodyHasReplyQuote(text, { rich: false, html: '', text: quote })) return text
  return text.trim() ? `${text.replace(/\s+$/, '')}\n\n${quote}` : quote
}

/**
 * Whether a saved `draft` answers `parent`, the message its In-Reply-To names,
 * because the user chose it, and its text without the quote. A quote edited
 * elsewhere is no choice any more: the text is kept whole. A message whose text
 * a draft doesn't hold can only be told by not being the one the box would
 * answer anyway (`isDefault`).
 */
export function savedReplyChoice(draft: Message, parent: Message, isDefault: boolean): { text: string } | null {
  const body = (draft.body ?? '').replace(/\r\n/g, '\n')
  const quote = draftReplyQuote(parent)
  if (!quote) return isDefault ? null : { text: body }
  const at = body.lastIndexOf(quote.split('\n', 1)[0])
  const lines = (text: string) => text.trim().replace(/[^\S\n]+$/gm, '')
  if (at < 0 || lines(body.slice(at)) !== lines(quote)) return null
  return { text: body.slice(0, at).replace(/\s+$/, '') }
}

/**
 * A passage the user selected in a message, quoted for the reply written under
 * it ("Quote in Reply"): `> `-prefixed in plain text, a `<blockquote
 * type="cite">` in HTML, as the whole original is quoted. Blank lines around
 * the passage are dropped; empty when nothing but whitespace was selected.
 */
export function selectionQuote(selection: string): ComposeBody {
  const lines = selection
    .replace(/\r\n?/g, '\n')
    .replace(/\u00a0/g, ' ')
    .split('\n')
    .map((line) => line.replace(/\s+$/, ''))
  while (lines.length && !lines[0]) lines.shift()
  while (lines.length && !lines[lines.length - 1]) lines.pop()
  if (!lines.length) return { rich: false, html: '', text: '' }
  const passage = lines.join('\n')
  return {
    rich: false,
    html: `<blockquote type="cite">${textToHtml(passage)}</blockquote>`,
    text: lines.map((line) => (line ? `> ${line}` : '>')).join('\n'),
  }
}

/** Whether "Quote in Reply" is offered on text selected in `message`: never
 * for decrypted mail its sender isn't shown to have written, which a reply
 * could hand straight back to whoever replayed it (see `replyQuote`). */
export function mayQuoteSelection(message: Message): boolean {
  return mayQuoteOriginal(message.crypto)
}

/** Whether a body already quotes the message `quote` answers — a saved quoted
 * reply carried back into a reply — by the attribution line it opens with. */
export function bodyHasReplyQuote(body: string, quote: ComposeBody): boolean {
  const attribution = quote.text.split('\n', 1)[0]
  return !!attribution && body.includes(attribution)
}

/** What a draft sends and saves: its body, with a folded quote under it. */
export function composedContent(
  draft: Pick<ComposeDraft, 'rich' | 'html' | 'text' | 'quote' | 'encrypt' | 'sensitiveSource'>,
): string {
  const own = draft.rich ? draft.html : draft.text
  if (!draft.quote) return own
  // A decrypted original's quote never goes into an unencrypted message.
  if (draft.sensitiveSource && !draft.encrypt) return own
  if (draft.rich) return `${own}${draft.quote.html}`
  return own.trim() ? `${own.replace(/\s+$/, '')}\n\n${draft.quote.text}` : draft.quote.text
}

/**
 * A reopened draft's body with the quote at its tail folded away again, as it
 * was while the reply was being written. The core marks that tail when it reads
 * the draft back: `data-meron-quote` on the HTML elements, `body_quote_start`
 * in the plain body. A draft without one comes back whole.
 */
export function foldDraftQuote(message: Message): ComposeBody & { quote?: ComposeDraft['quote'] } {
  if (message.body_html) {
    const doc = new DOMParser().parseFromString(message.body_html, 'text/html')
    // The core marks only a quote that ends the message, so everything from the
    // first marked element to the end of the document is the quote — at the top
    // level, inside a wrapper the reply shares with it, or (Outlook) running on
    // past that wrapper. The range splits whatever wrappers it crosses.
    const first = doc.body.querySelector('[data-meron-quote]')
    // The core hands the body back as a whole document (doctype, CSP, styles):
    // the composer edits only what is in its body.
    if (!first) return { rich: true, html: doc.body.innerHTML, text: '' }
    const from = (node: Node) => {
      const siblings: Node[] = []
      for (let at: Node | null = node; at; at = at.nextSibling) siblings.push(at)
      return siblings
    }
    let tail = from(first)
    for (let wrapper = first.parentNode; wrapper && wrapper !== doc.body; wrapper = wrapper.parentNode) {
      const following = wrapper.nextSibling ? from(wrapper.nextSibling) : []
      const part = wrapper.cloneNode(false)
      for (const node of tail) part.appendChild(node)
      tail = [part, ...following]
    }
    const folded = doc.createElement('div')
    for (const node of tail) folded.appendChild(node)
    for (const element of Array.from(folded.querySelectorAll('[data-meron-quote]'))) {
      element.removeAttribute('data-meron-quote')
    }
    const html = folded.innerHTML.trim()
    return { rich: true, html: doc.body.innerHTML, text: '', quote: { html, text: htmlToText(html) } }
  }
  const body = message.body ?? ''
  const start = message.body_quote_start
  if (start == null || start <= 0 || start >= body.length) return { rich: false, html: '', text: body }
  const text = body.slice(start)
  return {
    rich: false,
    html: '',
    text: body.slice(0, start).replace(/\s+$/, ''),
    quote: { html: `<blockquote type="cite">${textToHtml(text)}</blockquote>`, text },
  }
}
