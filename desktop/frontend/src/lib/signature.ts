import { imageLinkOf } from './imageLink'
import { DOMParser as SchemaParser, type Schema } from '@tiptap/pm/model'
import type { Account, AccountSignature, NamedSignature } from '../types'
import { inertHtmlToText } from './html'
import { textStyleOf } from './composerTextStyle'
import { asComposerHtml } from '../components/composer/composerSchema'

// Signatures are stored as HTML: one app-wide signature in settings, plus an
// optional per-account override, which may hold several named signatures and
// say which one new messages start with (see states/settings.ts and types.ts;
// the composer and quick reply offer the others, `signatureOptions`). They are
// inserted into the draft body when a composer opens — the user can edit or
// delete the text like any other content — rather than being stapled on at send
// time, so what the composer shows is what goes out.
//
// The thread's quick reply is signed too. It renders as a chat bubble, but what
// it sends is an ordinary mail that its recipient reads in an ordinary client,
// so leaving it unsigned reads as inconsistency rather than brevity. Its box is
// kept to what the user writes, though: the signature is added on save and send
// (`textWithTrailingSignature`), a button in the box shows it and switches it
// off, and a saved draft loaded back has it taken off again
// (`textWithoutTrailingSignature`) — see compose$.quickReplySignatureOff.

/** Whether signature HTML carries any visible content (text or an image). */
export function isBlankSignature(html: string): boolean {
  if (!html.trim()) return true
  const stripped = html
    .replace(/<(img|hr|br)\b[^>]*>/gi, 'x')
    .replace(/<[^>]*>/g, '')
    .replace(/&nbsp;/gi, ' ')
  return !stripped.trim()
}

/**
 * Editor HTML as a signature is stored: '' when blank, and without the empty
 * paragraphs at its end. Those are either Enter pressed one time too many or
 * the paragraph the editor keeps after a trailing image so the caret has
 * somewhere to go; kept, they would put blank lines at the foot of every mail.
 */
export function savedSignatureHtml(html: string): string {
  if (isBlankSignature(html)) return ''
  return html.replace(/(<p><\/p>)+$/, '')
}

// What `unsupportedSignatureMarkup` lets through without a mention.
//
// Attributes the editor keeps, on the elements it keeps them on.
const KEPT_ATTRIBUTES: Record<string, string[]> = {
  a: ['href', 'target', 'rel', 'title'],
  img: ['src', 'alt', 'title', 'width', 'height'],
}
// Attributes whose loss changes nothing a recipient sees: class and id only
// mean something to a stylesheet, and losing that is reported on its own.
const INERT_ATTRIBUTES = new Set(['class', 'id', 'dir', 'lang'])
// Elements that only wrap their content, which the editor keeps. A table's
// parts are reported once, as the table.
const WRAPPERS = new Set(['div', 'span', 'tbody', 'thead', 'tfoot', 'tr', 'td', 'th', 'colgroup', 'col', 'caption'])

/**
 * The markup in hand-written signature HTML that the editor cannot represent,
 * and so drops on save: elements it has no node or mark for (`<table>`,
 * `<font>`, `<style>`), attributes it does not carry (`style`, `bgcolor`), and
 * image links the image node cannot represent. Empty when what is saved
 * looks the same as what was written.
 */
export function unsupportedSignatureMarkup(html: string, schema: Schema): string[] {
  const selectors = SchemaParser.fromSchema(schema).rules.flatMap((rule) =>
    'tag' in rule && rule.tag && !rule.ignore ? [rule.tag] : [],
  )
  const supported = (element: Element) => selectors.some((selector) => element.matches(selector))
  const doc = new DOMParser().parseFromString(html, 'text/html')
  const found = new Set<string>()
  for (const element of Array.from(doc.querySelectorAll('head style, body *'))) {
    const tag = element.localName
    const kept = supported(element)
    if (!kept && !WRAPPERS.has(tag)) found.add(`<${tag}>`)
    for (const { name } of Array.from(element.attributes)) {
      if (INERT_ATTRIBUTES.has(name) || name.startsWith('data-') || name.startsWith('aria-')) continue
      if (kept && KEPT_ATTRIBUTES[tag]?.includes(name)) continue
      if (
        name === 'style' &&
        tag === 'span' &&
        schema.marks.composerTextStyle &&
        !textStyleOf(element.getAttribute('style') ?? '').unsupported
      )
        continue
      found.add(name)
    }
    // A standalone image link retains its destination, but not optional anchor attributes.
    if (
      tag === 'a' &&
      schema.nodes.image?.spec.attrs?.linkHref &&
      element.firstElementChild?.localName === 'img' &&
      imageLinkOf(element.firstElementChild)
    ) {
      for (const name of ['title', 'target', 'rel']) if (element.hasAttribute(name)) found.add(name)
    }
    if (tag === 'img' && element.closest('a') && (!schema.nodes.image?.spec.attrs?.linkHref || !imageLinkOf(element)))
      found.add('<a><img>')
  }
  return Array.from(found)
}

