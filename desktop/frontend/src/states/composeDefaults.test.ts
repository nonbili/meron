import { beforeEach, describe, expect, it } from 'bun:test'
import { testAccount } from '../test/account'
import type { Message } from '../types'
import { withComposeDefaults } from '../lib/composeDefaults'
import { accounts$, setAccountComposeDefaults } from './accounts'
import { forwardMessage, isUnwrittenNewMessage, openComposeTab, openReplyInFullEditor, replyToMessage } from './compose'
import { updateComposeDraft } from './messageTabs'
import { quickReplyRecipients } from './composeReply'
import { compose$ } from './composeState'
import { cancelQuickReplyDraftSave, saveQuickReplyDraft } from './quickReply'
import { sendReply } from './quickReplySend'
import { mail$ } from './mail'
import { settings$ } from './settings'
import { ui$ } from './ui'

const calls: { command: string; payload: any }[] = []
const DEFAULTS = {
  from: '',
  reply_to: 'team@example.com',
  cc: 'Records <records@example.com>, them@example.com',
  bcc: 'archive@example.com',
}

const incoming = (overrides: Partial<Message> = {}): Message => ({
  id: 'root',
  account_id: 'work',
  folder_id: 'INBOX',
  thread_id: 't-1',
  from_name: 'Them',
  from_addr: 'them@example.com',
  to: 'work@example.com',
  subject: 'Plans',
  preview: '',
  body: 'Original text',
  message_id: 'root@example.com',
  date: 1000,
  unread: false,
  starred: false,
  has_attachments: false,
  reply: {
    to: 'Them <them@example.com>',
    cc: '',
    all_to: 'Them <them@example.com>',
    all_cc: '',
    all_adds_recipients: false,
    accepts_replies: true,
  },
  ...overrides,
})

const openThread = (message = incoming()) => {
  mail$.threads.set([message])
  mail$.messages.set([message])
  ui$.selectedThread.set('t-1')
  return message
}

const draftOf = (id: string | undefined) => compose$.tabs.peek().find((tab) => tab.id === id)!.compose!
const lastDraft = () => compose$.tabs.peek().at(-1)!.compose!

beforeEach(() => {
  cancelQuickReplyDraftSave()
  calls.length = 0
  compose$.tabs.set([])
  compose$.activeTab.set('')
  compose$.composer.set('')
  compose$.composerAttachments.set([])
  compose$.quickReplyDraftId.set('')
  compose$.quickReplyDraftSaved.set(false)
  compose$.quickReplyDraftThreadId.set('')
  compose$.quickReplyFrom.set('')
  compose$.quickReplyAdded.set(null)
  compose$.quickReplyChosen.set(null)
  settings$.signature.set('')
  settings$.quoteReplies.set(false)
  settings$.composeFormat.set('auto')
  mail$.messages.set([])
  mail$.threads.set([])
  mail$.folders.set([])
  mail$.foldersByAccount.set({})
  ui$.selectedThread.set('')
  ui$.selectedAccount.set('work')
  accounts$.set([
    testAccount({ id: 'work', email: 'work@example.com', compose_defaults: DEFAULTS }),
    testAccount({
      id: 'home',
      email: 'home@example.com',
      compose_defaults: { from: '', reply_to: '', cc: 'family@example.com', bcc: '' },
    }),
    testAccount({ id: 'plain', email: 'plain@example.com' }),
  ])
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: unknown) => {
          calls.push({ command, payload })
          if (command === 'mail.allocateIdentity') return { message_id: 'core@example.com' }
          if (command === 'mail.folderList') return { folders: [] }
          if (command === 'mail.threadList') return { threads: mail$.threads.get() }
          return {}
        },
      },
    },
  }
})

