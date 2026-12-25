import { testAccount } from '../../test/account'
import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import type { Account, Message } from '../../types'
import { accounts$ } from '../../states/accounts'
import { compose$ } from '../../states/composeState'
import { mail$ } from '../../states/mail'
import { ui$ } from '../../states/ui'
import { QuickReplyComposer } from './QuickReplyComposer'

const account: Account = testAccount({
  id: 'acc-1',
  email: 'me@example.com',
  display_name: 'Me',
  provider: 'custom',
  auth_type: 'password',
  imap_host: 'imap.example.com',
  imap_port: 993,
  smtp_host: 'smtp.example.com',
  smtp_port: 465,
  tls: true,
})

const thread: Message = {
  id: 'root',
  account_id: 'acc-1',
  folder_id: 'INBOX',
  thread_id: 't-1',
  from_name: 'Them',
  from_addr: 'them@example.com',
  to: 'me@example.com',
  subject: 'Plans',
  preview: '',
  body: '',
  date: 1000,
  unread: false,
  starred: false,
  has_attachments: false,
}

const reset = () => {
  cleanup()
  compose$.composer.set('')
  compose$.composerAttachments.set([])
  mail$.threads.set([])
  mail$.messages.set([])
  ui$.selectedThread.set('')
  accounts$.set([])
}

describe('QuickReplyComposer focus', () => {
  beforeEach(() => {
    reset()
    ui$.selectedAccount.set('acc-1')
    accounts$.set([account])
    mail$.threads.set([thread])
    mail$.messages.set([thread])
    ui$.selectedThread.set('t-1')
    ;(window as any).go = { main: { App: { Invoke: async () => ({}) } } }
  })
  afterEach(reset)

  it('stays in the text when a control is pressed while typing', () => {
    const view = render(<QuickReplyComposer />)
    const textarea = view.container.querySelector('textarea')!
    textarea.focus()

    expect(fireEvent.mouseDown(view.getByTitle('Attach files'))).toBe(false)
    const more = view.getByTitle('More actions')
    expect(fireEvent.mouseDown(more)).toBe(false)
    fireEvent.click(more, { detail: 1 })
    expect(fireEvent.mouseDown(view.getByText('Open full editor'))).toBe(false)
    expect(document.activeElement).toBe(textarea)
  })

  it('schedules the reply from the + menu', async () => {
    const calls: { command: string; payload: any }[] = []
    ;(window as any).go.main.App.Invoke = async (command: string, payload: unknown) => {
      calls.push({ command, payload })
      return {}
    }
    mail$.messages.set([{ ...thread, message_id: 'root@example.com' }])
    const view = render(<QuickReplyComposer />)
    fireEvent.click(view.getByTitle('More actions'))
    // Nothing written yet: nothing to schedule.
    expect(view.getByText('Send later').closest('button')!.disabled).toBe(true)

    await act(async () => compose$.composer.set('See you then'))
    fireEvent.click(view.getByText('Send later'))
    await act(async () => {
      fireEvent.click(view.getByText('Tomorrow morning'))
      await new Promise((resolve) => setTimeout(resolve, 0))
    })

    const scheduled = calls.find((call) => call.command === 'scheduled.create')!
    expect(scheduled.payload.body).toBe('See you then')
    expect(scheduled.payload.send_at * 1000).toBeGreaterThan(Date.now())
    expect(calls.some((call) => call.command === 'mail.send')).toBe(false)
    expect(view.queryByText('Tomorrow morning')).toBeNull()
  })

  it('lets a control take the focus when the text did not have it', () => {
    const view = render(<QuickReplyComposer />)
    expect(fireEvent.mouseDown(view.getByTitle('More actions'))).toBe(true)
  })

  it('hands the focus back to the text when an attachment is removed from the keyboard', async () => {
    compose$.composerAttachments.set([
      {
        id: 'reply-file',
        filename: 'notes.txt',
        mime: 'text/plain',
        size: 1,
        data: 'YQ==',
      },
    ])
    const view = render(<QuickReplyComposer />)
    const textarea = view.container.querySelector('textarea')!
    const remove = view.getByTitle('Remove attachment')
    remove.focus()
    await act(async () => fireEvent.click(remove))

    expect(view.queryByTitle('notes.txt')).toBeNull()
    expect(document.activeElement).toBe(textarea)
  })

  it('takes the focus into an attachment preview and gives it back to the text', async () => {
    compose$.composerAttachments.set([
      {
        id: 'reply-image',
        filename: 'photo.png',
        mime: 'image/png',
        size: 1,
        data: 'YQ==',
      },
    ])
    const view = render(<QuickReplyComposer />)
    const textarea = view.container.querySelector('textarea')!
    textarea.focus()

    const chip = view.getByTitle('photo.png')
    fireEvent.mouseDown(chip)
    await act(async () => fireEvent.click(chip))
    const close = document.querySelector<HTMLButtonElement>('[role="dialog"] button')!
    expect(document.activeElement).toBe(close)

    // Keys pressed on it stay out of the app's shortcuts.
    const reached: string[] = []
    const onKey = (event: KeyboardEvent) => reached.push(event.key)
    window.addEventListener('keydown', onKey)
    fireEvent.keyDown(close, { key: 'e' })
    fireEvent.keyDown(close, { key: '#', shiftKey: true })
    // Window commands still get through.
    fireEvent.keyDown(close, { key: 'w', ctrlKey: true })
    window.removeEventListener('keydown', onKey)
    expect(reached).toEqual(['w'])
    // Tab doesn't move the focus out to the page behind.
    expect(fireEvent.keyDown(close, { key: 'Tab' })).toBe(false)

    // Esc still closes it.
    await act(async () => fireEvent.keyDown(close, { key: 'Escape' }))
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    expect(document.activeElement).toBe(textarea)
  })
})