/**
 * The id a signature saved before accounts had several gets: the one it is
 * shown under until the account is saved with a list of its own.
 */
export const LEGACY_SIGNATURE_ID = 'default'

/**
 * An account's own signatures, and which of them is the default. One saved by
 * a build that kept a single signature per account (just `html`) reads as a
 * list of that one, its default, so it can be picked, renamed and kept.
 */
export function accountSignatures(signature: AccountSignature | null | undefined): {
  signatures: NamedSignature[]
  defaultId?: string
} {
  if (!signature) return { signatures: [] }
  if (signature.signatures?.length) {
    const defaultId = signature.signatures.some((sig) => sig.id === signature.defaultId)
      ? signature.defaultId
      : undefined
    return { signatures: signature.signatures, defaultId }
  }
  if (isBlankSignature(signature.html)) return { signatures: [] }
  return {
    signatures: [{ id: LEGACY_SIGNATURE_ID, name: '', html: signature.html }],
    // Whatever the mode: `html` mirrors the default, and a single-signature
    // build reads that copy, so it must stay the signature's text.
    defaultId: LEGACY_SIGNATURE_ID,
  }
}

/**
 * The signature HTML an account starts a message with: its default signature,
 * nothing when it opts out, or the app-wide signature. Accounts that can't
 * send (RSS) and blank signatures resolve to ''.
 */
export function resolveSignature(account: Account | undefined | null, globalHtml: string): string {
  const override: AccountSignature | null | undefined = account?.signature
  let html = globalHtml
  if (override?.mode === 'none') html = ''
  else if (override?.mode === 'custom') {
    const { signatures, defaultId } = accountSignatures(override)
    html = signatures.find((sig) => sig.id === defaultId)?.html ?? override.html
  }
  return isBlankSignature(html) ? '' : html
}

/** The key the app-wide signature is offered under, beside an account's own. */
export const APP_SIGNATURE_KEY = 'app'

/**
 * The key an account's own signature is offered under. Its id is namespaced:
 * the settings API takes any id, `app` included, and a bare one could be
 * mistaken for the app-wide signature's key.
 */
export const ownSignatureKey = (id: string) => `own:${id}`

/** A signature the composer offers for an account: one of its own, or the app's. */
export type SignatureOption = {
  /** `ownSignatureKey` of the signature's id, or `APP_SIGNATURE_KEY`. */
  key: string
  /** Its name; blank for an unnamed one (shown numbered) and the app's. */
  name: string
  /** Its position among the account's own, for numbering an unnamed one. */
  index: number
  html: string
}

/**
 * The signatures a message from this account can carry: each of its own with
 * something in it, and the app-wide one while the account follows it.
 */
export function signatureOptions(account: Account | undefined | null, globalHtml: string): SignatureOption[] {
  if (!account) return []
  const { signatures } = accountSignatures(account.signature)
  const out: SignatureOption[] = signatures.flatMap((sig, index) =>
    isBlankSignature(sig.html) ? [] : [{ key: ownSignatureKey(sig.id), name: sig.name, index, html: sig.html }],
  )
  if ((account.signature?.mode ?? 'global') === 'global' && !isBlankSignature(globalHtml)) {
    out.push({ key: APP_SIGNATURE_KEY, name: '', index: -1, html: globalHtml })
  }
  return out
}

/** The option a tracked signature is, by what it inserted; null for none. */
export function selectedSignatureOption(
  options: SignatureOption[],
  tracking: SignatureTracking,
): SignatureOption | null {
  if (!tracking?.html) return null
  return options.find((option) => asComposerHtml(option.html) === tracking.html) ?? null
}