describe("an account's default addresses in the full editor", () => {
  it('start a new message, shown and still unwritten', () => {
    const draft = draftOf(openComposeTab())
    expect(draft).toMatchObject({ replyTo: DEFAULTS.reply_to, cc: DEFAULTS.cc, bcc: DEFAULTS.bcc, showCcBcc: true })
    expect(isUnwrittenNewMessage(draft)).toBe(true)
    expect(isUnwrittenNewMessage({ ...draft, bcc: `${draft.bcc}, ada@example.com` })).toBe(false)
  })

  it('leave a message of an account without any as it was', () => {
    const draft = draftOf(openComposeTab({ accountId: 'plain' }))
    expect(draft).toMatchObject({ replyTo: '', cc: '', bcc: '', showCcBcc: false })
  })

  it('never add someone the reply already goes to', () => {
    replyToMessage(incoming())
    expect(lastDraft()).toMatchObject({ to: 'Them <them@example.com>', cc: 'Records <records@example.com>' })
  })

  it('join a forward', async () => {
    await forwardMessage(incoming())
    expect(lastDraft()).toMatchObject({ replyTo: DEFAULTS.reply_to, cc: DEFAULTS.cc, bcc: DEFAULTS.bcc })
  })

  it('stay out of a reopened draft', () => {
    expect(draftOf(openComposeTab({ noDefaults: true, cc: 'ada@example.com' }))).toMatchObject({
      replyTo: '',
      cc: 'ada@example.com',
      bcc: '',
    })
  })

  it('are traded for the new From account’s, keeping what was typed', () => {
    const id = openComposeTab({ cc: 'ada@example.com' })!
    updateComposeDraft(id, { accountId: 'home', fromEmail: '' })
    expect(draftOf(id)).toMatchObject({ replyTo: '', cc: 'ada@example.com, family@example.com', bcc: '' })
    updateComposeDraft(id, { accountId: 'plain' })
    expect(draftOf(id)).toMatchObject({ replyTo: '', cc: 'ada@example.com', bcc: '' })
  })

  it('keep a Reply-To that was changed or cleared when the account changes', () => {
    accounts$[1].compose_defaults.set({ from: '', reply_to: 'house@example.com', cc: '', bcc: '' })
    const id = openComposeTab()!
    updateComposeDraft(id, { replyTo: '' })
    updateComposeDraft(id, { accountId: 'home' })
    expect(draftOf(id).replyTo).toBe('')
    updateComposeDraft(id, { accountId: 'work' })
    expect(draftOf(id).replyTo).toBe('')
    updateComposeDraft(id, { replyTo: 'mine@example.com' })
    updateComposeDraft(id, { accountId: 'home' })
    updateComposeDraft(id, { accountId: 'work' })
    expect(draftOf(id).replyTo).toBe('mine@example.com')
  })

  it('count a Reply-To of the user’s own as something written', () => {
    const id = openComposeTab()!
    updateComposeDraft(id, { replyTo: `${DEFAULTS.reply_to}, ` })
    expect(isUnwrittenNewMessage(draftOf(id))).toBe(true)
    updateComposeDraft(id, { replyTo: 'mine@example.com' })
    expect(isUnwrittenNewMessage(draftOf(id))).toBe(false)
  })

  it('match addresses whatever their case', () => {
    const account = testAccount({
      compose_defaults: { from: '', reply_to: '', cc: 'ADA@example.com', bcc: 'ada@example.com' },
    })
    const { cc, bcc } = withComposeDefaults(account, { to: 'Ada <ada@Example.com>', cc: '', bcc: '', replyTo: '' })
    expect({ cc, bcc }).toEqual({ cc: '', bcc: '' })
  })
})

describe("an account's default addresses in the quick reply", () => {
  it('are shown, sent and handed to the full editor once', async () => {
    openThread()
    const cc = 'Records <records@example.com>'
    expect(quickReplyRecipients()).toEqual({ to: 'Them <them@example.com>', cc, bcc: DEFAULTS.bcc })

    compose$.composer.set('Fine')
    openReplyInFullEditor()
    expect(lastDraft()).toMatchObject({ cc, bcc: DEFAULTS.bcc, replyTo: DEFAULTS.reply_to })

    compose$.composer.set('Fine')
    await sendReply()
    const sent = calls.find((call) => call.command === 'mail.send')?.payload
    expect(sent).toMatchObject({ cc, bcc: DEFAULTS.bcc, reply_to: DEFAULTS.reply_to })
  })

  it('are saved with its draft', async () => {
    openThread()
    compose$.composer.set('Later')
    await saveQuickReplyDraft()
    const saved = calls.find((call) => call.command === 'mail.saveDraft')?.payload
    expect(saved).toMatchObject({ bcc: DEFAULTS.bcc, reply_to: DEFAULTS.reply_to })
  })
})

