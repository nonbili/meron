import { testAccount } from '../../test/account'
import { afterEach, beforeEach, describe, expect, it, mock } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import type { Editor } from '@tiptap/react'
import * as tiptapReact from '@tiptap/react'
import { accounts$ } from '../../states/accounts'
import { settings$ } from '../../states/settings'
import type { Account } from '../../types'

// The card's editors are real; this only captures the instance each one returns
// so a test can type into it the way the user would. The snapshot is taken
// before the module is replaced, or the delegation below would call itself.
const realTiptap = { ...tiptapReact }
let editors: Editor[] = []
mock.module('@tiptap/react', () => ({
  ...realTiptap,
  useEditor: (options: Parameters<typeof tiptapReact.useEditor>[0], deps?: unknown[]) => {
    const editor = realTiptap.useEditor(options, deps)
    if (editor && !editors.includes(editor)) editors.push(editor)
    return editor
  },
}))

const { AccountSignatureCard } = await import('./SignatureSettingsCard')

const account = (id: string, html: string, mode: 'global' | 'none' | 'custom' = 'custom'): Account =>
  testAccount({
    id,
    email: `${id}@example.com`,
    display_name: id,
    provider: 'custom',
    auth_type: 'password',
    imap_host: 'imap.example.com',
    imap_port: 993,
    smtp_host: 'smtp.example.com',
    smtp_port: 465,
    tls: true,
    signature: { mode, html },
  })

type Call = { command: string; payload: any }

// What a card writes for an account saved by a single-signature build: its one
// signature as a list of one, under the id it is read with.
const single = (html: string, mode: 'global' | 'none' | 'custom' = 'custom') => ({
  mode,
  html,
  signatures: [{ id: 'default', name: '', html }],
  defaultId: 'default',
})

