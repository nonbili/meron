import { describe, expect, it } from 'bun:test'
import { linkFieldSelection, normalizeLinkUrl, plainLinkText, singleUrl } from './plainTextLink'

describe('singleUrl', () => {
  it('accepts one address, trimmed', () => {
    expect(singleUrl(' https://example.com/a?b=1 \n')).toBe('https://example.com/a?b=1')
    expect(singleUrl('www.example.com')).toBe('www.example.com')
  })

  it('refuses anything else', () => {
    expect(singleUrl('see https://example.com')).toBeNull()
    expect(singleUrl('https://a.example https://b.example')).toBeNull()
    expect(singleUrl('example')).toBeNull()
    expect(singleUrl('mailto:ada@example.com')).toBeNull()
    expect(singleUrl("https://example.com/it's-here")).toBeNull()
    expect(singleUrl('')).toBeNull()
  })
})

describe('normalizeLinkUrl', () => {
  it('puts https:// before a bare host only', () => {
    expect(normalizeLinkUrl('example.com/docs')).toBe('https://example.com/docs')
    expect(normalizeLinkUrl('www.example.com')).toBe('www.example.com')
    expect(normalizeLinkUrl('http://example.com')).toBe('http://example.com')
    expect(normalizeLinkUrl('mailto:ada@example.com')).toBe('mailto:ada@example.com')
    expect(normalizeLinkUrl('example.com:8443/docs')).toBe('https://example.com:8443/docs')
  })
})

describe('plainLinkText', () => {
  it('writes the address after the label, leaving selected spaces outside', () => {
    expect(plainLinkText('the docs', 'https://example.com')).toBe('the docs (https://example.com)')
    expect(plainLinkText(' the docs ', 'https://example.com')).toBe(' the docs (https://example.com) ')
    expect(plainLinkText('', 'https://example.com')).toBe('https://example.com')
  })
})

describe('linkFieldSelection', () => {
  it('links the selection and puts the caret after the address', () => {
    const field = document.createElement('textarea')
    document.body.append(field)
    field.value = 'Read the docs first'
    let inputs = 0
    field.addEventListener('input', () => inputs++)
    linkFieldSelection(field, 'https://example.com', { from: 5, to: 14 })
    expect(field.value).toBe('Read the docs (https://example.com) first')
    expect(field.selectionStart).toBe('Read the docs (https://example.com)'.length)
    expect(inputs).toBe(1)
    field.remove()
  })

  it('keeps an address written at the caret apart from the words around it', () => {
    const field = document.createElement('textarea')
    document.body.append(field)
    field.value = 'Seethis'
    linkFieldSelection(field, 'https://example.com', { from: 3, to: 3 })
    expect(field.value).toBe('See https://example.com this')
    expect(field.selectionStart).toBe('See https://example.com'.length)
    field.value = 'See '
    linkFieldSelection(field, 'https://example.com', { from: 4, to: 4 })
    expect(field.value).toBe('See https://example.com')
    field.remove()
  })
})

describe('linkFieldSelection with a label', () => {
  it('keeps the spaces selected around the text it replaces, and URLs literal', () => {
    const field = document.createElement('textarea')
    document.body.append(field)
    field.value = 'Read the docs first'
    linkFieldSelection(field, 'https://example.com', { from: 5, to: 14 }, 'the guide')
    expect(field.value).toBe('Read the guide (https://example.com) first')
    field.value = 'Read the docs first'
    linkFieldSelection(field, 'https://example.com', { from: 5, to: 14 }, '')
    expect(field.value).toBe('Read https://example.com first')
    field.value = 'See '
    linkFieldSelection(field, 'https://example.com/$$', { from: 4, to: 4 }, '')
    expect(field.value).toBe('See https://example.com/$$')
    field.remove()
  })
})
