import { createDocument, getSchema } from '@tiptap/core'
import { DOMSerializer, type Schema } from '@tiptap/pm/model'
import { StarterKit } from '@tiptap/starter-kit'
import { ComposerTextStyle, type ComposerTextStyleOptions } from '../../lib/composerTextStyle'
import { ResizableImage } from './composerImage'
import { ComposerLink } from './composerLink'

/**
 * The extensions that make up the document of the message editor and the
 * signature editor, in this order: the order of the marks decides how they nest
 * when serialized, so both editors and `asComposerHtml` must share it.
 */
export function composerContentExtensions(textStyle: Partial<ComposerTextStyleOptions> = {}) {
  return [
    StarterKit.configure({ link: false }),
    ComposerTextStyle.configure(textStyle),
    ComposerLink.configure({ openOnClick: false }),
    // No HTMLAttributes: the node view does the styling on screen, and class
    // names would only go out in the mail, meaning nothing to its recipient.
    ResizableImage.configure({ allowBase64: true }),
  ]
}

let schema: Schema | null = null
const cache = new Map<string, string>()
const CACHE_SIZE = 32

/**
 * HTML as the message editor writes it back: parsed with its schema and
 * serialized as `editor.getHTML()` does, through the DOM of the webview it runs
 * in. A signature is tracked in a draft by its exact markup, and one that did
 * not come out of the editor (written through MCP, or by hand) reads back
 * differently after the first keystroke: marks nest in the schema's order, and
 * the browser rewrites inline styles (`#365486` as `rgb(54, 84, 134)`).
 *
 * Serialized into an inert document, not the live one `getHTML` uses: an
 * `<img>` made there fetches its source even detached, and this runs for
 * signatures that are never shown in a rich editor (see `inertHtmlToText`).
 * Parsing is inert already, through `DOMParser`.
 */
export function asComposerHtml(html: string): string {
  if (!html) return html
  const hit = cache.get(html)
  if (hit !== undefined) return hit
  schema ??= getSchema(composerContentExtensions())
  const doc = document.implementation.createHTMLDocument('')
  const container = doc.createElement('div')
  container.append(
    DOMSerializer.fromSchema(schema).serializeFragment(createDocument(html, schema).content, { document: doc }),
  )
  const out = container.innerHTML
  if (cache.size >= CACHE_SIZE) cache.delete(cache.keys().next().value!)
  cache.set(html, out)
  return out
}