/** An account's signature choice, as the settings card edits it. */
export type AccountSignatureDraft = {
  mode: AccountSignature['mode']
  signatures: NamedSignature[]
  defaultId?: string
}

/**
 * What to persist for an account's signature choice. Always the whole list:
 * the core takes a payload without one for a single-signature build's, and
 * keeps the list it has. `html` mirrors the default, as the core stores it.
 */
export function accountSignaturePayload(draft: AccountSignatureDraft): AccountSignature {
  const defaultId = draft.signatures.some((sig) => sig.id === draft.defaultId) ? draft.defaultId : undefined
  const html = draft.signatures.find((sig) => sig.id === defaultId)?.html ?? ''
  return {
    mode: draft.mode,
    html,
    signatures: draft.signatures,
    ...(defaultId ? { defaultId } : {}),
  }
}

export type ComposeBody = { rich: boolean; html: string; text: string }

/** A signature resolved for a draft, in both of the forms a body can need. */
export type Signature = { html: string; text: string }

/**
 * A signature's plaintext form: block elements end a line, `<br>` breaks one,
 * and the remaining markup and entities are unwrapped.
 *
 * Deliberately not `lib/html`'s `htmlToText`, which parses arbitrary message
 * HTML through the DOM. A signature is short and comes out of our own editor,
 * and doing it with string work keeps this identical to the mobile
 * implementation — the two platforms share the stored signature, so they had
 * better render it the same way.
 */
export function signatureToText(html: string): string {
  if (!html.trim()) return ''
  return html
    .replace(/<\/(p|div|li|tr|h[1-6]|blockquote|pre)>/gi, '\n')
    .replace(/<(br|hr)\s*\/?>/gi, '\n')
    .replace(/<[^>]*>/g, '')
    .replace(/&nbsp;/gi, ' ')
    .replace(/&lt;/gi, '<')
    .replace(/&gt;/gi, '>')
    .replace(/&quot;/gi, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/gi, '&')
    .split('\n')
    .map((line) => line.trim())
    .join('\n')
    .replace(/^\n+|\n+$/g, '')
    .trim()
}

/**
 * An account's signature in both body forms, ready to insert or track. The
 * HTML is as the editor writes it back, so it is still found in the body once
 * the user has typed elsewhere in it (see `asComposerHtml`).
 */
export function signatureForms(html: string): Signature {
  return { html: asComposerHtml(html), text: signatureToText(html) }
}

/**
 * Where the signature lands relative to whatever the draft was seeded with.
 * 'aboveQuote' for a forward, whose seeded body is the quoted message: the
 * signature belongs between what the user is about to type and the quote, as
 * in Gmail and Apple Mail. 'belowText' for everything else, where the seed is
 * the user's own text (a quick reply carried into the full editor) or nothing.
 */
export type SignaturePlacement = 'aboveQuote' | 'belowText'

/** A signature this app put in a draft body, and where it put it. */
export type SignatureMark = Signature & {
  placement: SignaturePlacement
  /**
   * The user switched the signature off for this message. Unlike an account
   * that sends none, that is a choice about the message: a change of From
   * account leaves it without one.
   */
  optedOut?: boolean
  /**
   * What followed the signature when it was switched off (an unfolded quote,
   * a forwarded message), so switching it back on puts it above that again
   * rather than at the placement's edge of the whole body.
   */
  restoreBefore?: string
}

/**
 * What a draft knows about the signature in its body — three states, not two:
 *
 *   a mark with html   the app inserted exactly this, there; it can be swapped
 *   a mark without     the app inserted nothing, because the account sends no
 *                      signature. The placement is still remembered, so a later
 *                      account with one puts it where this draft's would have
 *                      gone — above the quote of a forward, not after it.
 *   absent             unmanaged. The body came from elsewhere (a saved draft
 *                      reopened, "Edit as New Message") and may well already
 *                      end in a signature. Nothing here is ours to rewrite, and
 *                      appending would give the message two.
 *
 * `null` means the same as a mark without html, and is what compose tabs
 * persisted by a build that had no placement to remember come back as.
 */
export type SignatureTracking = SignatureMark | null | undefined

