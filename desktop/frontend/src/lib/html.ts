/** Rewrite `cid:<inlineId>` image refs to the URLs of the matching composer
 * attachments: their staged file, or a `data:` URL. Used for locally-rendered copies of an outgoing
 * message (the optimistic sent bubble/reader): they never went through the
 * backend's cid-to-`/media/<key>` rewrite, so without this the reader has no
 * way to resolve the refs and shows broken images. */
export function resolveInlineCids(
  html: string,
  attachments: Array<{ inlineId?: string; mime: string; key?: string; data?: string }>,
): string {
  let out = html
  for (const attachment of attachments) {
    if (!attachment.inlineId) continue
    const src = attachment.key ? `/media/${attachment.key}` : `data:${attachment.mime};base64,${attachment.data ?? ''}`
    out = out.split(`cid:${attachment.inlineId}`).join(src)
  }
  return out
}

/** Derive a plaintext fallback from rich-text HTML while preserving visible line breaks. */
export function htmlToText(html: string): string {
  const div = document.createElement('div')
  div.innerHTML = html

  let out = ''
  const paragraphTags = new Set([
    'ADDRESS',
    'ARTICLE',
    'ASIDE',
    'BLOCKQUOTE',
    'DIV',
    'FIGCAPTION',
    'FIGURE',
    'FOOTER',
    'H1',
    'H2',
    'H3',
    'H4',
    'H5',
    'H6',
    'HEADER',
    'HR',
    'LI',
    'MAIN',
    'NAV',
    'P',
    'PRE',
    'SECTION',
    'TABLE',
  ])
  const lineBreakTags = new Set(['LI', 'OL', 'TR', 'UL'])

  const appendNewlines = (count: number) => {
    if (!out) return
    const trailing = out.match(/\n*$/)?.[0].length ?? 0
    if (trailing < count) out += '\n'.repeat(count - trailing)
  }

  const walk = (node: Node) => {
    if (node.nodeType === Node.TEXT_NODE) {
      out += node.textContent ?? ''
      return
    }
    if (!(node instanceof HTMLElement)) return

    if (node.tagName === 'BR') {
      out += '\n'
      return
    }
    if (node.tagName === 'IMG') {
      // Composer inline images are block-level, so put the alt (the image's
      // filename) on its own paragraph rather than gluing it to the text
      // before/after the image.
      const alt = node.getAttribute('alt')?.trim()
      if (alt) {
        appendNewlines(2)
        out += alt
        appendNewlines(2)
      }
      return
    }

    for (const child of Array.from(node.childNodes)) walk(child)
    if (paragraphTags.has(node.tagName)) appendNewlines(2)
    if (lineBreakTags.has(node.tagName)) appendNewlines(1)
  }

  for (const child of Array.from(div.childNodes)) walk(child)
  return out.replace(/\n+$/g, '').trimStart()
}

/**
 * [htmlToText] with the same result, for HTML that may hold remote images (a
 * signature) converted outside the composer: `htmlToText` builds elements in
 * the live document, where an `<img>` fetches its source even detached. Here
 * the images lose their source first (their alt text is all the text takes),
 * and what else fetches is dropped.
 */
export function inertHtmlToText(source: string): string {
  const html = new DOMParser().parseFromString(source, 'text/html')
  html.querySelectorAll('script, style, iframe, object, embed, link, video, audio, source').forEach((el) => el.remove())
  html.querySelectorAll('img').forEach((img) => {
    img.removeAttribute('src')
    img.removeAttribute('srcset')
  })
  return htmlToText(html.body.innerHTML)
}

/** [htmlToText] for a received mail's HTML, which must not load anything:
 * parsed in an inert document, stripped of what fetches before the text is taken. */
export function mailHtmlToText(source: string): string {
  const html = new DOMParser().parseFromString(source, 'text/html')
  html
    .querySelectorAll('script, style, img, iframe, object, embed, link, video, audio, source')
    .forEach((el) => el.remove())
  html.querySelectorAll('*').forEach((el) => {
    for (const attribute of Array.from(el.attributes)) el.removeAttribute(attribute.name)
  })
  return htmlToText(html.body.innerHTML)
}