describe('AccountSignatureCard', () => {
  let calls: Call[] = []

  beforeEach(() => {
    calls = []
    editors = []
    settings$.signature.set('')
    // 'c' follows the app-wide signature: switching to it is what tells a
    // flush filed under the *current* mode apart from one filed under the mode
    // its own account had.
    accounts$.set([account('a', '<p>A</p>'), account('b', '<p>B</p>'), account('c', '', 'global')])
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            return {}
          },
        },
      },
    }
  })

  afterEach(cleanup)

  const signatureCalls = () => calls.filter((call) => call.command === 'account.setSignature')
  const editorHtml = () => editors[editors.length - 1]?.getHTML() ?? ''
  const type = async (html: string) => {
    await act(async () => {
      editors[editors.length - 1]?.commands.setContent(html)
    })
  }

  it('seeds a switched-to account with its own signature, not the previous one', async () => {
    const view = render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    expect(editorHtml()).toBe('<p>A</p>')

    await act(async () => {
      view.rerender(<AccountSignatureCard account={accounts$.peek()[1]} />)
    })

    expect(editorHtml()).toBe('<p>B</p>')
    // Re-seeding is not an edit: nothing should have been written anywhere.
    expect(signatureCalls()).toEqual([])
  })

  it('files an edit still pending at the moment of the switch against the account it was typed in', async () => {
    const view = render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    await type('<p>A, edited</p>')

    // The switch unmounts A's editor before its debounce has elapsed. The
    // account switched to follows the app-wide signature, so a flush that took
    // its mode from the card rather than from the editor's own account would
    // file A's text as 'global' and quietly turn A's custom signature off.
    await act(async () => {
      view.rerender(<AccountSignatureCard account={accounts$.peek()[2]} />)
    })

    expect(signatureCalls()).toHaveLength(1)
    expect(signatureCalls()[0].payload).toEqual({
      id: 'a',
      signature: single('<p>A, edited</p>'),
    })
  })

  it('keeps the mode the user just picked when a pending edit lands after it', async () => {
    render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    await type('<p>A, edited</p>')

    const select = document.querySelector('select') as HTMLSelectElement
    await act(async () => {
      select.value = 'none'
      select.dispatchEvent(new Event('change', { bubbles: true }))
      await new Promise((resolve) => setTimeout(resolve, 700))
    })

    const written = signatureCalls()
    expect(written.map((call) => call.payload.id)).toEqual(['a', 'a'])
    // Whatever order they were queued in, the account is left opted out — with
    // the text preserved, so starting with it again restores it.
    expect(written[written.length - 1].payload.signature).toEqual(single('<p>A, edited</p>', 'none'))
  })

  it('goes back to the stored signature when the write is rejected', async () => {
    ;(window as any).go.main.App.Invoke = async (command: string, payload: unknown) => {
      calls.push({ command, payload })
      if (command === 'account.setSignature') throw new Error('write failed')
      return {}
    }
    render(<AccountSignatureCard account={accounts$.peek()[0]} />)

    const select = document.querySelector('select') as HTMLSelectElement
    await act(async () => {
      select.value = 'none'
      select.dispatchEvent(new Event('change', { bubbles: true }))
      await new Promise((resolve) => setTimeout(resolve, 20))
    })

    // The rejected choice must not stay on screen: the account still has its
    // custom signature, and the card has to say so.
    expect((document.querySelector('select') as HTMLSelectElement).value).toBe('sig:default')
  })

  it('writes an edit to the account being shown when nothing else changed', async () => {
    render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    await type('<p>A, edited</p>')

    // The debounce, rather than an unmount, carries this one.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 700))
    })

    expect(signatureCalls()).toHaveLength(1)
    expect(signatureCalls()[0].payload).toEqual({
      id: 'a',
      signature: single('<p>A, edited</p>'),
    })
  })

  it('adds, renames and picks signatures, and starts the account with the one picked', async () => {
    const randomUUID = crypto.randomUUID
    let next = 0
    crypto.randomUUID = (() => `new-${++next}`) as typeof crypto.randomUUID
    try {
      render(<AccountSignatureCard account={accounts$.peek()[0]} />)
      const add = Array.from(document.querySelectorAll('button')).find((b) => b.textContent?.includes('Add'))!
      await act(async () => {
        add.click()
      })
      // The new one opens for editing, under a numbered name.
      const names = () => Array.from(document.querySelectorAll('input[type="text"]')) as HTMLInputElement[]
      expect(names().map((input) => input.value)).toEqual(['', 'Signature 2'])
      await type('<p>Hola</p>')
      await act(async () => {
        fireEvent.change(names()[1], { target: { value: 'Español' } })
      })
      const select = document.querySelector('select') as HTMLSelectElement
      await act(async () => {
        select.value = 'sig:new-1'
        select.dispatchEvent(new Event('change', { bubbles: true }))
        await new Promise((resolve) => setTimeout(resolve, 700))
      })
      expect(signatureCalls().at(-1)?.payload).toEqual({
        id: 'a',
        signature: {
          mode: 'custom',
          html: '<p>Hola</p>',
          signatures: [
            { id: 'default', name: '', html: '<p>A</p>' },
            { id: 'new-1', name: 'Español', html: '<p>Hola</p>' },
          ],
          defaultId: 'new-1',
        },
      })
    } finally {
      crypto.randomUUID = randomUUID
    }
  })

  it('deleting the signature an account starts with hands that to the next, and can be undone', async () => {
    accounts$.set([
      {
        ...account('a', ''),
        signature: {
          mode: 'custom',
          html: '<p>Ping</p>',
          signatures: [
            { id: 'en', name: 'English', html: '<p>Ping</p>' },
            { id: 'es', name: 'Español', html: '<p>Ping (ES)</p>' },
          ],
          defaultId: 'en',
        },
      },
    ])
    render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    const remove = document.querySelector('button[aria-label="Delete English"]') as HTMLButtonElement
    await act(async () => {
      remove.click()
    })
    expect(signatureCalls().at(-1)?.payload.signature).toEqual({
      mode: 'custom',
      html: '<p>Ping (ES)</p>',
      signatures: [{ id: 'es', name: 'Español', html: '<p>Ping (ES)</p>' }],
      defaultId: 'es',
    })
    const { ui$ } = await import('../../states/ui')
    await act(async () => {
      ;(ui$.toastUndo.peek() as () => void)()
    })
    expect(signatureCalls().at(-1)?.payload.signature.defaultId).toBe('en')
    expect(signatureCalls().at(-1)?.payload.signature.signatures).toHaveLength(2)
  })

  it('undoing a delete brings back only that signature, keeping what was changed since', async () => {
    accounts$.set([
      {
        ...account('a', ''),
        signature: {
          mode: 'custom',
          html: '<p>Ping</p>',
          signatures: [
            { id: 'en', name: 'English', html: '<p>Ping</p>' },
            { id: 'es', name: 'Español', html: '<p>Ping (ES)</p>' },
          ],
          defaultId: 'en',
        },
      },
    ])
    render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    await act(async () => {
      ;(document.querySelector('button[aria-label="Delete Español"]') as HTMLButtonElement).click()
    })
    const { ui$ } = await import('../../states/ui')
    const undo = ui$.toastUndo.peek() as () => void
    // English is edited and renamed after the delete.
    await type('<p>Ping, edited</p>')
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 700))
    })
    const name = document.querySelector('input[type="text"]') as HTMLInputElement
    await act(async () => {
      fireEvent.change(name, { target: { value: 'English (US)' } })
    })
    await act(async () => {
      undo()
    })
    expect(signatureCalls().at(-1)?.payload.signature).toEqual({
      mode: 'custom',
      html: '<p>Ping, edited</p>',
      signatures: [
        { id: 'en', name: 'English (US)', html: '<p>Ping, edited</p>' },
        { id: 'es', name: 'Español', html: '<p>Ping (ES)</p>' },
      ],
      defaultId: 'en',
    })
  })

  it('keeps text typed just before a delete for its undo', async () => {
    accounts$.set([
      {
        ...account('a', ''),
        signature: {
          mode: 'custom',
          html: '<p>Ping</p>',
          signatures: [{ id: 'en', name: 'English', html: '<p>Ping</p>' }],
          defaultId: 'en',
        },
      },
    ])
    render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    await type('<p>Ping, edited</p>')
    // Deleted before the edit settled: the editor closing flushes it.
    await act(async () => {
      ;(document.querySelector('button[aria-label="Delete English"]') as HTMLButtonElement).click()
    })
    expect(signatureCalls().at(-1)?.payload.signature).toEqual({ mode: 'none', html: '', signatures: [] })
    const { ui$ } = await import('../../states/ui')
    await act(async () => {
      ;(ui$.toastUndo.peek() as () => void)()
    })
    expect(signatureCalls().at(-1)?.payload.signature).toEqual({
      mode: 'custom',
      html: '<p>Ping, edited</p>',
      signatures: [{ id: 'en', name: 'English', html: '<p>Ping, edited</p>' }],
      defaultId: 'en',
    })
  })

  it("keeps a single-signature build's text when an opted-out account is saved", async () => {
    accounts$.set([account('a', '<p>A</p>', 'none')])
    render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    await act(async () => {
      fireEvent.change(document.querySelector('input[type="text"]') as HTMLInputElement, {
        target: { value: 'Work' },
      })
    })
    expect(signatureCalls().at(-1)?.payload.signature).toEqual({
      mode: 'none',
      html: '<p>A</p>',
      signatures: [{ id: 'default', name: 'Work', html: '<p>A</p>' }],
      defaultId: 'default',
    })
  })

  it('shows a custom account with a blank signature as sending none', async () => {
    accounts$.set([account('a', '')])
    render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    expect((document.querySelector('select') as HTMLSelectElement).value).toBe('none')
  })

  it('keeps hosted and embedded images, animated GIFs included', async () => {
    const hosted = 'src="https://example.com/logo.gif" alt="logo"'
    const embedded = 'src="data:image/gif;base64,R0lGODlhAQABAAAAACw="'
    render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    await type(`<p>A</p><img ${hosted}><img ${embedded}>`)
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 700))
    })

    expect(signatureCalls()).toHaveLength(1)
    const saved = signatureCalls()[0].payload.signature.html
    expect(saved).toContain(hosted)
    expect(saved).toContain(embedded)
  })

  const settle = () =>
    act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 700))
    })

  it('saves HTML written as source, as the editor keeps it', async () => {
    const view = render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    fireEvent.click(view.getByTitle('Edit HTML'))

    const source = view.container.querySelector('textarea')!
    expect(source.value).toBe('<p>A</p>')

    const logo = '<img src="https://example.com/logo.gif" alt="logo">'
    fireEvent.change(source, { target: { value: `<p>A</p>${logo}` } })
    // What the user typed stays as typed, even though the editor normalizes it.
    expect(source.value).toBe(`<p>A</p>${logo}`)
    await settle()

    expect(signatureCalls()).toHaveLength(1)
    // No editor-only class on the image, and no empty paragraph after it.
    expect(signatureCalls()[0].payload.signature.html).toBe(`<p>A</p>${logo}`)

    // Nothing here is lost in saving, so there is nothing to warn about.
    expect(view.queryByText(/Not supported in signatures/)).toBeNull()

    fireEvent.click(view.getByTitle('Edit HTML'))
    expect(view.container.querySelector('textarea')).toBeNull()
  })

  it('keeps imported text color and typography in the stored signature and when reopened', async () => {
    const styled =
      '<p><span style="color: #365486; font-size: 12px; font-family: Arial, sans-serif;">Jane Doe</span></p>'
    const view = render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    fireEvent.click(view.getByTitle('Edit HTML'))
    fireEvent.change(view.container.querySelector('textarea')!, { target: { value: styled } })
    expect(view.queryByText(/Not supported in signatures/)).toBeNull()
    await settle()
    expect(signatureCalls().at(-1)?.payload.signature.html).toBe(styled)
    fireEvent.click(view.getByTitle('Edit HTML'))
    fireEvent.click(view.getByTitle('Edit HTML'))
    expect(view.container.querySelector('textarea')?.value).toBe(styled)
  })

  it('warns about markup the saved signature loses, and previews what it keeps', async () => {
    const view = render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    fireEvent.click(view.getByTitle('Edit HTML'))
    const source = view.container.querySelector('textarea')!
    fireEvent.change(source, { target: { value: '<table><tr><td style="color: red">Ping</td></tr></table>' } })

    expect(view.getByText(/Not supported in signatures/).textContent).toContain('<table>, style')
    // The preview is the saved result, and only the source can change it.
    const preview = view.container.querySelector('.tiptap-body')!
    expect(preview.textContent).toBe('Ping')
    expect(preview.getAttribute('contenteditable')).toBe('false')

    fireEvent.click(view.getByTitle('Edit HTML'))
    expect(preview.getAttribute('contenteditable')).toBe('true')
  })

  it('keeps a linked logo when editing the signature source', async () => {
    const linked =
      '<a href="https://example.invalid/contact"><img src="https://example.invalid/logo.png" alt="Logo" width="80"></a>'
    const view = render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    fireEvent.click(view.getByTitle('Edit HTML'))
    fireEvent.change(view.container.querySelector('textarea')!, { target: { value: '<p>Name</p>' + linked } })
    expect(view.queryByText(/Not supported in signatures/)).toBeNull()
    await settle()
    expect(signatureCalls().at(-1)?.payload.signature.html).toBe('<p>Name</p>' + linked)
  })

  it('leaves an image link alone while the preview is read-only for the source', async () => {
    const linked =
      '<a href="https://example.invalid/contact"><img src="https://example.invalid/logo.png" alt="Logo"></a>'
    const view = render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    fireEvent.click(view.getByTitle('Edit HTML'))
    fireEvent.change(view.container.querySelector('textarea')!, { target: { value: '<p>Name</p>' + linked } })
    await settle()
    expect(editorHtml()).toContain(linked)
    fireEvent.click(view.getByRole('button', { name: 'Remove link' }))
    await settle()
    expect(editorHtml()).toContain(linked)
  })

  it('puts a dropped image where it was dropped, leaving the selection alone', async () => {
    render(<AccountSignatureCard account={accounts$.peek()[0]} />)
    const editor = editors[editors.length - 1]
    await type('<p>Alice</p><p>Bob</p>')
    // "Alice" selected; the drop lands after "Bob".
    await act(async () => {
      editor.commands.setTextSelection({ from: 1, to: 6 })
    })
    const end = editor.state.doc.content.size
    editor.view.posAtCoords = () => ({ pos: end, inside: -1 })

    const file = new File([new Uint8Array([71, 73, 70])], 'logo.gif', { type: 'image/gif' })
    const event = { clientX: 0, clientY: 0, dataTransfer: { files: [file], items: [] }, preventDefault() {} }
    await act(async () => {
      editor.view.someProp('handleDrop', (handle) => handle(editor.view, event as any, null as any, false))
      await new Promise((resolve) => setTimeout(resolve, 50))
    })

    const html = editor.getHTML()
    expect(html).toContain('<p>Alice</p>')
    expect(html.indexOf('<img')).toBeGreaterThan(html.indexOf('Bob'))
    expect(html).toContain('src="data:image/gif;base64,')
  })
})