/** The tracking for a draft the app deliberately gave no signature. */
export function noSignatureMark(placement: SignaturePlacement): SignatureMark {
  return { html: '', text: '', placement }
}

/** The tracking for a draft whose signature the user switched off. */
export function optedOutMark(placement: SignaturePlacement, restoreBefore?: string): SignatureMark {
  return { html: '', text: '', placement, optedOut: true, ...(restoreBefore ? { restoreBefore } : {}) }
}

/**
 * Move a draft body to another account's signature, and report what the draft
 * now knows about it (see [[SignatureTracking]]).
 *
 * A signature that is no longer in the body verbatim has been edited — the text
 * is the user's now, so it is neither replaced nor tracked any further.
 */
export function bodyWithSwappedSignature(
  body: ComposeBody,
  tracking: SignatureTracking,
  next: Signature,
): { body: ComposeBody; tracking: SignatureTracking } {
  // Unmanaged: leave the body alone, and keep it unmanaged.
  if (tracking === undefined) return { body, tracking }

  const markFor = (placement: SignaturePlacement): SignatureTracking =>
    next.html ? { ...next, placement } : noSignatureMark(placement)

  // Nothing inserted yet: this is the first signature the draft gets, and it
  // goes where this draft's signature belongs — which a forward opened under an
  // account with no signature of its own still remembers.
  if (!tracking?.html) {
    // Switched off by the user: another account's signature isn't wanted either.
    if (tracking?.optedOut) return { body, tracking }
    const placement = tracking?.placement ?? 'belowText'
    return { body: bodyWithSignature(body, next, placement), tracking: markFor(placement) }
  }

  const at = trackedIndex(body, tracking)
  if (at < 0) return { body, tracking: undefined }

  if (body.rich) {
    // Removing the signature takes the empty paragraph inserted with it, or
    // A -> none -> B would leave a blank line behind on every round trip.
    const cut = !next.html && body.html.slice(0, at).endsWith(RICH_SEPARATOR) ? at - RICH_SEPARATOR.length : at
    const html = body.html.slice(0, cut) + next.html + body.html.slice(at + tracking.html.length)
    return { body: { ...body, html }, tracking: markFor(tracking.placement) }
  }
  const prefix = body.text.slice(0, at)
  const suffix = body.text.slice(at + tracking.text.length)
  const text = next.text ? prefix + next.text + suffix : joinAcrossRemoval(prefix, suffix)
  return { body: { ...body, text }, tracking: markFor(tracking.placement) }
}

/**
 * Whether a body shows nothing but its tracked signature. An edited signature
 * is no longer tracked, so it counts as content, as an image in the body does.
 */
export function isBodyBlankWithoutSignature(body: ComposeBody, tracking: SignatureTracking): boolean {
  const rest = bodyWithSwappedSignature(body, tracking, { html: '', text: '' }).body
  return rest.rich ? isBlankSignature(rest.html) : !rest.text.trim()
}

/**
 * Where the tracked signature sits in the body, or -1 when it cannot be
 * identified — because the user has edited it, or because the body holds a
 * second block just like it and ours is no longer where it was put.
 *
 * The placement says which copy is ours when there are several: above a quote
 * it is the first, below the text the last. That alone is a guess, though, and
 * guessing wrong would rewrite the user's own words — so in an ambiguous body
 * ours must still be exactly at the edge it was inserted against (nothing but
 * blank lines beyond it) to be touched at all. Failing that the draft simply
 * stops being managed: nothing rewritten, and no second signature added.
 */
function trackedIndex(body: ComposeBody, mark: SignatureMark): number {
  const [haystack, needle] = body.rich ? [body.html, mark.html] : [body.text, mark.text]
  if (!needle) return -1
  const matches = blockMatches(haystack, needle, body.rich)
  if (matches.length === 0) return -1

  const index = mark.placement === 'aboveQuote' ? matches[0] : matches[matches.length - 1]
  if (matches.length === 1) return index

  const edge = mark.placement === 'aboveQuote' ? haystack.slice(0, index) : haystack.slice(index + needle.length)
  return isBlankFragment(edge, body.rich) ? index : -1
}

