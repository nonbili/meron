import { expect, it } from 'bun:test'
import { Editor } from '@tiptap/core'
import { StarterKit } from '@tiptap/starter-kit'
import { ComposerTextStyle, LOW_CONTRAST_ATTR, lowContrastTone, textStyleOf } from './composerTextStyle'
import { asComposerHtml, composerContentExtensions } from '../components/composer/composerSchema'
import { inlineRichStyles, withoutInlineRichStyles } from '../components/composer/composerHelpers'
import { unsupportedSignatureMarkup } from './signature'

const styled = '<p><span style="color: #365486; font-size: 12px; font-family: Arial, sans-serif;">Jane Doe</span></p>'

it('retains safe signature text styles through the editor and outgoing HTML', () => {
  const editor = new Editor({ extensions: [StarterKit, ComposerTextStyle], content: styled })
  try {
    expect(editor.getHTML()).toBe(styled)
    expect(unsupportedSignatureMarkup(styled, editor.schema)).toEqual([])
    expect(inlineRichStyles(editor.getHTML())).toBe(styled)
    expect(withoutInlineRichStyles(inlineRichStyles(editor.getHTML()))).toBe(styled)
    editor.commands.setTextSelection(1)
    editor.commands.insertContent('Dear ')
    expect(editor.getHTML()).toContain('font-size: 12px')
    expect(editor.getHTML()).toContain('Jane Doe')
  } finally {
    editor.destroy()
  }
})

it('does not retain executable, URL-bearing, or layout styles', () => {
  const rejected = [
    'background-image: url(https://example.invalid/x)',
    'color: expression(alert(1))',
    'font-family: url(https://example.invalid/x)',
    'font-family: Arial\\; background: red',
    'font-size: 99999px',
    'position: fixed',
    '--color: red',
    'color: var(--x)',
    'color: red !important',
  ]
  for (const source of rejected) {
    expect(textStyleOf(source).unsupported).toBe(true)
    expect(textStyleOf(source).style).toBe('')
  }
  const mixed = '<p><span style="color: #123456; background: url(https://example.invalid/x)">Text</span></p>'
  const editor = new Editor({ extensions: [StarterKit, ComposerTextStyle], content: mixed })
  try {
    expect(editor.getHTML()).toBe('<p><span style="color: #123456;">Text</span></p>')
    expect(unsupportedSignatureMarkup(mixed, editor.schema)).toContain('style')
  } finally {
    editor.destroy()
  }
})

it('keeps nested text styles instead of replacing an outer font with an inner color', () => {
  const source = '<p><span style="font-family: Arial;">Jane <span style="color: #365486;">Doe</span></span></p>'
  const editor = new Editor({ extensions: [StarterKit, ComposerTextStyle], content: source })
  try {
    expect(editor.getHTML()).toBe(source)
    editor.commands.setContent(editor.getHTML())
    expect(editor.getHTML()).toBe(source)
  } finally {
    editor.destroy()
  }
})

it('accepts quoted font family names and writes their quotes as double quotes', () => {
  expect(textStyleOf('font-family: "Times New Roman", serif')).toEqual({
    style: 'font-family: "Times New Roman", serif',
    unsupported: false,
  })
  expect(textStyleOf("font-family: 'Times New Roman', serif").style).toBe('font-family: "Times New Roman", serif')
  expect(textStyleOf('font-family: "Times\\ New"').unsupported).toBe(true)
  expect(textStyleOf('font-family: "Arial').unsupported).toBe(true)
  const saved = '<p><span style="font-family: &quot;Times New Roman&quot;, serif;">Jane</span></p>'
  const editor = new Editor({ extensions: composerContentExtensions(), content: saved })
  try {
    expect(editor.getHTML()).toBe(saved)
  } finally {
    editor.destroy()
  }
})

it('writes signature HTML as the composer serializes it, marks nested in its order', () => {
  const html =
    '<p><span style="color: red;"><strong>Jane</strong></span> <a href="https://example.com"><span style="color: red;">Site</span></a></p>'
  const editor = new Editor({ extensions: composerContentExtensions(), content: html })
  try {
    expect(asComposerHtml(html)).toBe(editor.getHTML())
    expect(asComposerHtml(html)).toContain('<strong><span style="color: red;">Jane</span></strong>')
    expect(asComposerHtml('')).toBe('')
  } finally {
    editor.destroy()
  }
})

it('judges which theme a text color is hard to read on', () => {
  expect(lowContrastTone('black')).toBe('dark')
  expect(lowContrastTone('#365486')).toBe('dark')
  expect(lowContrastTone('rgb(255, 255, 255)')).toBe('light')
  expect(lowContrastTone('yellow')).toBe('light')
  expect(lowContrastTone('red')).toBeNull()
  expect(lowContrastTone('rebeccapurple')).toBeNull()
})

