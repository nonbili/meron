import { findBareUrls } from '../../lib/linkify'

// Links in a plain-text body (the quick reply, the full composer in plain
// mode). Plain text can't carry a link under a label, so linking selected text
// writes the address after it, `label (https://…)`, which reads the same to
// every recipient and which their mail app turns into a link.

/** The clipboard text when it is one web address and nothing else, of the
 *  kinds mail readers (Meron's among them) find in plain text. */
export function singleUrl(text: string): string | null {
  const url = text.trim()
  // Read whole by the linkifier the sent mail goes through, not cut short.
  const found = findBareUrls(url)
  return found.length === 1 && found[0].start === 0 && found[0].end === url.length ? url : null
}

/** An address typed into the link dialog, with `https://` put before a bare
 *  host (`example.com/docs`) so readers find it. */
export function normalizeLinkUrl(url: string): string {
  // A scheme has no dot, so `example.com:8443` reads as a host and port.
  return /^(?:[a-z][a-z0-9+-]*:|www\.)/i.test(url) ? url : `https://${url}`
}

/** The text a selection becomes when linked to `url`, labelled with the
 *  selection or the text given in its place. Spaces around the label stay
 *  outside the brackets; a label that is the address itself, or none, leaves
 *  just the address. */
export function plainLinkText(selected: string, url: string): string {
  const label = selected.trim()
  const start = selected.indexOf(label)
  const linked = !label || label === url ? url : `${label} (${url})`
  return selected.slice(0, start) + linked + selected.slice(start + label.length)
}

/** Replace `from..to` of a text field with `text`, as typing would: through
 *  the editing command where the webview has it, so undo takes it back and a
 *  controlled field hears of it from its input event. */
export function replaceFieldText(field: HTMLTextAreaElement, from: number, to: number, text: string, caret: number) {
  field.focus()
  field.setSelectionRange(from, to)
  if (!document.execCommand?.('insertText', false, text)) {
    // Written through the prototype's setter, past the one React puts on the
    // field to track its value, so the input event reads as a change.
    const value = field.value.slice(0, from) + text + field.value.slice(to)
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')?.set?.call(field, value)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  }
  field.setSelectionRange(caret, caret)
}

/** Link the field's selection to `url`, labelled `label` (the selection by
 *  default), or with nothing selected, write the label and address at the
 *  caret. The caret ends after the address, ahead of any space that followed
 *  the label. */
export function linkFieldSelection(
  field: HTMLTextAreaElement,
  url: string,
  selection = currentSelection(field),
  label?: string,
) {
  const selected = field.value.slice(selection.from, selection.to)
  // A label given in place of the selection keeps the spaces selected around
  // it, which part it from the words beyond.
  const inner = selected.trim()
  const start = selected.indexOf(inner)
  let text =
    selected.slice(0, start) + plainLinkText((label ?? inner).trim(), url) + selected.slice(start + inner.length)
  // Written at the caret, it would run into the words around it.
  if (!selected.trim()) {
    text = text.trim()
    if (/\S$/.test(field.value.slice(0, selection.from))) text = ` ${text}`
    if (/^\S/.test(field.value.slice(selection.to))) text = `${text} `
  }
  replaceFieldText(field, selection.from, selection.to, text, selection.from + text.trimEnd().length)
}

export function currentSelection(field: HTMLTextAreaElement) {
  return { from: field.selectionStart, to: field.selectionEnd }
}
