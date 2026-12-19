import { mailHtmlToText } from './html'

// Translate only the core's canonical, already-sanitized HTML documents. The
// body is parsed in an inert template, never inserted in a live document.
// Keep the original head (including its CSP) and all original attributes.
const CORE_OPEN = '<!doctype html><html><head>'
const BODY_OPEN = '</head><body>'
const CORE_CLOSE = '</body></html>'
// Code stays verbatim, so a `<pre><code>` block is skipped while a bare `<pre>`
// is translated line by line. Detected quotes carry data-meron-quote.
const OMIT =
  'script,style,template,noscript,iframe,object,embed,svg,math,video,audio,textarea,input,select,button,code,kbd,samp,xmp,plaintext,noembed,noframes,title,[data-meron-quote],[translate="no" i],[hidden],[aria-hidden="true" i]'
const BLOCK =
  'address,article,aside,blockquote,caption,center,div,dl,dt,dd,figcaption,figure,footer,h1,h2,h3,h4,h5,h6,header,li,main,ol,p,pre,section,table,tbody,thead,tfoot,tr,td,th,ul'
// Skipped content that is never shown, so text may move past it.
const INVISIBLE = 'script,style,template,noscript,title,[hidden]'
// Elements shown without text of their own, such as an inline icon.
const EMBEDDED = 'img,picture,svg,math,video,audio,canvas,iframe,object,embed,input,select,textarea,button'
const XHTML = 'http://www.w3.org/1999/xhtml'
// Match Meronpan's existing request limit; oversized HTML falls back to text.
const REQUEST_LIMIT = 32 * 1024
const MAX_TEXT_NODES = 50_000

type Part = {
  node: Text
  lead: string
  trail: string
  /** Text that is not sent (a space, code, a link address) sits between this
   *  part and the previous one, so the source already separates them. */
  gap: boolean
  /** Visible content that is not sent (code, a link address) sits between this
   *  part and the previous one, so the paragraph cannot be flattened. */
  skipped: boolean
}
export type TranslatedHtml = { html: string; text: string; changed: boolean }
export type HtmlTranslationProjection = {
  projection: string
  apply: (translated: string) => TranslatedHtml | null
}

function isHidden(parent: Element): boolean {
  for (let el: Element | null = parent; el; el = el.parentElement) {
    if (el.namespaceURI !== XHTML) return true
    const style = (el as HTMLElement).style
    if (style?.display === 'none' || style?.visibility === 'hidden') return true
  }
  return false
}

// Child nodes other than whitespace-only text.
function significant(root: ParentNode): ChildNode[] {
  return Array.from(root.childNodes).filter((node) => !(node.nodeType === Node.TEXT_NODE && !node.textContent?.trim()))
}

// Read a returned paragraph whose spans came back in the source order. Bergamot
// may repeat a span next to itself or leave one empty; any other reordering, or
// markup other than spans of plain text, returns null. The whitespace before
// each span is returned apart, for the caller to keep or drop.
function readInOrder(p: Element, start: number, count: number): { text: string; space: string }[] | null {
  const read: { id: string; text: string; space: string }[] = []
  let pending = ''
  for (const child of Array.from(p.childNodes)) {
    if (child.nodeType === Node.TEXT_NODE) {
      if (child.textContent!.trim()) return null
      pending += child.textContent
      continue
    }
    const span = child as Element
    if (
      span.nodeType !== Node.ELEMENT_NODE ||
      span.localName !== 'span' ||
      span.attributes.length !== 1 ||
      !span.hasAttribute('data-i') ||
      Array.from(span.childNodes).some((n) => n.nodeType !== Node.TEXT_NODE)
    ) {
      return null
    }
    const id = span.getAttribute('data-i')!
    const last = read[read.length - 1]
    if (last?.id === id) last.text += pending + span.textContent
    else read.push({ id, text: span.textContent!, space: pending })
    pending = ''
  }
  if (read.length !== count) return null
  for (let i = 0; i < count; i++) {
    if (read[i].id !== String(start + i)) return null
  }
  return read
}

