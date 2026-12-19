import { Mark } from '@tiptap/core'
import { Fragment, Slice, type MarkType, type Node as ProseMirrorNode } from '@tiptap/pm/model'
import { Plugin, PluginKey } from '@tiptap/pm/state'
import { Decoration, DecorationSet } from '@tiptap/pm/view'
import { NAMED_COLORS, parseColor } from './color'

// Only text formatting. Never allow URL-bearing CSS, custom properties,
// functions other than rgb(), escapes, comments, or layout/position styles.
// Keep the same restricted grammar as the MCP signature policy
// (mcpSignatureTextDeclaration in desktop/mcp_configuration.go).
const FAMILY = String.raw`[a-z][a-z0-9 -]{0,63}`
// A family name may be quoted, as Chromium writes one with spaces in it.
const QUOTED_FAMILY = String.raw`(?:${FAMILY}|"${FAMILY}"|'${FAMILY}')`
const values: Record<string, RegExp> = {
  color: /^(?:#[0-9a-f]{3}|#[0-9a-f]{6}|[a-z]{1,24}|rgb\( *[0-9]{1,3} *, *[0-9]{1,3} *, *[0-9]{1,3} *\))$/i,
  'font-size': /^[1-9][0-9]?(?:\.[0-9]{1,2})?(?:px|pt)$/i,
  'font-family': new RegExp(String.raw`^${QUOTED_FAMILY}(?:, *${QUOTED_FAMILY})*$`, 'i'),
}

// Quotes are canonicalized to double ones, the only kind the MCP allowlist
// takes (a browser writes them back as &quot; in the attribute).
const canonicalValue = (name: string, value: string) =>
  name === 'font-family' ? value.replace(/'([^']*)'/g, '"$1"') : value

export function textStyleOf(source: string): { style: string; unsupported: boolean } {
  const kept = new Map<string, string>()
  let unsupported = false
  for (const raw of source.split(';')) {
    const declaration = raw.trim()
    if (!declaration) continue
    const at = declaration.indexOf(':')
    const name = declaration.slice(0, at).trim().toLowerCase()
    const value = declaration.slice(at + 1).trim()
    if (
      at < 0 ||
      !Object.hasOwn(values, name) ||
      !values[name].test(value) ||
      (name === 'color' && !keptColor(value))
    ) {
      unsupported = true
      continue
    }
    kept.set(name, canonicalValue(name, value))
  }
  return { style: Array.from(kept, ([name, value]) => `${name}: ${value}`).join('; '), unsupported }
}

/** The `color` a style declares, if any. */
function colorOf(style: string): string | null {
  for (const raw of style.split(';')) {
    const at = raw.indexOf(':')
    if (at >= 0 && raw.slice(0, at).trim().toLowerCase() === 'color') return raw.slice(at + 1).trim()
  }
  return null
}

const channel = (value: number) => {
  const v = value / 255
  return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
}

/**
 * The theme a text color is hard to read on: 'dark' for a color too dark for
 * a dark background (black, navy), 'light' for one too light for a light
 * background (white, yellow), null when it reads on both or can't be judged.
 * Judged by WCAG contrast against black and white, below 3:1.
 */
export function lowContrastTone(color: string): 'dark' | 'light' | null {
  const value = color.trim().toLowerCase()
  const parsed = parseColor(NAMED_COLORS[value] ?? value)
  if (!parsed) return null
  const l = 0.2126 * channel(parsed.r) + 0.7152 * channel(parsed.g) + 0.0722 * channel(parsed.b)
  if ((l + 0.05) / 0.05 < 3) return 'dark'
  if (1.05 / (l + 0.05) < 3) return 'light'
  return null
}

