// Folding my own signature away in the conversation, with the quote fold (see
// quoteFold): a bubble sits under every other message I sent, each ending in the
// same lines. Only my own messages, and only the sending account's current
// signature, matched exactly as the message's last block: other people's
// signatures have no reliable edge, and a guess would hide what they wrote.
// Nothing is removed; the fold's toggle shows it again.

import { useValue } from '@legendapp/state/react'
import type { Message } from '../../types'
import { accounts$ } from '../../states/accounts'
import { settings$ } from '../../states/settings'
import { resolveSignature, signatureToText, textWithoutTrailingSignature } from '../../lib/signature'
import { inertHtmlToText } from '../../lib/html'

/**
 * My signature as plain text when `message` is one I sent, else ''. That
 * includes the bubble shown while it is being sent: only its Sent copy is
 * marked outgoing, but a local send status is set on my own sends alone, and
 * without it the signature would show until the Sent copy replaced the bubble.
 */
export function ownSignatureText(message: Message): string {
  if (!message.outgoing && !message.send_status) return ''
  const account = accounts$.get().find((acc) => acc.id === message.account_id)
  if (!account) return ''
  return signatureToText(resolveSignature(account, settings$.signature.get()))
}

/**
 * `ownSignatureText` for a component. Every bubble in a thread reads it, so it
 * renders again only when this text changes, not on every change to an account.
 */
export function useOwnSignatureText(message: Message): string {
  return useValue(() => ownSignatureText(message))
}

/**
 * My signature as the full composer writes it into a plain body: `htmlToText`
 * puts a blank line between paragraphs where `signatureToText` (the quick
 * reply's form) puts a line break, so a signature of several paragraphs reads
 * differently in the two. '' when the message isn't mine.
 */
export function ownSignatureComposerText(message: Message): string {
  if (!message.outgoing && !message.send_status) return ''
  const account = accounts$.get().find((acc) => acc.id === message.account_id)
  if (!account) return ''
  return inertHtmlToText(resolveSignature(account, settings$.signature.get())).replace(/^\n+|\s+$/g, '')
}

/** `ownSignatureComposerText` for a component (see `useOwnSignatureText`). */
export function useOwnSignatureComposerText(message: Message): string {
  return useValue(() => ownSignatureComposerText(message))
}

/**
 * Where a plain body's fold starts once my signature folds with it: at the
 * signature when it is the last block above the quote (or of the message),
 * else where the quote starts. A message that is nothing but the signature
 * keeps it in view.
 */
export function foldStartWithOwnSignature(
  body: string,
  quoteStart: number | null | undefined,
  signatureText: string,
  /** The same signature in the full composer's plain form, when it differs. */
  composerSignatureText = '',
): number | null | undefined {
  const hasQuote = !!quoteStart && quoteStart > 0 && quoteStart < body.length
  const reply = hasQuote ? body.slice(0, quoteStart!) : body
  for (const signature of [signatureText, composerSignatureText]) {
    if (!signature) continue
    const text = textWithoutTrailingSignature(reply, signature)
    if (text === null) continue
    return text.trim() ? text.length : quoteStart
  }
  return quoteStart
}
