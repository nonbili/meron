import { createDocument, type Editor } from '@tiptap/core'
import type { ComposerAttachment } from '../../types'
import { invoke } from '../../lib/bridge'
import { isLinuxPlatform } from '../../lib/platform'
import { linkifyTextNodes } from '../../lib/linkify'

// WebKitGTK can omit image files from paste events. Other platforms use those
// events directly so script clipboard reads don't trigger a Paste prompt.
export function needsClipboardImageFallback(): boolean {
  return isLinuxPlatform(navigator.userAgent, navigator.platform)
}

export function textToHtml(text: string): string {
  if (!text.trim()) return ''
  return text
    .split(/\n{2,}/)
    .map(
      (para) =>
        `<p>${para
          .split('\n')
          .map((line) => line.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;'))
          .join('<br>')}</p>`,
    )
    .join('')
}

export const createInlineId = () => `meron-image-${Date.now()}-${Math.random().toString(36).substring(2, 9)}@meron`

// The composer renders rich formatting (blockquotes, code, links) purely through
// Meron's stylesheet. Receiving clients don't have that CSS, so we bake the
// equivalent styles into inline `style` attributes before sending/saving. Uses
// concrete colors since CSS custom properties don't resolve in email clients.
const RICH_INLINE_STYLES: Record<string, string> = {
  blockquote: 'border-left: 3px solid #d1d5db; padding-left: 0.9em; margin: 0.6em 0; color: #6b7280;',
  a: 'color: #2563eb; text-decoration: underline;',
  code: 'background: rgba(127, 127, 127, 0.16); border-radius: 4px; padding: 0.1em 0.3em; font-size: 0.9em;',
}

// `linkify` wraps bare URLs the editor's autolink left as text (one ending a
// paragraph, say) in links. Only for a send: a saved draft keeps the body as the
// editor wrote it, or a signature holding a URL would not be recognised in it.
export function inlineRichStyles(html: string, { linkify = false } = {}): string {
  if (!html) return html
  const parser = new DOMParser()
  const doc = parser.parseFromString(html, 'text/html')
  if (linkify) linkifyTextNodes(doc.body)
  for (const [selector, style] of Object.entries(RICH_INLINE_STYLES)) {
    for (const el of Array.from(doc.querySelectorAll(selector))) {
      // Preserve any existing inline styles; only prepend our defaults.
      const existing = el.getAttribute('style')
      el.setAttribute('style', existing ? `${style} ${existing}` : style)
    }
  }
  return doc.body.innerHTML
}

/**
 * A saved body without the styles `inlineRichStyles` put on it when it was
 * saved. The editor drops them anyway, and until it does they keep the body
 * from reading as the editor wrote it: a signature holding a link would not
 * be recognised in a reopened draft. Styles of any other origin are kept.
 */
export function withoutInlineRichStyles(html: string): string {
  if (!html.includes('style=')) return html
  const doc = new DOMParser().parseFromString(html, 'text/html')
  for (const [selector, style] of Object.entries(RICH_INLINE_STYLES)) {
    for (const el of Array.from(doc.querySelectorAll(selector))) {
      let rest = el.getAttribute('style') ?? ''
      if (!rest.startsWith(style)) continue
      // A draft saved more than once without an edit carries them repeated.
      while (rest.startsWith(style)) rest = rest.slice(style.length).trimStart()
      if (rest) el.setAttribute('style', rest)
      else el.removeAttribute('style')
    }
  }
  return doc.body.innerHTML
}

function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onloadend = () => {
      const dataUrl = reader.result as string
      const base64Data = dataUrl.split(',')[1]
      resolve(base64Data)
    }
    reader.onerror = reject
    reader.readAsDataURL(blob)
  })
}

const IMAGE_MIME_BY_EXTENSION: Record<string, string> = {
  png: 'image/png',
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  gif: 'image/gif',
  webp: 'image/webp',
  svg: 'image/svg+xml',
  bmp: 'image/bmp',
  avif: 'image/avif',
  tif: 'image/tiff',
  tiff: 'image/tiff',
  ico: 'image/x-icon',
  heic: 'image/heic',
}

