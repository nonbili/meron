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

/** The text a selection becomes when linked to `url`. Spaces selected around
 *  the label stay outside the brackets. */
export function plainLinkText(selected: string, url: string): string {
  const label = selected.trim()
  if (!label) return url
  const start = selected.indexOf(label)
  return `${selected.slice(0, start)}${label} (${url})${selected.slice(start + label.length)}`
}

/** Replace `from..to` of a text field with `text`, as typing would: through
 *  the editing command where the webview has it, so undo takes it back and a
 *  controlled field hears of it from its input event. The caret ends after
 *  the address, ahead of any space that followed the label. */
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

/** Link the field's selection to `url`, or with nothing selected, write the
 *  address at the caret. */
export function linkFieldSelection(field: HTMLTextAreaElement, url: string, selection = currentSelection(field)) {
  const selected = field.value.slice(selection.from, selection.to)
  let text = plainLinkText(selected, url)
  // A bare address written against a word would run into it.
  if (!selected.trim()) {
    if (/\S$/.test(field.value.slice(0, selection.from))) text = ` ${text}`
    if (/^\S/.test(field.value.slice(selection.to))) text = `${text} `
  }
  const trailing = selected.length - selected.trimEnd().length
  const caret = selection.from + (selected.trim() ? text.length - trailing : text.trimEnd().length)
  replaceFieldText(field, selection.from, selection.to, text, caret)
}

export function currentSelection(field: HTMLTextAreaElement) {
  return { from: field.selectionStart, to: field.selectionEnd }
}
