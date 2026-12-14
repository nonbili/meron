import { expect, it } from 'bun:test'
import { Editor } from '@tiptap/core'
import { StarterKit } from '@tiptap/starter-kit'
import { ComposerTextStyle, normalizeSignatureTextStyles, textStyleOf } from './composerTextStyle'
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

it('normalizes only supported styles in an inert copy of stored HTML', () => {
  const html = '<p><span style="color: #333">Name</span></p>'
  expect(normalizeSignatureTextStyles(html)).toBe('<p><span style="color: #333;">Name</span></p>')
  const unsupported = '<p><span style="color: #333; background: url(https://example.invalid/x)">Name</span></p>'
  expect(normalizeSignatureTextStyles(unsupported)).toBe(unsupported)
  const original = '<p><a href="https://example.invalid">Site</a></p>'
  expect(normalizeSignatureTextStyles(original)).toBe(original)
})