/**
 * Every position where `needle` sits in `haystack` as a block of its own.
 *
 * In plaintext that means whole lines, which is what tells an untouched
 * signature apart from one the user has written into: "Ping" must not match
 * inside "Ping, but edited". In HTML the same markup can appear nested inside
 * the user's own content — quoting the signature inside a blockquote, say, puts
 * a byte-identical `<p>Ping</p>` in the body — so a match only counts when it
 * begins at a top-level block and covers whole blocks of the document.
 */
function blockMatches(haystack: string, needle: string, rich: boolean): number[] {
  if (rich) return richBlockMatches(haystack, needle)
  const out: number[] = []
  let index = haystack.indexOf(needle)
  while (index >= 0) {
    const end = index + needle.length
    if ((index === 0 || haystack[index - 1] === '\n') && (end === haystack.length || haystack[end] === '\n')) {
      out.push(index)
    }
    index = haystack.indexOf(needle, index + 1)
  }
  return out
}

/** Offsets where `needle` starts a run of whole top-level blocks of `html`. */
function richBlockMatches(html: string, needle: string): number[] {
  const blocks = topLevelBlocks(html)
  // A body the DOM cannot round-trip (an older tab, hand-edited content) is not
  // one to guess at: no match means the signature is simply left alone.
  if (blocks.join('') !== html) return []
  const out: number[] = []
  let offset = 0
  const needleBlocks = topLevelBlocks(needle)
  if (needleBlocks.join('') !== needle || needleBlocks.some(isContainerBlock)) return []
  for (const block of blocks) {
    if (
      !isContainerBlock(block) &&
      html.startsWith(needle, offset) &&
      endsOnBlockBoundary(blocks, offset, needle.length)
    ) {
      out.push(offset)
    }
    offset += block.length
  }
  return out
}

function isContainerBlock(html: string): boolean {
  const doc = new DOMParser().parseFromString(html, 'text/html')
  const element = doc.body.firstElementChild
  return !!element?.querySelector(
    ':scope > p, :scope > div, :scope > blockquote, :scope > ul, :scope > ol, :scope > table',
  )
}

/** Whether a match starting at a block boundary also ends on one. */
function endsOnBlockBoundary(blocks: string[], start: number, length: number): boolean {
  let offset = 0
  for (const block of blocks) {
    offset += block.length
    if (offset === start + length) return true
    if (offset > start + length) return false
  }
  return false
}

/**
 * The document's top-level blocks, as the markup that produced them. The
 * composer's HTML is a flat sequence of blocks (tiptap's schema has no
 * top-level text), so joining these reproduces the original string.
 */
function topLevelBlocks(html: string): string[] {
  if (!html) return []
  const doc = new DOMParser().parseFromString(html, 'text/html')
  return Array.from(doc.body.childNodes).map((node) =>
    node.nodeType === Node.ELEMENT_NODE ? (node as Element).outerHTML : (node.textContent ?? ''),
  )
}

/** Whether a fragment holds nothing but blank lines (or empty paragraphs). */
function isBlankFragment(fragment: string, rich: boolean): boolean {
  return (rich ? fragment.split(RICH_SEPARATOR).join('') : fragment).trim() === ''
}

/**
 * Rejoin a plaintext body after cutting the signature out of it, closing the
 * blank line that separated it. Only the seam is touched: blank lines elsewhere
 * are the user's text (or a quote's), and rewriting those is not our business.
 */
function joinAcrossRemoval(prefix: string, suffix: string): string {
  const head = prefix.replace(/\n+$/, '')
  const tail = suffix.replace(/^\n+/, '')
  // A signature above a quote sat under a blank line meant for typing; that
  // line is not part of the signature, so it stays.
  if (!head) return tail ? `\n\n${tail}` : ''
  return tail ? `${head}\n\n${tail}` : head
}

/**
 * What a body this app did not just compose (a reopened draft, "Edit as New
 * Message") knows about the account's signature: tracked when the body ends in
 * it exactly as the composer inserts it below the text (in a rich body, with or
 * without the empty paragraph above it), unmanaged (`undefined`) otherwise. Only that position is recognised: a signature with anything after
 * it (a quote, a forward) could not be switched back on in the same place.
 */
