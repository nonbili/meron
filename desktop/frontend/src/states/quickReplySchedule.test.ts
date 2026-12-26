import { useQuickReplyDraftFixture } from './quickReplyTestFixture'
import { describe, expect, it } from 'bun:test'
import type { Message } from '../types'
import { compose$ } from './composeState'
import { sendReply } from './quickReplySend'
import { settings$ } from './settings'
import { ui$ } from './ui'
import { mail$ } from './mail'

const thread: Message = {
  id: 'root',
  account_id: 'acc-1',
  folder_id: 'INBOX',
  thread_id: 't-1',
  message_id: 'root@example.com',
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
const SEND_AT = 4_000_000_000

describe('scheduling the quick reply', () => {
  const calls = useQuickReplyDraftFixture()
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

  const prepare = () => {
    settings$.signature.set('')
    settings$.quoteReplies.set(false)
    mail$.threads.set([thread])
    mail$.messages.set([thread])
    ui$.selectedThread.set('t-1')
    compose$.composer.set('See you then')
  }

  it('puts it in the outbox, clears the box and discards its draft, with no bubble', async () => {
    prepare()
    compose$.quickReplyDraftId.set('reply-draft@example.com')
    compose$.quickReplyDraftSaved.set(true)

    await sendReply(SEND_AT)
    await settle()

    expect(calls.find((call) => call.command === 'scheduled.create')?.payload).toMatchObject({
      send_at: SEND_AT,
      draft_id: 'reply-draft@example.com',
      account_id: 'acc-1',
      to: 'Them <them@example.com>',
      subject: 'Re: Plans',
      body: 'See you then',
      in_reply_to: 'root@example.com',
      plain: true,
    })
    expect(calls.some((call) => call.command === 'mail.send')).toBe(false)
    expect(calls.some((call) => call.command === 'mail.discardDraft')).toBe(true)
    expect(mail$.messages.peek()).toHaveLength(1)
    expect(compose$.composer.peek()).toBe('')
    expect(compose$.sendingDraftIds.peek()).toEqual([])
    expect(ui$.toast.peek()).toBe('Message scheduled')
  })

  const failing = (onCreate = () => {}) => {
    ;(window as any).go.main.App.Invoke = async (command: string, payload: unknown) => {
      calls.push({ command, payload })
      if (command === 'mail.allocateIdentity') return { message_id: 'rescued@example.com' }
      if (command === 'scheduled.create') {
        onCreate()
        throw new Error('choose a future send time')
      }
      return {}
    }
  }

  it('returns it to the box when it cannot be scheduled', async () => {
    prepare()
    failing()
    await sendReply(SEND_AT)

    expect(compose$.composer.peek()).toBe('See you then')
    expect(mail$.messages.peek()).toHaveLength(1)
    expect(ui$.toast.peek()).toBe('choose a future send time')
  })

  it('saves it as a draft when the box has moved on', async () => {
    prepare()
    failing(() => compose$.composer.set('Another reply'))
    await sendReply(SEND_AT)
    await settle()

    expect(compose$.composer.peek()).toBe('Another reply')
    const saved = calls.find((call) => call.command === 'mail.saveDraft')?.payload as { body: string }
    expect(saved.body).toBe('See you then')
    expect(mail$.messages.peek()).toHaveLength(1)
  })

  it('tells a waiting quit that it could not be scheduled', async () => {
    prepare()
    failing()
    await sendReply(SEND_AT)
    await settle()
    const holds = calls.filter((call) => call.command === 'app.holdQuit').map((call) => call.payload)
    expect(holds.at(-1)).toMatchObject({ held: false, failed: true })
  })

  it('holds a quit until the draft it falls back to is saved', async () => {
    prepare()
    failing(() => compose$.composer.set('Another reply'))
    const invoke = (window as any).go.main.App.Invoke
    let save!: () => void
    const saving = new Promise<void>((resolve) => (save = resolve))
    ;(window as any).go.main.App.Invoke = async (command: string, payload: unknown) => {
      const answer = await invoke(command, payload)
      if (command === 'mail.saveDraft') await saving
      return answer
    }
    await sendReply(SEND_AT)
    await settle()
    const holds = () => calls.filter((call) => call.command === 'app.holdQuit').map((call) => call.payload)
    expect(holds().at(-1)).toMatchObject({ held: true })
    save()
    await settle()
    expect(holds().at(-1)).toMatchObject({ held: false })
  })

  it('writes its last edits over the draft it had when the box has moved on', async () => {
    prepare()
    // Saved before the last edits.
    compose$.quickReplyDraftId.set('reply-draft@example.com')
    compose$.quickReplyDraftSaved.set(true)
    failing(() => ui$.selectedThread.set(''))
    await sendReply(SEND_AT)
    await settle()

    expect(calls.find((call) => call.command === 'mail.saveDraft')?.payload).toMatchObject({
      draft_id: 'reply-draft@example.com',
      body: 'See you then',
    })
    expect(calls.some((call) => call.command === 'mail.discardDraft')).toBe(false)
  })
})
