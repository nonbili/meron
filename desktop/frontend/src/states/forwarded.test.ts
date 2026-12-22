import { testAccount } from '../test/account'
import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import type { Message } from '../types'
import { accounts$ } from './accounts'
import { forwardMessage, saveComposedDraft, sendComposed } from './compose'
import { compose$ } from './composeState'
import { mail$ } from './mail'
import { ensureThreadData, threadData$ } from './threadData'

const original: Message = {
  id: 'acc#INBOX#7',
  account_id: 'acc',
  folder_id: 'INBOX',
  thread_id: 't1',
  message_id: '<seeds@example.com>',
  from_name: 'Aki',
  from_addr: 'aki@example.com',
  to: 'me@example.com',
  subject: 'Seeds',
  preview: '',
  body: 'Which ones?',
  date: 100,
  unread: false,
  starred: false,
  has_attachments: false,
}

const calls: { command: string; payload: any }[] = []
let sendFails = false

const mail = (compose = compose$.tabs.peek()[0].compose!) => ({
  accountId: 'acc',
  to: 'lin@example.net',
  subject: compose.subject,
  rich: false,
  content: compose.text,
  forwards: compose.forwards,
  attachments: [],
})
const shown = () => mail$.messages.peek().map((message) => !!message.forwarded)

describe('forwarding a message', () => {
  beforeEach(async () => {
    calls.length = 0
    sendFails = false
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            if (sendFails) throw new Error('refused')
            return { ok: true }
          },
        },
      },
    }
    accounts$.set([testAccount({ id: 'acc', email: 'me@example.com' })])
    mail$.messages.set([original, { ...original, id: 'other', message_id: '<other@example.com>' }])
    compose$.tabs.set([])
    await forwardMessage(original)
  })
  afterEach(() => {
    accounts$.set([])
    mail$.messages.set([])
    compose$.tabs.set([])
    compose$.activeTab.set('')
  })

  it('tells the core which message it forwards and marks that one', async () => {
    await sendComposed(mail())
    expect(calls.at(-1)).toMatchObject({
      command: 'mail.send',
      payload: { forwards: '<seeds@example.com>', forwards_account: 'acc', in_reply_to: '' },
    })
    expect(shown()).toEqual([true, false])
  })

  it('marks it in a conversation tab behind the one in front', async () => {
    ensureThreadData('t1')
    mail$.messages.set([{ ...original, id: 'x', thread_id: 't2', message_id: '<x@example.com>' }])
    await sendComposed(mail())
    expect(threadData$.t1.messages.peek().map((message) => !!message.forwarded)).toEqual([true, false])
    expect(shown()).toEqual([false])
    threadData$.t1.delete()
  })

  it('leaves the mark to the next read when it does not know the account', async () => {
    await sendComposed({ ...mail(), forwards: { messageId: 'seeds@example.com' } })
    expect(calls.at(-1)?.payload).toMatchObject({ forwards: 'seeds@example.com', forwards_account: '' })
    expect(shown()).toEqual([false, false])
  })

  it('marks nothing before it is sent', async () => {
    await saveComposedDraft({ ...mail(), draftMessageId: 'draft@example.com' })
    expect(calls.at(-1)).toMatchObject({ command: 'mail.saveDraft', payload: { forwards: '<seeds@example.com>' } })
    await sendComposed({ ...mail(), schedule: { id: 's1', sendAt: 1 } })
    expect(calls.at(-1)).toMatchObject({ command: 'scheduled.create', payload: { forwards: '<seeds@example.com>' } })
    sendFails = true
    await expect(sendComposed(mail())).rejects.toThrow()
    expect(shown()).toEqual([false, false])
  })
})
