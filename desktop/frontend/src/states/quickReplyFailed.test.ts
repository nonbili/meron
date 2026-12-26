import { useQuickReplyDraftFixture } from './quickReplyTestFixture'
import { expect, it } from 'bun:test'
import type { Message } from '../types'
import { compose$ } from './composeState'
import { retrySend, sendReply } from './quickReplySend'
import { getPendingSend, pendingSendIds } from './pendingSends'
import { settings$ } from './settings'
import { ui$ } from './ui'
import { mail$ } from './mail'

const calls = useQuickReplyDraftFixture()

const message = (thread_id: string): Message => ({
  id: `root-${thread_id}`,
  account_id: 'acc-1',
  folder_id: 'INBOX',
  thread_id,
  message_id: `${thread_id}@example.com`,
  from_name: 'Sender',
  from_addr: 'them@example.com',
  to: 'me@example.com',
  subject: 'Subject',
  preview: '',
  body: 'Hello',
  date: 1000,
  unread: false,
  starred: false,
  has_attachments: false,
})

const holds = () => calls.filter((call) => call.command === 'app.holdQuit').map((call) => call.payload)
const settled = () => new Promise((resolve) => setTimeout(resolve, 0))

it('keeps a failed reply to retry after leaving the conversation, and holds a quit while sending', async () => {
  const thread = message('t-1')
  mail$.threads.set([thread])
  mail$.messages.set([thread])
  ui$.selectedThread.set('t-1')
  settings$.signature.set('')
  compose$.composer.set('Do not lose me')
  let refuse!: () => void
  let sending!: () => void
  const started = new Promise<void>((resolve) => (sending = resolve))
  let fail = true
  ;(window as any).go.main.App.Invoke = async (command: string, payload: unknown) => {
    calls.push({ command, payload })
    if (command === 'mail.allocateIdentity') return { message_id: 'sent@example.com' }
    if (command === 'mail.folderList') return { folders: [] }
    if (command === 'mail.threadList') return { threads: [] }
    if (command === 'mail.send' && fail) {
      sending()
      await new Promise<void>((resolve) => (refuse = resolve))
      throw new Error('relay denied')
    }
    return {}
  }

  const send = sendReply()
  await started
  expect(holds().at(-1)).toMatchObject({ held: true })
  // The user moves on before the server answers.
  ui$.selectedThread.set('t-2')
  mail$.messages.set([message('t-2')])
  refuse()
  await send
  await settled()
  // The quit is told, so the app stays open to say why.
  expect(holds().at(-1)).toMatchObject({ held: false, failed: true })

  // Back in the conversation, as read from the server: the reply is there.
  ui$.selectedThread.set('t-1')
  mail$.messages.set([thread])
  await settled()
  const bubble = mail$.messages.peek().find((m) => m.send_status)
  expect(bubble).toMatchObject({ body: 'Do not lose me', send_status: 'failed', message_id: 'sent@example.com' })

  fail = false
  await retrySend(bubble!.id)
  await settled()
  expect(mail$.messages.peek().find((m) => m.id === bubble!.id)?.send_status).toBe('sent')
  expect(holds().at(-1)).toMatchObject({ held: false, failed: false })
  // Out: left again, it is the server's copy that comes back.
  mail$.messages.set([thread])
  await settled()
  expect(mail$.messages.peek()).toHaveLength(1)
})

it('leaves out a reply that went out once the server copy shows', async () => {
  const thread = message('t-3')
  mail$.threads.set([thread])
  mail$.messages.set([thread])
  ui$.selectedThread.set('t-3')
  settings$.signature.set('')
  compose$.composer.set('Slow relay')
  let finish!: () => void
  let sending!: () => void
  const started = new Promise<void>((resolve) => (sending = resolve))
  ;(window as any).go.main.App.Invoke = async (command: string, payload: unknown) => {
    calls.push({ command, payload })
    if (command === 'mail.allocateIdentity') return { message_id: 'slow@example.com' }
    if (command === 'mail.folderList') return { folders: [] }
    if (command === 'mail.threadList') return { threads: [] }
    if (command === 'mail.send') {
      sending()
      await new Promise<void>((resolve) => (finish = resolve))
    }
    return {}
  }
  const send = sendReply()
  await started
  // Read again while the relay still hasn't answered.
  const copy = { ...message('t-3'), id: 'copy', message_id: 'slow@example.com', outgoing: true, body: 'Slow relay' }
  mail$.messages.set([thread, copy])
  await settled()
  expect(mail$.messages.peek().map((m) => m.id)).toEqual([thread.id, 'copy'])
  finish()
  await send
  await settled()
})

it('lets go of a reply that failed here once the server turns out to have it', async () => {
  const thread = message('t-4')
  mail$.threads.set([thread])
  mail$.messages.set([thread])
  ui$.selectedThread.set('t-4')
  settings$.signature.set('')
  compose$.composer.set('Answer lost')
  ;(window as any).go.main.App.Invoke = async (command: string, payload: unknown) => {
    calls.push({ command, payload })
    if (command === 'mail.allocateIdentity') return { message_id: 'lost@example.com' }
    if (command === 'mail.folderList') return { folders: [] }
    if (command === 'mail.threadList') return { threads: [] }
    if (command === 'mail.send') throw new Error('timed out')
    return {}
  }
  await sendReply()
  const id = mail$.messages.peek().find((m) => m.send_status === 'failed')!.id
  expect(getPendingSend(id)).toBeDefined()
  const copy = { ...message('t-4'), id: 'copy', message_id: 'lost@example.com', outgoing: true, body: 'Answer lost' }
  mail$.messages.set([thread, copy])
  await settled()
  expect(mail$.messages.peek().map((m) => m.id)).toEqual([thread.id, 'copy'])
  expect(getPendingSend(id)).toBeUndefined()
})

it('lets go of it as well when the copy came before the failure', async () => {
  const thread = message('t-5')
  mail$.threads.set([thread])
  mail$.messages.set([thread])
  ui$.selectedThread.set('t-5')
  settings$.signature.set('')
  compose$.composer.set('Early copy')
  let refuse!: () => void
  let sending!: () => void
  const started = new Promise<void>((resolve) => (sending = resolve))
  ;(window as any).go.main.App.Invoke = async (command: string, payload: unknown) => {
    calls.push({ command, payload })
    if (command === 'mail.allocateIdentity') return { message_id: 'early@example.com' }
    if (command === 'mail.folderList') return { folders: [] }
    if (command === 'mail.threadList') return { threads: [] }
    if (command === 'mail.send') {
      sending()
      await new Promise<void>((resolve) => (refuse = resolve))
      throw new Error('timed out')
    }
    return {}
  }
  const send = sendReply()
  await started
  const copy = { ...message('t-5'), id: 'copy', message_id: 'early@example.com', outgoing: true, body: 'Early copy' }
  mail$.messages.set([thread, copy])
  await settled()
  refuse()
  await send
  await settled()
  expect(mail$.messages.peek().map((m) => m.id)).toEqual([thread.id, 'copy'])
  expect(pendingSendIds()).toEqual([])
})
