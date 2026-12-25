import { useQuickReplyDraftFixture } from './quickReplyTestFixture'
import { describe, expect, it } from 'bun:test'
import type { MessageCrypto } from '../lib/crypto'
import type { Message } from '../types'
import { openReplyInFullEditor, replyQuote, withDraftReplyQuote, withoutQuotedTail } from './compose'
import { quickReplyRecipients } from './composeReply'
import { compose$ } from './composeState'
import { mail$ } from './mail'
import { canChooseReplyTarget, chooseReplyTarget, saveQuickReplyDraft } from './quickReply'
import { sendReply } from './quickReplySend'
import { settings$ } from './settings'
import { ui$ } from './ui'

const newest: Message = {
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
  body: 'Newest',
  date: 2000,
  unread: false,
  starred: false,
  has_attachments: false,
}
const own = "Bob's point"
const older: Message = {
  ...newest,
  id: 'older',
  message_id: 'older@example.com',
  from_name: 'Bob',
  from_addr: 'bob@example.com',
  body: `${own}\n\nOn Mon, Ann wrote:\n> First`,
  body_quote_start: own.length + 2,
  date: 1000,
}

describe('answering a chosen message from the quick reply', () => {
  const calls = useQuickReplyDraftFixture()
  const payloads = (command: string) =>
    calls.filter((call) => call.command === command).map((call) => call.payload as Record<string, unknown>)

  const prepare = () => {
    settings$.signature.set('')
    settings$.quoteReplies.set(false)
    settings$.conversationFooter.set('reply')
    mail$.threads.set([newest])
    mail$.messages.set([older, newest])
    ui$.selectedThread.set('t-1')
    compose$.quickReplyChosen.set(null)
  }

  it('addresses, threads and quotes only that message, then lets go of it', async () => {
    prepare()
    compose$.composer.set('Agreed')
    chooseReplyTarget(older)
    expect(quickReplyRecipients().to).toBe('Bob <bob@example.com>')

    await sendReply()

    const [sent] = payloads('mail.send')
    expect(sent).toMatchObject({ to: 'Bob <bob@example.com>', in_reply_to: 'older@example.com' })
    expect(sent.body).toBe(`Agreed\n\n${replyQuote(older, true)!.text}`)
    expect(sent.body).toContain("> Bob's point")
    expect(sent.body).not.toContain('First')
    expect(compose$.quickReplyChosen.peek()).toBeNull()
  })

  it('answers the conversation, unquoted, once cancelled', async () => {
    prepare()
    chooseReplyTarget(older)
    chooseReplyTarget(null)
    compose$.composer.set('Agreed')

    await sendReply()

    expect(payloads('mail.send')[0]).toMatchObject({ in_reply_to: 'root@example.com', body: 'Agreed' })
  })

  it('saves the choice with the draft and restores it', async () => {
    prepare()
    compose$.composer.set('Agreed')
    chooseReplyTarget(older)
    await saveQuickReplyDraft()
    const [saved] = payloads('mail.saveDraft')
    expect(saved).toMatchObject({ in_reply_to: 'older@example.com', to: 'Bob <bob@example.com>' })
    expect(saved.body).toContain("> Bob's point")

    const draft: Message = {
      ...newest,
      id: 'draft',
      folder_id: 'Drafts',
      message_id: 'saved@example.com',
      in_reply_to: 'older@example.com',
      subject: 'Re: Plans',
      from_addr: 'me@example.com',
      to: 'Bob <bob@example.com>',
      body: `${String(saved.body).replace(/\n/g, ' \r\n')}\r\n`,
      date: 3000,
    }
    ui$.selectedThread.set('')
    mail$.messages.set([])
    compose$.quickReplyDraftId.set('')
    compose$.composer.set('')
    compose$.quickReplyChosen.set(null)
    ui$.selectedThread.set('t-other')
    ui$.selectedThread.set('t-1')
    compose$.quickReplyDraftId.set('')
    compose$.composer.set('')
    compose$.quickReplyChosen.set(null)
    mail$.messages.set([older, newest, draft])

    expect(compose$.quickReplyChosen.peek()?.message.id).toBe('older')
    expect(compose$.composer.peek()).toBe('Agreed')
  })

  it('hands the quote to the full editor', () => {
    prepare()
    compose$.composer.set('Agreed')
    chooseReplyTarget(older)

    openReplyInFullEditor()

    const draft = compose$.tabs.peek().at(-1)!.compose!
    expect(draft.quote?.text).toContain("> Bob's point")
    expect(draft.quote?.text).not.toContain('First')
    expect(compose$.quickReplyChosen.peek()).toBeNull()
  })

  it('offers no draft or unsent reply, and only the open conversation', () => {
    prepare()
    expect(canChooseReplyTarget(older)).toBe(true)
    expect(canChooseReplyTarget({ ...older, folder_id: 'Drafts' })).toBe(false)
    expect(canChooseReplyTarget({ ...older, send_status: 'sending' })).toBe(false)
    expect(canChooseReplyTarget({ ...older, message_id: '' })).toBe(false)
    expect(canChooseReplyTarget({ ...older, thread_id: 't-2' })).toBe(false)
  })

  it('keeps encrypted text out of the saved draft', () => {
    const crypto = { encrypted: true, signed: true, trust: 'verified' } as MessageCrypto
    expect(withDraftReplyQuote('Agreed', { ...older, crypto })).toBe('Agreed')
  })

  it('strips the marked quote from HTML, unless it is all there is', () => {
    const quote = '<div data-meron-quote="">On Mon<div>First</div></div>'
    const html = withoutQuotedTail({ ...older, body_html: `<div><p>Mine</p>${quote}</div>` }).body_html
    expect(html).toContain('<p>Mine</p>')
    expect(html).not.toContain('First')
    expect(withoutQuotedTail({ ...older, body_html: quote }).body_html).toBe(quote)
  })
})