/** The media key an image source names: `/media/<key>`, also spelled out with
 *  the page's own origin. */
export function mediaKeyOf(src: string): string | null {
  let path = src
  if (/^https?:/i.test(src)) {
    try {
      const url = new URL(src)
      if (url.origin !== window.location.origin) return null
      path = url.pathname
    } catch {
      return null
    }
  }
  if (!path.startsWith('/media/')) return null
  let key: string
  try {
    key = decodeURIComponent(path.slice('/media/'.length).split(/[?#]/)[0])
  } catch {
    // A malformed escape names no file.
    return null
  }
  return key && !key.split('/').includes('..') ? key : null
}

// Rewrite the body's <img> tags into cid: references and collect the matching
// inline attachments. Data-URL and fetchable images become new attachments;
// already-cid images are kept; remote http(s) images are left untouched. Returns
// the cid-ified html plus attachments pruned to those still referenced.
export async function prepareInlineImages(html: string, initialAttachments: ComposerAttachment[]) {
  const parser = new DOMParser()
  const doc = parser.parseFromString(html, 'text/html')
  const imgs = Array.from(doc.querySelectorAll('img'))
  if (imgs.length === 0) return { html, attachments: initialAttachments }

  const attachments = [...initialAttachments]
  const usedInlineIds = new Set<string>()

  for (const img of imgs) {
    const src = img.getAttribute('src')
    if (!src) continue

    if (src.startsWith('cid:')) {
      const cid = src.slice(4)
      usedInlineIds.add(cid)
      continue
    }

    // A file in the media folder: the composer's own, a draft's, or one quoted
    // from a received message. It goes out by its key, never read back here.
    const key = mediaKeyOf(src)
    if (key) {
      const existing = attachments.find((a) => a.key === key)
      if (existing) {
        existing.inlineId ||= createInlineId()
        img.setAttribute('src', `cid:${existing.inlineId}`)
        usedInlineIds.add(existing.inlineId)
      } else {
        const name = key.slice(key.lastIndexOf('/') + 1)
        const ext = name.includes('.') ? name.slice(name.lastIndexOf('.') + 1).toLowerCase() : ''
        const inlineId = createInlineId()
        attachments.push({
          id: `${Date.now()}-${Math.random().toString(36).substring(2, 9)}`,
          filename: `inline-image-${Date.now()}-${Math.random().toString(36).substring(2, 5)}${ext ? `.${ext}` : ''}`,
          // Unknown here, Go tells it from the file (sidecarAttachments).
          mime: IMAGE_MIME_BY_EXTENSION[ext] ?? '',
          size: 0,
          key,
          inlineId,
        })
        img.setAttribute('src', `cid:${inlineId}`)
        usedInlineIds.add(inlineId)
      }
      continue
    }

    if (src.startsWith('http://') || src.startsWith('https://')) {
      continue
    }

    let mime = ''
    let base64Data = ''
    let size = 0

    if (src.startsWith('data:')) {
      const parts = src.split(',')
      if (parts.length >= 2) {
        const meta = parts[0]
        base64Data = parts[1]
        mime = meta.split(';')[0].slice(5)
        size = Math.floor((base64Data.length * 3) / 4)
      }
    } else if (
      !src.startsWith('http://') &&
      !src.startsWith('https://') &&
      !src.startsWith('cid:') &&
      !src.startsWith('data:')
    ) {
      try {
        const response = await fetch(src)
        const blob = await response.blob()
        mime = blob.type
        size = blob.size
        base64Data = await blobToBase64(blob)
      } catch (e) {
        console.error('Failed to fetch inline image from URL:', src, e)
        continue
      }
    }

    if (base64Data) {
      let existing = attachments.find((a) => !a.key && a.data === base64Data)
      if (existing) {
        if (!existing.inlineId) {
          existing.inlineId = createInlineId()
        }
        img.setAttribute('src', `cid:${existing.inlineId}`)
        usedInlineIds.add(existing.inlineId)
      } else {
        const ext = mime.startsWith('image/') ? mime.slice(6) : 'png'
        const filename = `inline-image-${Date.now()}-${Math.random().toString(36).substring(2, 5)}.${ext}`
        const inlineId = createInlineId()
        const newAtt: ComposerAttachment = {
          id: `${Date.now()}-${Math.random().toString(36).substring(2, 9)}`,
          filename,
          mime: mime || 'image/png',
          size: size || base64Data.length,
          data: base64Data,
          inlineId,
        }
        attachments.push(newAtt)
        img.setAttribute('src', `cid:${inlineId}`)
        usedInlineIds.add(inlineId)
      }
    }
  }

  return {
    html: doc.body.innerHTML,
    attachments: attachments.filter((att) => !att.inlineId || usedInlineIds.has(att.inlineId)),
  }
}

export function extractClipboardImages(data: DataTransfer | null): File[] {
  if (!data) return []
  const out: File[] = []
  const seen = new Set<File>()

  const add = (file: File | null) => {
    if (!file || !file.type.toLowerCase().startsWith('image/') || seen.has(file)) return
    seen.add(file)
    out.push(file)
  }

  if (data.files && data.files.length > 0) {
    for (let i = 0; i < data.files.length; i++) add(data.files[i])
  }
  // Both lists can expose the same image as distinct File objects. Use items
  // only as a fallback, not as a second source for the same transfer.
  if (out.length > 0) return out
  if (data.items) {
    for (let i = 0; i < data.items.length; i++) {
      const item = data.items[i]
      if (item.kind === 'file' && item.type.toLowerCase().startsWith('image/')) {
        add(item.getAsFile())
      }
    }
  }
  return out
}

export function clipboardHasImageMarkup(data: DataTransfer | null): boolean {
  if (!data) return false
  const types = Array.from(data.types ?? []).map((type) => type.toLowerCase())
  if (types.some((type) => type.startsWith('image/'))) return true
  if (!types.includes('text/html')) return false
  return /<img[\s>]/i.test(data.getData('text/html'))
}

export async function readClipboardImages(): Promise<File[]> {
  if (!navigator.clipboard?.read) return []
  const items = await navigator.clipboard.read()
  const images: File[] = []
  for (const item of items) {
    const imgType = item.types.find((type) => type.toLowerCase().startsWith('image/'))
    if (!imgType) continue
    const blob = await item.getType(imgType)
    const ext = imgType.split('/')[1] || 'png'
    images.push(new File([blob], `pasted-image-${Date.now()}.${ext}`, { type: imgType }))
  }
  return images
}

/** A clipboard image Go read and put in the media folder. */
export type NativeClipboardImage = {
  filename: string
  mime: string
  size: number
  key: string
  digest: string
}

export async function readNativeClipboardImage(): Promise<NativeClipboardImage | null> {
  const image = await invoke<NativeClipboardImage | null>('composer.readClipboardImage', { stage: true })
  if (
    !image ||
    typeof image.filename !== 'string' ||
    !image.filename ||
    typeof image.mime !== 'string' ||
    !image.mime.startsWith('image/') ||
    !Number.isSafeInteger(image.size) ||
    image.size <= 0 ||
    typeof image.key !== 'string' ||
    !image.key
  ) {
    return null
  }
  return image
}

/**
 * Make the editor's document `html` by replacing only the part that differs,
 * outside the undo history. For a change the app makes to the body (the
 * signature switch): replacing the whole document would leave nothing typed
 * before it undoable, and a step in the history would let Undo bring back a
 * signature the draft's tracking says is gone.
 */
export function replaceEditorContentDiff(editor: Editor, html: string) {
  const current = editor.state.doc
  const next = createDocument(html, editor.schema, editor.options.parseOptions)
  const start = current.content.findDiffStart(next.content)
  if (start === null) return
  let { a: endCurrent, b: endNext } = current.content.findDiffEnd(next.content)!
  // The same content on both sides of the change (a repeated paragraph) makes
  // the two ends overlap the start: widen them back out.
  const overlap = start - Math.min(endCurrent, endNext)
  if (overlap > 0) {
    endCurrent += overlap
    endNext += overlap
  }
  const tr = editor.state.tr.replace(start, endCurrent, next.slice(start, endNext))
  editor.view.dispatch(tr.setMeta('addToHistory', false).setMeta('preventUpdate', true))
}