describe('saving the defaults', () => {
  it('goes back to what was last saved when several edits fail', async () => {
    const before = accounts$[0].compose_defaults.peek()
    const bridge = (window as any).go
    ;(window as any).go = { main: { App: { Invoke: async () => Promise.reject(new Error('unavailable')) } } }
    void setAccountComposeDefaults('work', { from: '', reply_to: '', cc: 'one@example.com', bcc: '' })
    await setAccountComposeDefaults('work', { from: '', reply_to: '', cc: 'two@example.com', bcc: '' })
    ;(window as any).go = bridge
    expect(accounts$[0].compose_defaults.peek()).toEqual(before)
  })
})

describe('a saved quick reply reopened in the box', () => {
  const reopen = (overrides: Partial<Message>) => {
    const parent = incoming()
    mail$.threads.set([parent])
    ui$.selectedThread.set('t-1')
    mail$.foldersByAccount.set({ work: [{ id: 'Drafts', name: 'Drafts', role: 'drafts' } as any] })
    mail$.messages.set([
      parent,
      incoming({
        id: 'draft',
        folder_id: 'Drafts',
        message_id: 'draft@example.com',
        in_reply_to: 'root@example.com',
        from_addr: 'work@example.com',
        to: 'Them <them@example.com>',
        cc: 'Records <records@example.com>',
        bcc: DEFAULTS.bcc,
        reply_to: DEFAULTS.reply_to,
        subject: 'Re: Plans',
        body: 'Later',
        date: 2000,
        reply: undefined,
        ...overrides,
      }),
    ])
    return compose$.composer.peek()
  }

  it('comes back with the account’s defaults, which are not people it added', () => {
    expect(reopen({})).toBe('Later')
    expect(compose$.quickReplyAdded.peek()).toEqual([])
  })

  it('stays a bubble when its addresses are not what the box would send to', () => {
    expect(reopen({ bcc: '' })).toBe('')
  })
})

describe('the default format', () => {
  const html = incoming({ body_html: '<p>Original <b>text</b></p>' })

  it('decides new messages, replies and forwards', async () => {
    settings$.quoteReplies.set(true)
    settings$.composeFormat.set('plain')
    expect(draftOf(openComposeTab()).rich).toBe(false)
    replyToMessage(html)
    expect(lastDraft().rich).toBe(false)
    expect(lastDraft().quote?.text).toContain('> Original text')
    await forwardMessage(html)
    expect(lastDraft().rich).toBe(false)
    expect(lastDraft().text).toContain('Original text')

    settings$.composeFormat.set('rich')
    expect(draftOf(openComposeTab({ accountId: 'plain', text: 'One\n\nTwo' }))).toMatchObject({
      rich: true,
      html: '<p>One</p><p>Two</p>',
      text: '',
    })
    replyToMessage(incoming())
    expect(lastDraft().rich).toBe(true)
    await forwardMessage(incoming())
    expect(lastDraft().rich).toBe(true)
    expect(lastDraft().html).toContain('Original text')
  })

  it('takes the text of an HTML original whose text part is empty', async () => {
    settings$.composeFormat.set('plain')
    settings$.quoteReplies.set(true)
    const original = incoming({ body: '', body_html: '<p>Only <b>in HTML</b></p>' })
    openThread(original)
    await forwardMessage(original)
    expect(lastDraft().text).toContain('Only in HTML')
    replyToMessage(original)
    expect(JSON.stringify(lastDraft())).toContain('> Only in HTML')
  })

  it('follows the original and the account when automatic', async () => {
    accounts$[2].conversation_html.set(false)
    expect(draftOf(openComposeTab({ accountId: 'plain' })).rich).toBe(false)
    expect(draftOf(openComposeTab()).rich).toBe(true)
    await forwardMessage(incoming())
    expect(lastDraft().rich).toBe(false)
    await forwardMessage(html)
    expect(lastDraft().rich).toBe(true)
  })

  it('keeps the format a draft was saved in', () => {
    settings$.composeFormat.set('rich')
    expect(draftOf(openComposeTab({ rich: false, text: 'Saved', noDefaults: true }))).toMatchObject({
      rich: false,
      text: 'Saved',
    })
  })

  it('sends a quick reply quoting an HTML message as plain text when plain is chosen', async () => {
    settings$.quoteReplies.set(true)
    settings$.composeFormat.set('plain')
    openThread(html)
    compose$.composer.set('Fine')
    await sendReply()
    const sent = calls.find((call) => call.command === 'mail.send')?.payload
    expect(sent.html).toBe('')
    expect(sent.body).toContain('> Original text')
  })
})