// Where a flattened paragraph's one text node goes: where its first text was,
// lifted out of the inline elements it starts but does not hold whole, and
// never past content before it.
function insertionPoint(group: Part[]): { root: Node; anchor: Node } {
  let root: Node = group[0].node.parentNode!
  while (!group.every((part) => root.contains(part.node))) root = root.parentNode!
  let anchor: Node = group[0].node
  const startsParent = (node: Node) => {
    for (let prev = node.previousSibling; prev; prev = prev.previousSibling) {
      if (prev.nodeType !== Node.TEXT_NODE || prev.textContent!.trim()) return false
    }
    return true
  }
  while (anchor.parentNode !== root && startsParent(anchor)) anchor = anchor.parentNode!
  return { root, anchor }
}

// A paragraph that came back out of order can still be flattened if it holds
// only spans of its own, whatever their order, the source has no visible
// content between its parts that the one text node would have to move past,
// and that node would not land in a link holding only part of the paragraph.
function canFlatten(p: Element, group: Part[], start: number): boolean {
  if (group.some((part, j) => j > 0 && part.skipped)) return false
  const { root, anchor } = insertionPoint(group)
  for (let el = anchor.parentNode; el && el !== root; el = el.parentNode) {
    if ((el as Element).localName === 'a') return false
  }
  return Array.from(p.childNodes).every((child) => {
    if (child.nodeType === Node.TEXT_NODE) return !child.textContent!.trim()
    const span = child as Element
    if (span.nodeType !== Node.ELEMENT_NODE || span.localName !== 'span') return false
    const id = span.getAttribute('data-i')
    return id !== null && /^\d+$/.test(id) && +id >= start && +id < start + group.length
  })
}

// Replace a paragraph's text with one text node, losing only its inline
// formatting.
function flatten(group: Part[], value: string) {
  const { anchor } = insertionPoint(group)
  anchor.parentNode!.insertBefore(document.createTextNode(value), anchor)
  for (const part of group) part.node.data = ''
}

