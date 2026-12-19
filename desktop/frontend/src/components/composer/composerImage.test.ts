import { expect, it } from 'bun:test'
import { Editor } from '@tiptap/core'
import { StarterKit } from '@tiptap/starter-kit'
import { ResizableImage } from './composerImage'
import { ComposerLink } from './composerLink'
import { prepareInlineImages, inlineRichStyles } from './composerHelpers'
import { unsupportedSignatureMarkup } from '../../lib/signature'
import { safeImageHref } from '../../lib/imageLink'

const logo = '<img src="https://example.invalid/logo.png" alt="Logo" width="80">'
const linked = '<a href="https://example.invalid/contact">' + logo + '</a>'
const makeEditor = (html: string) =>
  new Editor({
    extensions: [
      StarterKit.configure({ link: false }),
      ComposerLink.configure({ openOnClick: false }),
      ResizableImage.configure({ allowBase64: true }),
    ],
    content: html,
  })

it('preserves a standalone linked logo in the rich editor and outgoing HTML', async () => {
  const editor = makeEditor('<p>Name</p>' + linked)
  try {
    expect(editor.getHTML()).toContain(linked)
    expect(unsupportedSignatureMarkup(linked, editor.schema)).toEqual([])
    editor.commands.setContent(editor.getHTML())
    expect(editor.getHTML()).toContain(linked)
    const prepared = await prepareInlineImages(editor.getHTML(), [])
    const doc = new DOMParser().parseFromString(inlineRichStyles(prepared.html), 'text/html')
    expect(doc.querySelector('a > img')?.getAttribute('src')).toBe('https://example.invalid/logo.png')
    expect(doc.querySelector('a')?.getAttribute('href')).toBe('https://example.invalid/contact')
    expect(prepared.attachments).toEqual([])
  } finally {
    editor.destroy()
  }
})

it('rejects unsafe or ambiguous image destinations', () => {
  for (const href of [
    'javascript:alert(1)',
    'java\nscript:alert(1)',
    'data:text/html,x',
    'file:///private',
    '/settings',
    '//example.invalid',
    'https://user:pass@example.invalid',
    'https://example.invalid/ a',
  ]) {
    expect(safeImageHref(href)).toBeNull()
    const editor = makeEditor('<a href="' + href + '">' + logo + '</a>')
    try {
      expect(editor.getHTML()).not.toContain('<a')
      expect(editor.getHTML()).toContain(logo)
    } finally {
      editor.destroy()
    }
  }
  for (const href of [
    'https://example.invalid',
    'http://example.invalid',
    'mailto:contact@example.invalid',
    'tel:+12025550100',
  ]) {
    expect(safeImageHref(href)).toBe(href)
  }
  expect(safeImageHref(' https://example.invalid\n')).toBe('https://example.invalid')
})

it('preserves the destination when an embedded image becomes a CID attachment', async () => {
  const editor = makeEditor(
    '<a href="https://example.invalid"><img src="data:image/png;base64,aGVsbG8=" alt="Logo"></a>',
  )
  try {
    const result = await prepareInlineImages(editor.getHTML(), [])
    expect(result.attachments).toHaveLength(1)
    const doc = new DOMParser().parseFromString(result.html, 'text/html')
    expect(doc.querySelector('a > img')?.getAttribute('src')).toBe('cid:' + result.attachments[0].inlineId)
    expect(doc.querySelector('a')?.getAttribute('href')).toBe('https://example.invalid')
  } finally {
    editor.destroy()
  }
})

it('does not serialize an unsafe programmatically supplied image link', () => {
  const editor = makeEditor('')
  try {
    editor.commands.insertContent({
      type: 'image',
      attrs: { src: 'https://example.invalid/logo.png', linkHref: 'javascript:alert(1)' },
    })
    expect(editor.getHTML()).not.toContain('<a')
    expect(editor.getHTML()).not.toContain('javascript:')
    expect(editor.getHTML()).toContain('logo.png')
  } finally {
    editor.destroy()
  }
})

it('warns about image anchors with unsupported structure or attributes', () => {
  const editor = makeEditor('')
  try {
    expect(
      unsupportedSignatureMarkup('<a href="https://example.invalid" title="Visit">' + logo + '</a>', editor.schema),
    ).toContain('title')
    expect(
      unsupportedSignatureMarkup('<a href="https://example.invalid">Visit ' + logo + '</a>', editor.schema),
    ).toContain('<a><img>')
    expect(unsupportedSignatureMarkup('<a href="javascript:alert(1)">' + logo + '</a>', editor.schema)).toContain(
      '<a><img>',
    )
  } finally {
    editor.destroy()
  }
})