export function trailingSignatureTracking(body: ComposeBody, signature: Signature): SignatureTracking {
  if (!signature.html) return undefined
  const tracked = trailingTrackingOf(body, signature)
  if (tracked || body.rich) return tracked
  // A draft switched from rich to plaintext holds the signature as that
  // conversion wrote it (`htmlToText`: a blank line between paragraphs), which
  // is also the text its tracking held then (see the composer's toggleRich).
  const converted = inertHtmlToText(signature.html).trim()
  return converted && converted !== signature.text
    ? trailingTrackingOf(body, { ...signature, text: converted })
    : undefined
}

function trailingTrackingOf(body: ComposeBody, signature: Signature): SignatureTracking {
  const mark: SignatureMark = { ...signature, placement: 'belowText' }
  // Blank lines (empty paragraphs) after the signature are not content.
  const trimmed = body.rich
    ? { ...body, html: body.html.replace(/(<p><\/p>)+$/, '') }
    : { ...body, text: body.text.replace(/\n+$/, '') }
  const removed = bodyWithSwappedSignature(trimmed, mark, { html: '', text: '' })
  if (removed.tracking === undefined) return undefined
  const restored = bodyWithSignature(removed.body, signature, 'belowText')
  // In a rich draft the empty paragraph inserted above the signature is where
  // a new message's first words go, so a saved one often has none left.
  const same = trimmed.rich
    ? restored.html === trimmed.html ||
      restored.html.replace(/^<p><\/p>/, '') === trimmed.html ||
      removed.body.html + signature.html === trimmed.html
    : restored.text === trimmed.text || restored.text.replace(/^\n+/, '') === trimmed.text
  return same ? mark : undefined
}

/** Where the composer's signature switch stands for a body and its tracking. */
export type SignatureSwitch = 'on' | 'off' | 'unmanaged'

/**
 * What a reopened draft knows about the account's signature. A draft only
 * says what it holds, not what the switch was, so three cases are told apart
 * by what is in the body:
 *
 *   ends in it, as inserted    tracked: the switch is on
 *   holds no trace of it       the draft was saved with it off: off, switchable
 *   holds part of it           an edited or older copy: unmanaged, so switching
 *                              it on can't put a second one under it
 *
 * A trace is a whole line of the signature, or one of its images, outside a
 * quote. An older signature that shares no line with the current one can't be
 * told from none: switching that on adds the current one below it.
 *
 * A body holding a forwarded message stays unmanaged whatever else it holds:
 * a signature belongs above the forwarded message, and "below the text" of a
 * reopened forward is under it.
 */
export function reopenedSignatureTracking(body: ComposeBody, signature: Signature): SignatureTracking {
  return reopenedSignatureTrackingAmong(body, [signature])
}

/**
 * `reopenedSignatureTracking` for an account with several signatures: the
 * draft is tracked when it ends in any of them, and unmanaged when it holds a
 * trace of any.
 */
export function reopenedSignatureTrackingAmong(body: ComposeBody, signatures: Signature[]): SignatureTracking {
  const candidates = signatures.filter((signature) => signature.html)
  if (candidates.length === 0) return undefined
  // Before the trailing check: a forward of my own message ends in my
  // signature, and that one is the forwarded message's, not this draft's.
  if ((body.rich ? body.html : body.text).includes(FORWARDED_MESSAGE_MARKER)) return undefined
  for (const signature of candidates) {
    const trailing = trailingSignatureTracking(body, signature)
    if (trailing) return trailing
  }
  return candidates.some((signature) => hasSignatureTrace(body, signature)) ? undefined : optedOutMark('belowText')
}

/** The line that opens a forwarded message in a body this app composed. */
export const FORWARDED_MESSAGE_MARKER = '---------- Forwarded message ---------'

/**
 * A saved quick reply's text for the box, and where its signature switch
 * stands (see `reopenedSignatureTracking`): on with the signature taken off
 * when the draft ends in it, off when none of it is there, and unmanaged, the
 * text left as saved, when an edited or older copy is.
 */
export function quickReplyDraftSignature(
  body: string,
  signatureText: string,
  /** The signature's HTML, to also recognise it as the full composer writes it into a plaintext draft. */
  signatureHtml = '',
): { text: string; state: SignatureSwitch } {
  const { text, state } = quickReplyDraftSignatureAmong(body, [{ html: signatureHtml, text: signatureText }])
  return { text, state }
}

/**
 * `quickReplyDraftSignature` for an account with several signatures: on, with
 * the one it ends in (`index` into `signatures`) taken off; else off or
 * unmanaged as for one.
 */
