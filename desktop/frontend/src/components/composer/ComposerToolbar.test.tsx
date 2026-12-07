import { afterEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { Editor } from '@tiptap/core'
import type { Editor as ReactEditor } from '@tiptap/react'
import { Image } from '@tiptap/extension-image'
import { StarterKit } from '@tiptap/starter-kit'
import { isMac, setShortcutOverrides } from '../../lib/shortcuts'
import { ComposerToolbar } from './ComposerToolbar'
import { ComposerLink } from './composerLink'

let editor: Editor | null = null

function renderToolbar() {
  editor = new Editor({ extensions: [StarterKit] })
  return render(<ComposerToolbar editor={editor as unknown as ReactEditor} />)
}

afterEach(() => {
  cleanup()
  editor?.destroy()
  editor = null
})

describe('ComposerToolbar link dialog', () => {
  it('centers its backdrop within the composer and consumes composer shortcuts', () => {
    editor = new Editor({ extensions: [StarterKit] })
    let shortcuts = 0
    const view = render(
      <div data-composer="" style={{ position: 'relative' }} onKeyDown={() => shortcuts++}>
        <ComposerToolbar editor={editor as unknown as ReactEditor} />
      </div>,
    )
    fireEvent.click(screen.getByTitle(/^Link\b/))
    const dialog = screen.getByRole('dialog')
    const backdrop = dialog.parentElement!
    expect(backdrop.parentElement).toBe(view.container.querySelector('[data-composer]'))
    expect(backdrop.style.position).toBe('absolute')
    fireEvent.keyDown(screen.getByRole('textbox', { name: 'Link URL' }), { key: 'Enter', ctrlKey: true })
    expect(shortcuts).toBe(0)
  })

  function openLink() {
    renderToolbar()
    act(() => {
      editor!.commands.setContent('<p>Selected words and other words</p>')
      editor!.commands.setTextSelection({ from: 1, to: 15 })
    })
    fireEvent.click(screen.getByTitle(/^Link\b/))
  }

  it('applies a link to the preserved text selection when submitted', () => {
    openLink()
    const input = screen.getByRole('textbox', { name: 'Link URL' })
    expect(document.activeElement).toBe(input)
    fireEvent.change(input, { target: { value: ' https://example.com/ ' } })
    fireEvent.submit(input.closest('form')!)
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(editor!.getHTML()).toContain('href="https://example.com/"')
    expect(editor!.getHTML()).toContain('>Selected words</a> and other words')
  })

  it('wraps keyboard focus in both directions within the link dialog', () => {
    openLink()
    fireEvent.change(screen.getByRole('textbox', { name: 'Link URL' }), { target: { value: 'https://example.com/' } })
    const close = screen.getByRole('button', { name: 'Close' })
    const save = screen.getByRole('button', { name: 'Save' })
    save.focus()
    expect(fireEvent.keyDown(save, { key: 'Tab' })).toBe(false)
    expect(document.activeElement).toBe(close)
    expect(fireEvent.keyDown(close, { key: 'Tab', shiftKey: true })).toBe(false)
    expect(document.activeElement).toBe(save)
  })

  it('runs plain-text undo and redo while keeping editing chords inside the dialog', () => {
    openLink()
    const input = screen.getByRole('textbox', { name: 'Link URL' })
    const previous = document.execCommand
    const commands: string[] = []
    document.execCommand = (command) => {
      commands.push(command)
      return true
    }
    try {
      const modifier = isMac ? { metaKey: true } : { ctrlKey: true }
      expect(fireEvent.keyDown(input, { key: 'z', ...modifier })).toBe(false)
      expect(fireEvent.keyDown(input, { key: 'z', shiftKey: true, ...modifier })).toBe(false)
      expect(fireEvent.keyDown(input, { key: 'y', ...modifier })).toBe(false)
      expect(commands).toEqual(['undo', 'redo', 'redo'])
    } finally {
      document.execCommand = previous
    }
  })

  it('leaves the message unchanged when cancelled or dismissed with Escape', () => {
    openLink()
    const before = editor!.getHTML()
    fireEvent.change(screen.getByRole('textbox', { name: 'Link URL' }), { target: { value: 'https://example.com/' } })
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(editor!.getHTML()).toBe(before)
    fireEvent.click(screen.getByTitle(/^Link\b/))
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(editor!.getHTML()).toBe(before)
  })

  it('prefills the text with the selection and relabels the link with new text', () => {
    openLink()
    const text = screen.getByRole('textbox', { name: 'Text' }) as HTMLInputElement
    expect(text.value).toBe('Selected words')
    fireEvent.change(text, { target: { value: 'Docs' } })
    const input = screen.getByRole('textbox', { name: 'Link URL' })
    fireEvent.change(input, { target: { value: 'https://example.com/' } })
    fireEvent.submit(input.closest('form')!)
    expect(editor!.getHTML()).toBe(
      '<p><a target="_blank" rel="noopener noreferrer nofollow" href="https://example.com/">Docs</a> and other words</p>',
    )
  })

  it('inserts the text given at a bare caret', () => {
    renderToolbar()
    act(() => {
      editor!.commands.setContent('<p>See .</p>')
      editor!.commands.setTextSelection(5)
    })
    fireEvent.click(screen.getByTitle(/^Link\b/))
    expect((screen.getByRole('textbox', { name: 'Text' }) as HTMLInputElement).value).toBe('')
    fireEvent.change(screen.getByRole('textbox', { name: 'Text' }), { target: { value: 'the docs' } })
    const input = screen.getByRole('textbox', { name: 'Link URL' })
    fireEvent.change(input, { target: { value: 'https://example.com/' } })
    fireEvent.submit(input.closest('form')!)
    expect(editor!.getHTML()).toContain('See <a')
    expect(editor!.getHTML()).toContain('href="https://example.com/">the docs</a>.')
  })

  function renderLinkEditor(content: string) {
    editor = new Editor({
      element: document.body.appendChild(document.createElement('div')),
      extensions: [StarterKit.configure({ link: false }), ComposerLink.configure({ openOnClick: false })],
      content,
    })
    render(<ComposerToolbar editor={editor as unknown as ReactEditor} />)
  }

  function submitLink(text: string, url: string) {
    fireEvent.change(screen.getByRole('textbox', { name: 'Text' }), { target: { value: text } })
    const input = screen.getByRole('textbox', { name: 'Link URL' })
    fireEvent.change(input, { target: { value: url } })
    fireEvent.submit(input.closest('form')!)
  }

  it('gives relabelled text of an existing link the new address', () => {
    renderLinkEditor('<p><a href="https://example.com/old">Old docs</a></p>')
    act(() => {
      editor!.commands.setTextSelection({ from: 5, to: 9 })
    })
    fireEvent.click(screen.getByTitle(/^Link\b/))
    submitLink('guide', 'https://example.com/new')
    expect(editor!.getHTML()).toContain('href="https://example.com/old">Old </a>')
    expect(editor!.getHTML()).toContain('href="https://example.com/new">guide</a>')
  })

  it('keeps the address given when relabelling part of a link that shows its URL', () => {
    renderLinkEditor('<p><a href="https://example.com">https://example.com</a></p>')
    act(() => {
      editor!.commands.setTextSelection({ from: 9, to: 16 })
    })
    fireEvent.click(screen.getByTitle(/^Link\b/))
    submitLink('newsite', 'https://example.com')
    expect(editor!.getHTML()).toContain('href="https://example.com">https://newsite.com</a>')
  })

  it('links new text over a selection that starts in inline code', () => {
    renderLinkEditor('<p><code>code</code> text</p>')
    act(() => {
      editor!.commands.setTextSelection({ from: 1, to: 10 })
    })
    fireEvent.click(screen.getByTitle(/^Link\b/))
    submitLink('docs', 'https://example.com/')
    expect(editor!.getHTML()).toContain('href="https://example.com/">docs</a>')
    expect(editor!.getHTML()).not.toContain('<code>')
  })

  it('leaves a code block as it is rather than writing an unlinked label', () => {
    renderLinkEditor('<pre><code>some code</code></pre>')
    act(() => {
      editor!.commands.setTextSelection({ from: 1, to: 5 })
    })
    const before = editor!.getHTML()
    fireEvent.click(screen.getByTitle(/^Link\b/))
    submitLink('docs', 'https://example.com/')
    expect(editor!.getHTML()).toBe(before)
  })

  it('relabels the whole message after Select All', () => {
    renderLinkEditor('<p>Old words</p>')
    act(() => {
      editor!.commands.selectAll()
    })
    fireEvent.click(screen.getByTitle(/^Link\b/))
    expect((screen.getByRole('textbox', { name: 'Text' }) as HTMLInputElement).value).toBe('Old words')
    submitLink('New words', 'https://example.com/')
    expect(editor!.getHTML()).toContain('href="https://example.com/">New words</a></p>')
  })

  it('leaves a selected image as it is', () => {
    editor = new Editor({
      element: document.body.appendChild(document.createElement('div')),
      extensions: [StarterKit.configure({ link: false }), ComposerLink.configure({ openOnClick: false }), Image],
      content: '<img src="https://example.com/a.png"><p>After</p>',
    })
    render(<ComposerToolbar editor={editor as unknown as ReactEditor} />)
    act(() => {
      editor!.commands.setNodeSelection(0)
    })
    const before = editor!.getHTML()
    fireEvent.click(screen.getByTitle(/^Link\b/))
    const input = screen.getByRole('textbox', { name: 'Link URL' })
    fireEvent.change(input, { target: { value: 'https://example.com/' } })
    fireEvent.submit(input.closest('form')!)
    expect(editor!.getHTML()).toBe(before)
  })

  it('offers no text field for a selection over a line break', () => {
    renderLinkEditor('<p>one<br>two</p>')
    act(() => {
      editor!.commands.setTextSelection({ from: 1, to: 8 })
    })
    fireEvent.click(screen.getByTitle(/^Link\b/))
    expect(screen.queryByRole('textbox', { name: 'Text' })).toBeNull()
  })

  it('edits the link whose address it shows where two links meet', () => {
    renderLinkEditor('<p><a href="https://example.com/a">One</a><a href="https://example.com/b">Two</a></p>')
    act(() => {
      editor!.commands.setTextSelection(4)
    })
    fireEvent.click(screen.getByTitle(/^Link\b/))
    expect((screen.getByRole('textbox', { name: 'Link URL' }) as HTMLInputElement).value).toBe('https://example.com/a')
    expect((screen.getByRole('textbox', { name: 'Text' }) as HTMLInputElement).value).toBe('One')
    submitLink('First', 'https://example.com/a')
    expect(editor!.getHTML()).toContain('href="https://example.com/a">First</a>')
    expect(editor!.getHTML()).toContain('href="https://example.com/b">Two</a>')
  })

  it('prefills an existing link and can remove it while retaining the text', () => {
    renderToolbar()
    act(() => {
      editor!.commands.setContent('<p><a href="https://example.com/">Existing link</a></p>')
      editor!.commands.setTextSelection(4)
    })
    fireEvent.click(screen.getByTitle(/^Link\b/))
    expect((screen.getByRole('textbox', { name: 'Link URL' }) as HTMLInputElement).value).toBe('https://example.com/')
    expect((screen.getByRole('textbox', { name: 'Text' }) as HTMLInputElement).value).toBe('Existing link')
    fireEvent.click(screen.getByRole('button', { name: 'Remove link' }))
    expect(editor!.getHTML()).toBe('<p>Existing link</p>')
    expect(screen.queryByRole('dialog')).toBeNull()
  })
})

describe('ComposerToolbar link shortcut', () => {
  const modifier = isMac ? { metaKey: true } : { ctrlKey: true }

  afterEach(() => setShortcutOverrides({}))

  function renderLinkingEditor() {
    editor = new Editor({
      element: document.body.appendChild(document.createElement('div')),
      extensions: [StarterKit.configure({ link: false }), ComposerLink.configure({ openOnClick: false })],
      content: '<p>Selected words</p>',
    })
    render(<ComposerToolbar editor={editor as unknown as ReactEditor} />)
    act(() => {
      editor!.commands.setTextSelection({ from: 1, to: 9 })
    })
  }

  it('opens the link dialog from the body and keeps the keystroke from the window', () => {
    renderLinkingEditor()
    let reachedWindow = 0
    const onWindow = () => reachedWindow++
    window.addEventListener('keydown', onWindow)
    try {
      expect(fireEvent.keyDown(editor!.view.dom, { key: 'k', ...modifier })).toBe(false)
      expect(reachedWindow).toBe(0)
    } finally {
      window.removeEventListener('keydown', onWindow)
    }
    const input = screen.getByRole('textbox', { name: 'Link URL' })
    fireEvent.change(input, { target: { value: 'https://example.com/' } })
    fireEvent.submit(input.closest('form')!)
    expect(editor!.getHTML()).toContain('href="https://example.com/">Selected</a> words')
  })

  it('runs ahead of the formatting keys when rebound onto one', () => {
    setShortcutOverrides({ 'compose.link': { mod: true, key: 'b' } })
    renderLinkingEditor()
    fireEvent.keyDown(editor!.view.dom, { key: 'b', ...modifier })
    expect(screen.getByRole('dialog')).toBeTruthy()
    expect(editor!.getHTML()).toBe('<p>Selected words</p>')
  })

  it('shows the shortcut on the button', () => {
    renderToolbar()
    expect(screen.getByTitle(/^Link/).title).toBe(isMac ? 'Link (⌘K)' : 'Link (Ctrl+K)')
  })
})

describe('ComposerToolbar Markdown help', () => {
  it('keeps the Markdown examples out of the toolbar until the icon is clicked', () => {
    const { container } = renderToolbar()
    expect(container.textContent).not.toContain('**bold**')
    expect(screen.queryByRole('dialog')).toBeNull()

    fireEvent.click(screen.getByTitle('Markdown'))

    const help = screen.getByRole('dialog')
    expect(help.textContent).toContain('Type these and they format as you write')
    expect(help.textContent).toContain('**bold**')
    expect(help.textContent).toContain('# heading')
    expect(help.textContent).toContain('- list')
  })

  it('closes on a second click, on Escape and on a click elsewhere', () => {
    renderToolbar()
    const button = screen.getByTitle('Markdown')

    fireEvent.click(button)
    fireEvent.click(button)
    expect(screen.queryByRole('dialog')).toBeNull()

    fireEvent.click(button)
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(screen.queryByRole('dialog')).toBeNull()

    fireEvent.click(button)
    fireEvent.pointerDown(document.body)
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('leaves focus in the editor when the icon or the popover is pressed', () => {
    renderToolbar()
    const button = screen.getByTitle('Markdown')

    // fireEvent.mouseDown returns false once the default, moving focus, is prevented.
    expect(fireEvent.mouseDown(button)).toBe(false)
    fireEvent.click(button)
    expect(fireEvent.mouseDown(screen.getByRole('dialog'))).toBe(false)
  })
})
