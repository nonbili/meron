import { afterEach, expect, it } from 'bun:test'
import { useRef, useState } from 'react'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { isMac } from '../../lib/shortcuts'
import { usePlainTextLink } from './usePlainTextLink'

const modifier = isMac ? { metaKey: true } : { ctrlKey: true }

function Body({ initial, scope }: { initial: string; scope?: string }) {
  const ref = useRef<HTMLTextAreaElement>(null)
  const [value, setValue] = useState(initial)
  const link = usePlainTextLink(ref, scope)
  return (
    <>
      <textarea
        ref={ref}
        value={value}
        onChange={(event) => setValue(event.target.value)}
        onKeyDown={link.onKeyDown}
        onPaste={(event) => link.onPaste(event)}
      />
      {link.dialog}
    </>
  )
}

function renderBody(initial: string, from: number, to: number) {
  const view = render(<Body initial={initial} />)
  const field = view.container.querySelector('textarea')!
  field.focus()
  field.setSelectionRange(from, to)
  return field
}

const clipboard = (text: string, files: File[] = []) => ({
  clipboardData: { files, items: [], types: ['text/plain'], getData: () => text },
})

afterEach(cleanup)

it('links the selection to a pasted address', () => {
  const field = renderBody('Read the docs first', 5, 13)
  expect(fireEvent.paste(field, clipboard('https://example.com '))).toBe(false)
  // Through the field's onChange: the state holds it, not just the DOM.
  fireEvent.blur(field)
  expect(screen.getByDisplayValue('Read the docs (https://example.com) first')).toBe(field)
})

it('pastes as usual with no selection, a selected address, other text, or Shift held', () => {
  const field = renderBody('Read the docs', 5, 5)
  expect(fireEvent.paste(field, clipboard('https://example.com'))).toBe(true)
  field.setSelectionRange(5, 13)
  expect(fireEvent.paste(field, clipboard('see https://example.com'))).toBe(true)
  fireEvent.keyDown(field, { key: 'V', shiftKey: true, ...modifier })
  expect(fireEvent.paste(field, clipboard('https://example.com'))).toBe(true)
  expect(fireEvent.paste(field, clipboard('https://example.com', [new File(['x'], 'a.png')]))).toBe(true)
  cleanup()
  const url = renderBody('https://old.example', 0, 19)
  expect(fireEvent.paste(url, clipboard('https://new.example'))).toBe(true)
  expect(url.value).toBe('https://old.example')
})

it('asks for an address on the link shortcut and keeps the keystroke from the window', () => {
  const field = renderBody('Read the docs first', 5, 13)
  let reachedWindow = 0
  const onWindow = () => reachedWindow++
  window.addEventListener('keydown', onWindow)
  try {
    expect(fireEvent.keyDown(field, { key: 'k', ...modifier })).toBe(false)
    expect(reachedWindow).toBe(0)
  } finally {
    window.removeEventListener('keydown', onWindow)
  }
  const input = screen.getByRole('textbox', { name: 'Link URL' })
  fireEvent.change(input, { target: { value: ' https://example.com ' } })
  fireEvent.submit(input.closest('form')!)
  expect(screen.queryByRole('dialog')).toBeNull()
  expect(field.value).toBe('Read the docs (https://example.com) first')
})

it('drops the link when the text changed while the dialog was open', () => {
  const field = renderBody('Read the docs first', 5, 13)
  fireEvent.keyDown(field, { key: 'k', ...modifier })
  fireEvent.change(field, { target: { value: 'Another reply' } })
  const input = screen.getByRole('textbox', { name: 'Link URL' })
  fireEvent.change(input, { target: { value: 'https://example.com' } })
  fireEvent.submit(input.closest('form')!)
  expect(field.value).toBe('Another reply')
})

it('closes the dialog when the box moves to another conversation', () => {
  const view = render(<Body initial="" scope="thread-1" />)
  const field = view.container.querySelector('textarea')!
  fireEvent.keyDown(field, { key: 'k', ...modifier })
  expect(screen.getByRole('dialog')).toBeTruthy()
  view.rerender(<Body initial="" scope="thread-2" />)
  expect(screen.queryByRole('dialog')).toBeNull()
  view.rerender(<Body initial="" scope="thread-1" />)
  expect(screen.queryByRole('dialog')).toBeNull()
})

it('labels the link with the text given in the dialog', () => {
  const field = renderBody('Read the docs first', 5, 13)
  fireEvent.keyDown(field, { key: 'k', ...modifier })
  const text = screen.getByRole('textbox', { name: 'Text' }) as HTMLInputElement
  expect(text.value).toBe('the docs')
  fireEvent.change(text, { target: { value: 'the guide' } })
  const input = screen.getByRole('textbox', { name: 'Link URL' })
  fireEvent.change(input, { target: { value: 'https://example.com' } })
  fireEvent.submit(input.closest('form')!)
  expect(field.value).toBe('Read the guide (https://example.com) first')
  cleanup()
  const caret = renderBody('Seethis', 3, 3)
  fireEvent.keyDown(caret, { key: 'k', ...modifier })
  fireEvent.change(screen.getByRole('textbox', { name: 'Text' }), { target: { value: 'docs' } })
  const url = screen.getByRole('textbox', { name: 'Link URL' })
  fireEvent.change(url, { target: { value: 'https://example.com' } })
  fireEvent.submit(url.closest('form')!)
  expect(caret.value).toBe('See docs (https://example.com) this')
})

it('offers no text field for a selection spanning lines, and keeps its line breaks', () => {
  const field = renderBody('Read\nthe docs', 0, 13)
  fireEvent.keyDown(field, { key: 'k', ...modifier })
  expect(screen.queryByRole('textbox', { name: 'Text' })).toBeNull()
  const input = screen.getByRole('textbox', { name: 'Link URL' })
  fireEvent.change(input, { target: { value: 'https://example.com' } })
  fireEvent.submit(input.closest('form')!)
  expect(field.value).toBe('Read\nthe docs (https://example.com)')
})