export function quickReplyDraftSignatureAmong(
  body: string,
  signatures: Signature[],
): { text: string; state: SignatureSwitch; index?: number } {
  for (const [index, signature] of signatures.entries()) {
    // A draft switched from rich to plaintext in the full composer holds the
    // signature with a blank line between its paragraphs (`htmlToText`). It is
    // the same signature: taken off, and sent again in the quick reply's form.
    const converted = signature.text && signature.html ? inertHtmlToText(signature.html).trim() : ''
    for (const candidate of [signature.text, converted]) {
      const text = textWithoutTrailingSignature(body, candidate)
      if (text !== null) return { text, state: 'on', index }
    }
  }
  const traced = signatures.some((signature) =>
    hasSignatureTrace({ rich: false, html: '', text: body }, { html: '', text: signature.text }),
  )
  return { text: body, state: traced ? 'unmanaged' : 'off' }
}

/** Whether any whole line or image of the signature is in the body, quotes aside. */
function hasSignatureTrace(body: ComposeBody, signature: Signature): boolean {
  const lines = new Set(
    signature.text
      .split('\n')
      .map((line) => line.trim())
      .filter(Boolean),
  )
  const unquoted = body.rich ? withoutBlockquotes(body.html) : body.text
  const text = body.rich ? signatureToText(unquoted) : unquoted
  if (text.split('\n').some((line) => lines.has(line.trim()))) return true
  if (!body.rich) return false
  return imageSources(signature.html).some((src) => imageSources(unquoted).includes(src))
}

function withoutBlockquotes(html: string): string {
  const doc = new DOMParser().parseFromString(html, 'text/html')
  for (const quote of Array.from(doc.querySelectorAll('blockquote'))) quote.remove()
  return doc.body.innerHTML
}

function imageSources(html: string): string[] {
  const doc = new DOMParser().parseFromString(html, 'text/html')
  return Array.from(doc.querySelectorAll('img')).flatMap((img) => {
    const src = img.getAttribute('src')
    return src ? [src] : []
  })
}

/**
 * The composer's signature switch: on while the tracked signature is in the
 * body as inserted, off when the draft deliberately has none, and unmanaged
 * when the body's signature is not this app's to take out (a reopened draft
 * whose signature wasn't recognised, or one the user has written into).
 */
export function signatureSwitch(body: ComposeBody, tracking: SignatureTracking): SignatureSwitch {
  if (tracking === undefined) return 'unmanaged'
  if (!tracking?.html) return 'off'
  return bodyWithSwappedSignature(body, tracking, { html: '', text: '' }).tracking === undefined ? 'unmanaged' : 'on'
}

/**
 * The body with its signature switched on or off, through the same swap as a
 * change of From account: off takes the tracked signature out, on puts the
 * account's signature back where this draft's goes. Null when the body's
 * signature can't be switched (see `signatureSwitch`).
 */
export function switchedSignature(
  body: ComposeBody,
  tracking: SignatureTracking,
  signature: Signature,
  on: boolean,
): { body: ComposeBody; tracking: SignatureTracking } | null {
  if (signatureSwitch(body, tracking) === 'unmanaged') return null
  if (!on) {
    if (!tracking?.html) return null
    const at = trackedIndex(body, tracking)
    const swapped = bodyWithSwappedSignature(body, tracking, { html: '', text: '' })
    if (at < 0 || swapped.tracking === undefined) return null
    // What follows the signature, as the removal leaves it in the body.
    const after = body.rich
      ? body.html.slice(at + tracking.html.length)
      : body.text.slice(at + tracking.text.length).replace(/^\n+/, '')
    const restoreBefore = isBlankFragment(after, body.rich) ? undefined : after
    return { body: swapped.body, tracking: optedOutMark(tracking.placement, restoreBefore) }
  }
  const placement = tracking?.placement ?? 'belowText'
  if (!signature.html) return { body, tracking: noSignatureMark(placement) }
  return {
    body:
      bodyWithSignatureBefore(body, signature, tracking?.restoreBefore) ??
      bodyWithSignature(body, signature, placement),
    tracking: { ...signature, placement },
  }
}