it('marks hard-to-read colors on screen only', () => {
  const html = '<p><span style="color: black;">Dark</span> <span style="color: red;">Red</span></p>'
  const editor = new Editor({ extensions: composerContentExtensions(), content: html })
  try {
    const marked = editor.view.dom.querySelectorAll(`[${LOW_CONTRAST_ATTR}]`)
    expect(Array.from(marked, (element) => [element.textContent, element.getAttribute(LOW_CONTRAST_ATTR)])).toEqual([
      ['Dark', 'dark'],
    ])
    expect(editor.getHTML()).toBe(html)
  } finally {
    editor.destroy()
  }
})

it('drops pasted text styles in the message editor, and keeps them in the signature editor', () => {
  const pasted = '<p><span style="color: #365486; font-size: 20px;">Copied</span></p>'
  for (const keepPasted of [false, true]) {
    const editor = new Editor({ extensions: composerContentExtensions({ keepPasted }), content: '<p>Hi </p>' })
    try {
      editor.commands.setTextSelection(4)
      editor.view.pasteHTML(pasted)
      expect(editor.getHTML().includes('color: #365486')).toBe(keepPasted)
      expect(editor.getHTML()).toContain('Copied')
    } finally {
      editor.destroy()
    }
  }
})

it('holds only the sanitized style in the mark, and judges colors from it', () => {
  const html = '<p><span style="color: white; color: black; background: url(https://example.invalid/x)">Text</span></p>'
  const editor = new Editor({ extensions: composerContentExtensions(), content: html })
  try {
    let style: unknown
    editor.state.doc.descendants((node) => {
      if (node.isText) style = node.marks[0]?.attrs.style
    })
    expect(style).toBe('color: black')
    expect(editor.view.dom.querySelector(`[${LOW_CONTRAST_ATTR}]`)?.getAttribute(LOW_CONTRAST_ATTR)).toBe('dark')
  } finally {
    editor.destroy()
  }
})

it('does not resolve inherited object properties as color names', () => {
  expect(lowContrastTone('constructor')).toBeNull()
  const editor = new Editor({
    extensions: composerContentExtensions(),
    content: '<p><span style="color: constructor;">Text</span></p>',
  })
  editor.destroy()
})

it('rejects transparent text, which would hide it', () => {
  expect(textStyleOf('color: transparent').unsupported).toBe(true)
  expect(textStyleOf('color: Transparent; font-size: 12px').style).toBe('font-size: 12px')
})

it('keeps styles on text dragged within the message editor', () => {
  const editor = new Editor({
    extensions: composerContentExtensions(),
    content: '<p><span style="color: red;">Moved</span> text</p>',
  })
  try {
    const slice = editor.state.doc.slice(1, 6)
    const transform = (dragging: object | null) => {
      const view = Object.assign(Object.create(editor.view), { dragging })
      let out = slice
      editor.view.someProp('transformPasted', (f) => {
        out = f.call(editor.view, out, view, false)
      })
      let marks = 0
      out.content.descendants((node) => {
        if (node.isText) marks += node.marks.length
      })
      return marks
    }
    expect(transform({ slice, move: true })).toBe(1)
    expect(transform(null)).toBe(0)
  } finally {
    editor.destroy()
  }
})

it('drops colors unreadable on white, as from forwarded mail with a dark background', () => {
  expect(textStyleOf('color: white; font-size: 12px')).toEqual({ style: 'font-size: 12px', unsupported: true })
  expect(textStyleOf('color: #f0f0f0').style).toBe('')
  expect(textStyleOf('color: ghostwhite').style).toBe('')
  expect(textStyleOf('color: navy').style).toBe('color: navy')
  const editor = new Editor({
    extensions: composerContentExtensions(),
    content: '<p><span style="color: white; background-color: black">Text</span></p>',
  })
  try {
    expect(editor.getHTML()).toBe('<p>Text</p>')
  } finally {
    editor.destroy()
  }
})

it('normalizes signature HTML without building elements in the live document', () => {
  const created: string[] = []
  const original = document.createElement.bind(document)
  document.createElement = ((tag: string, options?: ElementCreationOptions) => {
    created.push(tag)
    return original(tag, options)
  }) as typeof document.createElement
  try {
    const html = asComposerHtml('<p>Jane <img src="https://example.invalid/logo.png" alt="Logo"></p>')
    expect(html).toContain('src="https://example.invalid/logo.png"')
  } finally {
    document.createElement = original
  }
  expect(created).not.toContain('img')
})

it('drops pasted text styles from hard breaks too', () => {
  const editor = new Editor({ extensions: composerContentExtensions(), content: '<p>Hi </p>' })
  try {
    editor.commands.setTextSelection(4)
    editor.view.pasteHTML('<p><span style="font-size: 50px;">Hi<br>Bye</span></p>')
    let marks = 0
    editor.state.doc.descendants((node) => {
      marks += node.marks.length
    })
    expect(marks).toBe(0)
  } finally {
    editor.destroy()
  }
})
