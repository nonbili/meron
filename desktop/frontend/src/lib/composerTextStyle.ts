import { Mark } from '@tiptap/core'

// Only text formatting. Never allow URL-bearing CSS, custom properties,
// functions other than rgb(), escapes, comments, or layout/position styles.
// Keep the same restricted grammar as the MCP signature policy.
const values: Record<string, RegExp> = {
  color: /^(?:#[0-9a-f]{3}|#[0-9a-f]{6}|[a-z]{1,24}|rgb\( *[0-9]{1,3} *, *[0-9]{1,3} *, *[0-9]{1,3} *\))$/i,
  'font-size': /^[1-9][0-9]?(?:\.[0-9]{1,2})?(?:px|pt)$/i,
  'font-family': /^[a-z][a-z0-9 -]{0,63}(?:, *[a-z][a-z0-9 -]{0,63})*$/i,
}

export function textStyleOf(source: string): { style: string; unsupported: boolean } {
  const kept = new Map<string, string>()
  let unsupported = false
  for (const raw of source.split(';')) {
    const declaration = raw.trim()
    if (!declaration) continue
    const at = declaration.indexOf(':')
    const name = declaration.slice(0, at).trim().toLowerCase()
    const value = declaration.slice(at + 1).trim()
    if (at < 0 || !Object.hasOwn(values, name) || !values[name].test(value)) {
      unsupported = true
      continue
    }
    kept.set(name, value)
  }
  return { style: Array.from(kept, ([name, value]) => `${name}: ${value}`).join('; '), unsupported }
}

// A stored signature can have come through MCP rather than the editor. Match
// the editor's serialization of supported spans before tracking it in a draft,
// otherwise the first keystroke changes e.g. "color: red" to "color: red;" and
// makes the untouched signature look edited. Do not rewrite any other markup.
export function normalizeSignatureTextStyles(html: string): string {
  if (!html.includes('style=')) return html
  const template = document.createElement('template')
  template.innerHTML = html
  if (template.innerHTML !== html) return html
  let changed = false
  for (const element of Array.from(template.content.querySelectorAll('span[style]'))) {
    const original = element.getAttribute('style') ?? ''
    const { style, unsupported } = textStyleOf(original)
    if (unsupported || !style) continue
    const normalized = style + ';'
    if (normalized === original) continue
    element.setAttribute('style', normalized)
    changed = true
  }
  return changed ? template.innerHTML : html
}

// Share the mark between signature editing and the full composer. Validate
// again on serialization so even a programmatically constructed mark cannot
// inject arbitrary inline styles.
export const ComposerTextStyle = Mark.create({
  name: 'composerTextStyle',
  // Nested spans can carry independent inherited text properties.
  excludes: '',
  addAttributes() {
    return { style: { default: null } }
  },
  parseHTML() {
    return [
      {
        tag: 'span[style]',
        getAttrs: (element) => {
          const { style } = textStyleOf(element.getAttribute('style') ?? '')
          return style ? { style } : false
        },
      },
    ]
  },
  renderHTML({ mark }) {
    const { style } = textStyleOf(String(mark.attrs.style ?? ''))
    return ['span', style ? { style } : {}, 0]
  },
})