/**
 * A switched-off mark after its body changed format (rich to plaintext or
 * back): what followed the signature goes through the same conversion as the
 * body, so switching back on still finds it. Dropped when the converted body
 * doesn't end in it, which leaves the placement to decide.
 */
export function withConvertedRestoreAnchor(
  mark: SignatureMark,
  converted: string,
  convert: (tail: string) => string,
): SignatureMark {
  if (!mark.restoreBefore) return mark
  const { restoreBefore, ...rest } = mark
  const tail = convert(restoreBefore)
  return tail && converted.endsWith(tail) ? { ...rest, restoreBefore: tail } : rest
}

/**
 * A mark after `tail` (an unfolded quote) was added to the end of its body.
 * With the signature switched off, that is what it goes back above; a mark
 * that already remembers its place, or holds a signature, is left as it is.
 */
export function withRestoreAnchor(tracking: SignatureTracking, tail: string): SignatureTracking {
  if (!tracking?.optedOut || tracking.html || tracking.restoreBefore || !tail) return tracking
  return { ...tracking, restoreBefore: tail }
}

/**
 * The body with the signature put back above `tail`, the content that followed
 * it when it was switched off. Null when the body no longer ends in that
 * content (it was edited since), or the body can't carry this signature.
 */
function bodyWithSignatureBefore(
  body: ComposeBody,
  signature: Signature,
  tail: string | undefined,
): ComposeBody | null {
  if (!tail) return null
  if (body.rich) {
    if (!body.html.endsWith(tail)) return null
    const head = body.html.slice(0, -tail.length)
    const separator = head.endsWith(RICH_SEPARATOR) ? '' : RICH_SEPARATOR
    return { ...body, html: `${head}${separator}${signature.html}${tail}` }
  }
  if (!signature.text || !body.text.endsWith(tail)) return null
  const head = body.text.slice(0, -tail.length).replace(/\n+$/, '')
  return { ...body, text: `${head}\n\n${signature.text}\n\n${tail}` }
}

/**
 * A quick reply as it goes out: what the user typed, then the signature under
 * one blank line. Only the join is added: the user's own whitespace is sent
 * exactly as written, so `textWithoutTrailingSignature` gets it back verbatim
 * from a saved draft. A box with nothing typed (an attachment-only reply) sends
 * the signature alone.
 */
export function textWithTrailingSignature(text: string, signatureText: string): string {
  if (!signatureText) return text
  if (!text.trim()) return signatureText
  return `${text}\n\n${signatureText}`
}

/**
 * The text of a saved plaintext draft without its signature, or null when the
 * draft doesn't end in it. Only an exact copy that is the draft's last block
 * counts: one with text after it (a quote) or written into is the user's, and
 * a draft with no recognisable signature is left alone. Adding the signature
 * back on send then never gives a draft a second one.
 */
export function textWithoutTrailingSignature(body: string, signatureText: string): string | null {
  if (!signatureText) return null
  // A blank line a server or client appended after the signature is not text.
  const text = body.replace(/\n+$/, '')
  if (text === signatureText) return ''
  const join = `\n\n${signatureText}`
  return text.endsWith(join) ? text.slice(0, -join.length) : null
}

/** The empty paragraph that separates the signature from the body above it. */
const RICH_SEPARATOR = '<p></p>'

/** Place a signature in a draft body, leaving a blank line for the cursor. */
export function bodyWithSignature(
  body: ComposeBody,
  signature: Signature,
  placement: SignaturePlacement = 'belowText',
): ComposeBody {
  if (!signature.html) return body
  if (body.rich) {
    const html =
      placement === 'aboveQuote'
        ? `${RICH_SEPARATOR}${signature.html}${body.html}`
        : `${body.html}${RICH_SEPARATOR}${signature.html}`
    return { ...body, html }
  }
  const signatureText = signature.text
  if (!signatureText) return body
  if (!body.text.trim()) return { ...body, text: `\n\n${signatureText}` }
  // Only the blank line at the join is this function's business: whitespace the
  // user (or a quote) put elsewhere in the body stays exactly as it is.
  const text =
    placement === 'aboveQuote'
      ? `\n\n${signatureText}\n\n${body.text.replace(/^\n+/, '')}`
      : `${body.text.replace(/\n+$/, '')}\n\n${signatureText}`
  return { ...body, text }
}
