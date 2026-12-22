// Finding my signature in a bubble's HTML document (see ownSignatureFold). Apart
// from it because this part runs inside the mail's frame, without the app's state.

import { HTML_QUOTE_SELECTOR } from './quoteFold'

const BLOCK_TAGS = new Set(['P', 'DIV', 'LI', 'TR', 'H1', 'H2', 'H3', 'H4', 'H5', 'H6', 'BLOCKQUOTE', 'PRE'])

/** A node's text the way `signatureToText` reads signature HTML: blocks and
 *  `<br>` end lines. */
function rawText(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) return node.textContent ?? ''
  if (node.nodeType !== Node.ELEMENT_NODE) return ''
  const element = node as Element
  if (element.tagName === 'BR' || element.tagName === 'HR') return '\n'
  const inner = Array.from(element.childNodes).map(rawText).join('')
  return BLOCK_TAGS.has(element.tagName) ? `${inner}\n` : inner
}

function linesOf(nodes: Node[]): string {
  return nodes
    .map(rawText)
    .join('')
    .replace(/ /g, ' ')
    .split('\n')
    .map((line) => line.trim())
    .join('\n')
    .replace(/^\n+|\n+$/g, '')
}

const hasImage = (node: Node) =>
  node.nodeType === Node.ELEMENT_NODE && ((node as Element).matches('img') || !!(node as Element).querySelector('img'))

const isBlank = (node: Node) => !linesOf([node]) && !hasImage(node)

/**
 * Mark the blocks of my signature in a bubble's HTML document so they fold
 * with the quote (`data-meron-quote`, which the frame folds and the search
 * unfolds). Only when they end the message, or sit right above its marked
 * quote, and something else is left above them. Returns whether it marked.
 */
export function markOwnSignature(doc: Document, signatureText: string): boolean {
  if (!signatureText || !doc.body) return false
  // A client may wrap the whole message in one element: look inside it.
  let container: Element = doc.body
  for (;;) {
    const children = Array.from(container.childNodes).filter((node) => !isBlank(node))
    const only = children.length === 1 ? children[0] : null
    if (!only || only.nodeType !== Node.ELEMENT_NODE || (only as Element).matches(HTML_QUOTE_SELECTOR)) break
    if (!(only as Element).children.length) break
    container = only as Element
  }

  const nodes = Array.from(container.childNodes)
  const quoteAt = nodes.findIndex(
    (node) =>
      node.nodeType === Node.ELEMENT_NODE &&
      ((node as Element).matches(HTML_QUOTE_SELECTOR) || !!(node as Element).querySelector(HTML_QUOTE_SELECTOR)),
  )
  const above = quoteAt >= 0 ? nodes.slice(0, quoteAt) : nodes

  // Walk up from the end, past blank lines, until the collected blocks read as
  // the signature (a match) or more than it (none).
  let end = above.length
  while (end > 0 && isBlank(above[end - 1])) end -= 1
  for (let start = end - 1; start >= 0; start -= 1) {
    const text = linesOf(above.slice(start, end))
    if (text.length > signatureText.length) return false
    if (text !== signatureText) continue
    // The match is on text alone, which can't tell the signature's own image
    // from a picture the message ends in: one that might be content stays.
    if (above.slice(start, end).some(hasImage)) return false
    // The signature alone is the message: nothing to fold it away from.
    if (!above.slice(0, start).some((node) => !isBlank(node))) return false
    // The blank lines around it go too, or they stay behind as space.
    let from = start
    while (from > 0 && isBlank(above[from - 1])) from -= 1
    const folded = above.slice(from)
    for (const node of folded) {
      if (node.nodeType === Node.ELEMENT_NODE) {
        ;(node as Element).setAttribute('data-meron-quote', '')
      } else if (node.textContent?.trim()) {
        // Loose text can't carry the attribute: wrap it so it folds too.
        const span = doc.createElement('span')
        span.setAttribute('data-meron-quote', '')
        node.parentNode?.replaceChild(span, node)
        span.appendChild(node)
      }
    }
    return true
  }
  return false
}
