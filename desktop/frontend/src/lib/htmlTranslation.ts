// Translate only the core's canonical, already-sanitized HTML documents. The
// body is parsed in an inert template, never inserted in a live document.
// Keep the original head (including its CSP) and all original attributes.
const CORE_OPEN = '<!doctype html><html><head>'
const BODY_OPEN = '</head><body>'
const CORE_CLOSE = '</body></html>'
const OMIT = 'script,style,template,noscript,iframe,object,embed,svg,math,video,audio,textarea,input,select,button,pre,code,blockquote,xmp,plaintext,noembed,noframes,title,[data-meron-quote],[translate="no" i],[hidden],[aria-hidden="true" i]'
const BLOCK = 'address,article,aside,div,dl,dt,dd,figcaption,figure,footer,h1,h2,h3,h4,h5,h6,header,li,main,p,section,td,th'

type Part = { node: Text; lead: string; trail: string }
export type TranslatedHtml = { html: string; text: string; changed: boolean }
export type HtmlTranslationProjection = {
  projection: string
  apply: (translated: string) => TranslatedHtml | null
}

export function prepareHtmlTranslation(source: string): HtmlTranslationProjection | null {
  if (!source.startsWith(CORE_OPEN) || !source.endsWith(CORE_CLOSE)) return null
  const at = source.indexOf(BODY_OPEN, CORE_OPEN.length)
  if (at < 0) return null
  const head = source.slice(0, at + BODY_OPEN.length)
  const body = document.createElement('template')
  body.innerHTML = source.slice(head.length, -CORE_CLOSE.length)
  const projection = document.createElement('template')
  const parts: Part[] = []
  const groups: string[][] = []
  const walker = document.createTreeWalker(body.content, NodeFilter.SHOW_TEXT)
  let previousBlock: Element | DocumentFragment | null = null
  let current: HTMLParagraphElement | null = null
  for (let node = walker.nextNode() as Text | null; node; node = walker.nextNode() as Text | null) {
    const parent = node.parentElement
    if (!parent || parent.namespaceURI !== 'http://www.w3.org/1999/xhtml' || parent.closest(OMIT) ||
        !/\p{L}/u.test(node.data)) continue
    let hidden = false
    for (let el: Element | null = parent; el; el = el.parentElement) {
      if (el.namespaceURI !== 'http://www.w3.org/1999/xhtml') { hidden = true; break }
      const style = (el as HTMLElement).style
      if (style?.display === 'none' || style?.visibility === 'hidden') { hidden = true; break }
    }
    if (hidden) continue
    const original = node.data
    const [, lead, value, trail] = original.match(/^(\s*)([\s\S]*?)(\s*)$/u)!
    if (/^(?:https?:\/\/\S+|\S+@\S+\.\S+)$/i.test(value)) continue
    const block = parent.closest(BLOCK) ?? body.content
    if (!current || block !== previousBlock) {
      current = document.createElement('p')
      projection.content.append(current)
      groups.push([])
      previousBlock = block
    }
    const id = String(parts.length)
    const span = document.createElement('span')
    span.setAttribute('data-i', id)
    span.textContent = original
    current.append(span)
    groups[groups.length - 1].push(id)
    parts.push({ node, lead, trail })
  }
  if (!parts.length) return null
  const markup = projection.innerHTML
  // Match Meronpan's existing request limit; oversized HTML falls back to text.
  if (new TextEncoder().encode(markup).length > 32 * 1024) return null
  return {
    projection: markup,
    apply(translated) {
      if (!translated || translated.length > 256 * 1024) return null
      const output = document.createElement('template')
      output.innerHTML = translated
      const nodes = (root: ParentNode) => Array.from(root.childNodes).filter(
        node => !(node.nodeType === Node.TEXT_NODE && !node.textContent?.trim()),
      )
      const paragraphs = nodes(output.content)
      if (paragraphs.length !== groups.length) return null
      const values: string[] = []
      const lines: string[] = []
      for (let i = 0; i < groups.length; i++) {
        const p = paragraphs[i] as Element
        if (p.nodeType !== Node.ELEMENT_NODE || p.localName !== 'p' || p.attributes.length) return null
        const spans = nodes(p)
        if (spans.length !== groups[i].length) return null
        const line: string[] = []
        for (let j = 0; j < spans.length; j++) {
          const span = spans[j] as Element
          if (span.nodeType !== Node.ELEMENT_NODE || span.localName !== 'span' || span.attributes.length !== 1 ||
              span.getAttribute('data-i') !== groups[i][j] ||
              Array.from(span.childNodes).some(node => node.nodeType !== Node.TEXT_NODE)) return null
          const value = span.textContent?.trim()
          if (!value) return null
          values.push(value)
          line.push(value)
        }
        lines.push(line.join(' '))
      }
      if (values.length !== parts.length) return null
      // Validate the whole result first. Only text node data is copied; no
      // translated element, attribute, URL, or raw markup enters the reader.
      let changed = false
      for (let i = 0; i < parts.length; i++) {
        const part = parts[i]
        const value = part.lead + values[i] + part.trail
        changed ||= value !== part.node.data
        part.node.data = value
      }
      return { html: head + body.innerHTML + CORE_CLOSE, text: lines.join('\n\n'), changed }
    },
  }
}