export function prepareHtmlTranslation(source: string): HtmlTranslationProjection | null {
  if (!source.startsWith(CORE_OPEN) || !source.endsWith(CORE_CLOSE)) return null
  const at = source.indexOf(BODY_OPEN, CORE_OPEN.length)
  if (at < 0) return null
  const head = source.slice(0, at + BODY_OPEN.length)
  const body = document.createElement('template')
  body.innerHTML = source.slice(head.length, -CORE_CLOSE.length)

  const found: Part[][] = []
  let current: Part[] | null = null
  let block: Node | null = null
  let gap = false
  let skipped = false
  let breakNext = false
  // A running count of the text sent, so a huge message stops early rather
  // than being projected in full only to exceed the request limit.
  let size = 0
  let visited = 0
  const walker = document.createTreeWalker(body.content, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT)
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node.nodeType === Node.ELEMENT_NODE) {
      const el = node as Element
      if (el.localName === 'br') breakNext = true
      else if (el.matches(EMBEDDED) && !el.closest(INVISIBLE) && !isHidden(el)) gap = skipped = true
      continue
    }
    const text = node as Text
    // Bound the walk too, for text that is skipped rather than sent, such as
    // a preformatted block of blank lines split one per line.
    if (++visited > MAX_TEXT_NODES) return null
    const parent = text.parentElement
    if (parent && (parent.closest(OMIT) || isHidden(parent))) {
      gap = true
      skipped ||= !!text.data.trim() && !parent.closest(INVISIBLE) && !isHidden(parent)
      continue
    }
    // Each line of preformatted text is its own paragraph; the walker visits
    // the split-off rest next.
    const pre = parent?.closest('pre')
    if (pre) {
      const nl = text.data.indexOf('\n')
      if (nl >= 0 && nl < text.data.length - 1) text.splitText(nl + 1)
    }
    const endsLine = !!pre && text.data.endsWith('\n')
    const data = text.data
    const valueEnd = data.trimEnd().length
    const valueStart = Math.min(data.length - data.trimStart().length, valueEnd)
    const lead = data.slice(0, valueStart)
    const value = data.slice(valueStart, valueEnd)
    const trail = data.slice(valueEnd)
    if (!value || /^(?:https?:\/\/\S+|\S+@\S+\.\S+)$/i.test(value)) {
      gap = true
      skipped ||= !!value
      breakNext ||= endsLine
      continue
    }
    const owner = parent?.closest(BLOCK) ?? body.content
    if (!current || owner !== block || breakNext) {
      current = []
      found.push(current)
      block = owner
      gap = false
      skipped = false
    }
    size += data.length + 24
    if (size > REQUEST_LIMIT) return null
    current.push({ node: text, lead, trail, gap, skipped })
    gap = false
    skipped = false
    breakNext = endsLine
  }

  // Numbers and symbols go with the sentence around them, but a paragraph with
  // no letters at all is left as it is.
  const groups = found.filter((group) => group.some((part) => /\p{L}/u.test(part.node.data)))
  if (!groups.length) return null
  const parts: Part[] = []
  const projected: string[] = []
  const projection = document.createElement('template')
  for (const group of groups) {
    const p = document.createElement('p')
    for (const part of group) {
      if (part.gap && !part.lead && p.lastChild && !/\s$/u.test(p.lastChild.textContent!)) p.append(' ')
      const span = document.createElement('span')
      span.setAttribute('data-i', String(parts.length))
      span.textContent = part.node.data
      p.append(span)
      parts.push(part)
    }
    projection.content.append(p)
    projected.push(p.textContent!.replace(/\s+/gu, ' ').trim())
  }
  const markup = projection.innerHTML
  if (new TextEncoder().encode(markup).length > REQUEST_LIMIT) return null

  return {
    projection: markup,
    apply(translated) {
      if (!translated || translated.length > 256 * 1024) return null
      const output = document.createElement('template')
      output.innerHTML = translated
      const paragraphs = significant(output.content) as Element[]
      if (paragraphs.length !== groups.length) return null
      const lines: string[] = []
      for (const p of paragraphs) {
        if (p.nodeType !== Node.ELEMENT_NODE || p.localName !== 'p') return null
        const line = p.textContent!.replace(/\s+/gu, ' ').trim()
        if (!line) return null
        lines.push(line)
      }
      // Check every paragraph before changing the body, so a rejected result
      // leaves it untouched.
      const reads: ({ text: string; space: string }[] | null)[] = []
      let start = 0
      for (let i = 0; i < groups.length; i++) {
        const read = readInOrder(paragraphs[i], start, groups[i].length)
        if (!read && !canFlatten(paragraphs[i], groups[i], start)) return null
        reads.push(read)
        start += groups[i].length
      }
      // Only text node data is copied; no translated element, attribute, URL,
      // or raw markup enters the reader.
      for (let i = 0; i < groups.length; i++) {
        const group = groups[i]
        const read = reads[i]
        if (!read) {
          flatten(group, group[0].lead + lines[i] + group[group.length - 1].trail)
          continue
        }
        // Spacing next to content that was not sent (the paragraph's edges, a
        // skipped space or code) is the source's. The spacing between spans
        // is Bergamot's, kept at the end of the span before it.
        const values = read.map((r) => r.text)
        for (let j = 1; j < group.length; j++) {
          if (group[j].gap) {
            values[j - 1] = values[j - 1].trimEnd() + group[j - 1].trail
            values[j] = group[j].lead + values[j].trimStart()
          } else {
            values[j - 1] += read[j].space
          }
        }
        values[0] = group[0].lead + values[0].trimStart()
        values[group.length - 1] = values[group.length - 1].trimEnd() + group[group.length - 1].trail
        group.forEach((part, j) => {
          part.node.data = values[j]
        })
      }
      const changed = lines.some((line, i) => line !== projected[i])
      const html = head + body.innerHTML + CORE_CLOSE
      // The plain-text result covers the reply as shown, skipped code and
      // addresses included, like the text sent on the plain-text path.
      const reply = body.content.cloneNode(true) as DocumentFragment
      reply.querySelectorAll('[data-meron-quote],[hidden],[aria-hidden="true" i]').forEach((el) => el.remove())
      reply.querySelectorAll<HTMLElement>('[style]').forEach((el) => {
        if (el.style.display === 'none' || el.style.visibility === 'hidden') el.remove()
      })
      // A template keeps the clone inert: in a live element its images would
      // load even while detached.
      const wrapper = document.createElement('template')
      wrapper.content.append(reply)
      return { html, text: mailHtmlToText(head + wrapper.innerHTML + CORE_CLOSE).trim(), changed }
    },
  }
}