// Kept: a color this can judge (a name in NAMED_COLORS, hex or rgb()) that
// reads on white, where a recipient most likely reads the mail. Not kept: names
// it can't judge (`ghostwhite`, `transparent`), and colors too light, which
// came with a dark background (a forwarded newsletter, a signature from a dark
// page) that is not kept. desktop/mcp_signature_color.go applies the same rule.
function keptColor(color: string): boolean {
  const value = color.trim().toLowerCase()
  return parseColor(NAMED_COLORS[value] ?? value) !== null && lowContrastTone(value) !== 'light'
}

/** The attribute that marks text whose color the theme makes hard to read; see index.css. */
export const LOW_CONTRAST_ATTR = 'data-me-low-contrast'

// Colors are kept for the mail, which its recipient most likely reads on white,
// but the editor may be dark: black text from a forwarded Outlook message or a
// navy signature would disappear into it. On screen only, such text is marked
// so the stylesheet can paint it in the theme's text color under the active
// theme; what the editor serializes is untouched.
function lowContrastDecorations(doc: ProseMirrorNode, type: MarkType): DecorationSet {
  const decorations: Decoration[] = []
  doc.descendants((node, pos) => {
    if (!node.isText) return
    // Nested spans render in the order of the marks, so the last color wins.
    let color: string | null = null
    for (const mark of node.marks) {
      if (mark.type === type) color = colorOf(String(mark.attrs.style ?? '')) ?? color
    }
    const tone = color && lowContrastTone(color)
    if (tone) decorations.push(Decoration.inline(pos, pos + node.nodeSize, { [LOW_CONTRAST_ATTR]: tone }))
  })
  return DecorationSet.create(doc, decorations)
}

function withoutMark(fragment: Fragment, type: MarkType): Fragment {
  const nodes: ProseMirrorNode[] = []
  fragment.forEach((node) => {
    // Inline nodes other than text carry marks too: a styled hard break would
    // hand its style on to what is typed after it.
    const unmarked = node.mark(type.removeFromSet(node.marks))
    nodes.push(node.isLeaf ? unmarked : unmarked.copy(withoutMark(node.content, type)))
  })
  return Fragment.fromArray(nodes)
}

export type ComposerTextStyleOptions = {
  /**
   * Keep the color, size and font of pasted text. Off in the message editor:
   * text copied from a dark page would stay near-white, readable in a dark
   * theme but not for a recipient on white, and what is typed after it would
   * carry it on. On in the signature editor, where pasting a signature made
   * elsewhere is the point.
   */
  keepPasted: boolean
}

// Share the mark between signature editing and the full composer. Validate
// again on serialization so even a programmatically constructed mark cannot
// inject arbitrary inline styles.
export const ComposerTextStyle = Mark.create<ComposerTextStyleOptions>({
  name: 'composerTextStyle',
  // Nested spans can carry independent inherited text properties.
  excludes: '',
  addOptions() {
    return { keepPasted: false }
  },
  addAttributes() {
    return {
      style: {
        default: null,
        // Tiptap merges what an attribute parses over what `getAttrs` returns,
        // so the attribute itself must read the sanitized style: otherwise the
        // mark holds the raw declarations, and the contrast check could judge
        // a color the serialized span no longer has.
        parseHTML: (element) => textStyleOf(element.getAttribute('style') ?? '').style || null,
      },
    }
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
  addProseMirrorPlugins() {
    const type = this.type
    const keepPasted = this.options.keepPasted
    const key = new PluginKey<DecorationSet>('composerTextStyleContrast')
    return [
      new Plugin<DecorationSet>({
        key,
        state: {
          init: (_, state) => lowContrastDecorations(state.doc, type),
          apply: (tr, set) => (tr.docChanged ? lowContrastDecorations(tr.doc, type) : set),
        },
        props: {
          decorations: (state) => key.getState(state),
          transformPasted: keepPasted
            ? undefined
            : // A drag within the editor moves the user's own text: it keeps its styles.
              (slice, view) =>
                view.dragging ? slice : new Slice(withoutMark(slice.content, type), slice.openStart, slice.openEnd),
        },
      }),
    ]
  },
})
