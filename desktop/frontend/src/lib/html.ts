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

/** CSS properties whose stylesheet rules hide content: carried onto the
 * elements they match when the stylesheet is dropped (see [embeddableMailHtml]). */
const HIDING_PROPERTIES: Array<[string, string]> = [
  ['display', 'none'],
  ['visibility', 'hidden'],
]

/** A selector list split at its top-level commas, leaving those inside
 * `:is(…)` or an attribute value alone. */
function splitSelectorList(list: string): string[] {
  const parts: string[] = []
  let depth = 0
  let quote = ''
  let start = 0
  for (let i = 0; i < list.length; i++) {
    const ch = list[i]
    if (quote) {
      if (ch === '\\') i++
      else if (ch === quote) quote = ''
    } else if (ch === '"' || ch === "'") quote = ch
    else if (ch === '(' || ch === '[') depth++
    else if (ch === ')' || ch === ']') depth--
    else if (ch === ',' && depth === 0) {
      parts.push(list.slice(start, i).trim())
      start = i + 1
    }
  }
  parts.push(list.slice(start).trim())
  return parts.filter(Boolean)
}

/** A selector's specificity as one comparable number (ids, then classes,
 * attributes and pseudo-classes, then types and pseudo-elements). An
 * approximation — `:is()` and `:not()` count what they hold, `:where()` counts
 * nothing — close enough to rank the rules a mail template stacks on one element. */
function specificity(selector: string): number {
  let bare = selector.replace(/"[^"]*"|'[^']*'/g, '').replace(/\[[^\]]*\]/g, '.a')
  // Drop each `:where(…)` with what it holds, nested parentheses included.
  for (let at = bare.indexOf(':where('); at >= 0; at = bare.indexOf(':where(')) {
    let depth = 0
    let end = at + ':where'.length
    for (; end < bare.length; end++) {
      if (bare[end] === '(') depth++
      else if (bare[end] === ')' && --depth === 0) break
    }
    bare = `${bare.slice(0, at)} ${bare.slice(end + 1)}`
  }
  const ids = bare.match(/#[\w-]+/g)?.length ?? 0
  const classes = bare.match(/\.[\w-]+|:(?!:)(?!(?:is|not|where|has)\()[\w-]+/g)?.length ?? 0
  const types = bare.match(/(?:^|[\s>+~(,])[a-zA-Z][\w-]*|::[\w-]+/g)?.length ?? 0
  return ids * 1e6 + Math.min(classes, 999) * 1e3 + Math.min(types, 999)
}

/** Whether a `<style>` applies on screen, regardless of size: no `media`, or one
 * naming all media or screens alone. Rules in any other stylesheet are conditional. */
function unconditionalStyle(style: HTMLStyleElement): boolean {
  const media = style.getAttribute('media')?.trim().toLowerCase()
  return !media || media === 'all' || media === 'screen'
}

/**
 * Inline on each element what the document's stylesheets hide it with: a
 * `.preheader { display: none }` rule, or the alternate layout a template
 * hides until a media query shows it. Only unconditional rules count — one
 * under `@media`, or in a `<style media>`, applies to some screens only, and
 * dropping it leaves the layout the rest see. For each element the declaration
 * that wins the cascade (importance, specificity, then order, against its
 * inline style) decides: a later `.mobile.active { display: block }` keeps an
 * element visible that `.mobile { display: none }` alone would hide.
 */
function inlineHidingRules(html: Document) {
  const css = Array.from(html.querySelectorAll('style'))
    .filter(unconditionalStyle)
    .map((style) => style.textContent ?? '')
    .join('\n')
  if (!css.trim()) return
  // Parsed by a `<style>` in a document of its own, as the reader does: no
  // constructable stylesheets, which older macOS webviews lack.
  const scratch = document.implementation.createHTMLDocument('')
  const style = scratch.createElement('style')
  style.textContent = css
  scratch.head.appendChild(style)
  const rules = (style.sheet as CSSStyleSheet | null)?.cssRules
  if (!rules) return
  type Winner = { value: string; important: boolean; rank: number }
  const winners = new Map<Element, Map<string, Winner>>()
  let order = 0
  for (const rule of Array.from(rules)) {
    if (!(rule instanceof CSSStyleRule)) continue
    order++
    const declared = HIDING_PROPERTIES.map(([property]) => property).filter((property) =>
      rule.style.getPropertyValue(property).trim(),
    )
    if (!declared.length) continue
    let elements: Element[]
    try {
      elements = Array.from(html.body.querySelectorAll(rule.selectorText))
    } catch {
      // A selector the DOM can't query (a pseudo-element, a vendor extension).
      continue
    }
    // Of a selector list, the most specific part the element matches counts.
    const parts = splitSelectorList(rule.selectorText)
    for (const element of elements) {
      let best = 0
      for (const part of parts) {
        try {
          if (element.matches(part)) best = Math.max(best, specificity(part))
        } catch {}
      }
      const rank = best * 1e4 + order
      const properties = winners.get(element) ?? new Map<string, Winner>()
      winners.set(element, properties)
      for (const property of declared) {
        const important = rule.style.getPropertyPriority(property) === 'important'
        const current = properties.get(property)
        if (current && (current.important > important || (current.important === important && current.rank > rank))) {
          continue
        }
        properties.set(property, { value: rule.style.getPropertyValue(property).trim(), important, rank })
      }
    }
  }
  for (const [element, properties] of winners) {
    if (!(element instanceof HTMLElement || element instanceof SVGElement)) continue
    for (const [property, hidden] of HIDING_PROPERTIES) {
      const winner = properties.get(property)
      if (!winner) continue
      // An inline declaration beats the rule unless only the rule is important.
      const inline = element.style.getPropertyValue(property)
      if (inline && (!winner.important || element.style.getPropertyPriority(property) === 'important')) continue
      // Kept: a hiding value; any value that overrides the inline one (an
      // `!important` rule showing what `style="display: none"` hid); and any
      // `visibility`, which inherits, so a descendant can show itself inside a
      // hidden ancestor.
      if (winner.value !== hidden && !inline && property !== 'visibility') continue
      element.style.setProperty(property, winner.value, winner.important ? 'important' : '')
    }
  }
}

/**
 * A received mail's HTML made fit to embed in another message (a quoted reply,
 * a forward): its `<body>` content only, without the stylesheets, scripts and
 * document-level elements it carried. A `<style>` isn't scoped to the element
 * it sits in, so the original's rules (often a `p { margin: 0 }` reset) would
 * restyle the whole message, the user's own paragraphs included. Inline
 * `style` attributes stay: they apply only where they are. What the
 * stylesheets hid stays hidden ([inlineHidingRules]).
 */
export function embeddableMailHtml(source: string): string {
  const html = new DOMParser().parseFromString(source, 'text/html')
  inlineHidingRules(html)
  html.body.querySelectorAll('style, link, script, meta, base, title').forEach((el) => el.remove())
  return html.body.innerHTML.trim()
}
