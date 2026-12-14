import { useQuickReplyDraftFixture } from './quickReplyTestFixture'
import { describe, expect, it } from 'bun:test'
import { openComposeTab, openReplyInFullEditor } from './compose'
import { discardPendingSend, setPendingSend, type PendingSend } from './pendingSends'
import { COMPOSE_TABS_KEY, compose$ } from './composeState'
import { getComposeSession, setDraftUnsaved } from './composeSessions'
import { forgetPersistedTabs, updateComposeDraft } from './messageTabs'
import { savedDraftTabs, saveOpenDrafts } from './openDrafts'
import { pendingQuickReplySendClaims, scheduleQuickReplyDraftSave } from './quickReply'
import { mail$ } from './mail'
import { ui$ } from './ui'

const calls = useQuickReplyDraftFixture()
const saves = () => calls.filter((call) => call.command === 'mail.saveDraft')

function openDraft(text: string) {
  openComposeTab({ to: 'them@example.com', subject: 'Plans', text })
  const tab = compose$.tabs.peek().at(-1)!
  updateComposeDraft(tab.id, { accountId: 'acc-1', rich: false, text })
  return tab.id
}

const reply = (threadId: string) => ({
  id: `root-${threadId}`,
  account_id: 'acc-1',
  folder_id: 'INBOX',
  thread_id: threadId,
  from_name: 'Sender',
  from_addr: 'them@example.com',
  to: 'me@example.com',
  subject: 'Plans',
  preview: '',
  body: '',
  date: 1,
  unread: false,
  starred: false,
  has_attachments: false,
  message_id: `root-${threadId}@example.com`,
})

describe('saving open drafts before signing out', () => {
  it('saves a message that was never saved, and only once', async () => {
    openDraft('Not saved yet')
    expect(await saveOpenDrafts(new Set())).toBe(true)
    expect(saves()).toHaveLength(1)
    expect(saves()[0].payload).toMatchObject({ body: 'Not saved yet', subject: 'Plans' })

    expect(await saveOpenDrafts(new Set())).toBe(true)
    expect(saves()).toHaveLength(1)
  })

  it('leaves alone a saved draft this tab did not edit', async () => {
    const id = openDraft('Perhaps newer in another tab')
    updateComposeDraft(id, { draftMessageId: 'saved@example.com' })
    setDraftUnsaved(id, false)
    expect(await saveOpenDrafts()).toBe(true)
    expect(saves()).toHaveLength(0)

    setDraftUnsaved(id, true)
    expect(await saveOpenDrafts()).toBe(true)
    expect(saves()).toHaveLength(1)
  })

  it('saves a never saved draft open in several tabs only once', async () => {
    const id = openDraft('In two tabs')
    // Started in another tab, and restored here from the browser's storage.
    setDraftUnsaved(id, false)
    // As a tab asked to save, then as the one signing out.
    expect(await saveOpenDrafts()).toBe(true)
    expect(await saveOpenDrafts(new Set([id]))).toBe(true)
    expect(saves()).toHaveLength(0)
    expect(savedDraftTabs()).toEqual([])
    expect(await saveOpenDrafts(new Set())).toBe(true)
    expect(saves()).toHaveLength(1)
    expect(savedDraftTabs()).toEqual([id])
  })

  it('saves a message started here even when another tab signs out', async () => {
    openDraft('Started here')
    expect(await saveOpenDrafts()).toBe(true)
    expect(saves()).toHaveLength(1)
  })

  it('saves a message a closed browser tab left behind', async () => {
    const id = openDraft('Left in storage')
    const stored = localStorage.getItem(COMPOSE_TABS_KEY)!
    compose$.tabs.set([])
    localStorage.setItem(COMPOSE_TABS_KEY, stored)
    expect(await saveOpenDrafts(new Set([id]))).toBe(true)
    expect(saves()).toHaveLength(0)
    localStorage.setItem(COMPOSE_TABS_KEY, stored)
    expect(await saveOpenDrafts(new Set())).toBe(true)
    expect(saves()).toHaveLength(1)
  })

  it('counts a reply that failed to send as unsaved', async () => {
    setPendingSend('sent-1', {} as PendingSend)
    expect(await saveOpenDrafts()).toBe(false)
    discardPendingSend('sent-1')
    expect(await saveOpenDrafts()).toBe(true)
  })

  it('waits for a reply still being prepared for sending', async () => {
    const claim = { threadId: 't-1', tick: 0, draftId: '', unconfirmedDraftId: '', generation: 0 }
    pendingQuickReplySendClaims.push(claim)
    let prepared = false
    setTimeout(() => {
      prepared = true
      pendingQuickReplySendClaims.length = 0
    }, 150)
    expect(await saveOpenDrafts()).toBe(true)
    expect(prepared).toBe(true)
  })

  it('saves what was typed in a quick reply just before it went to the full editor', async () => {
    mail$.threads.set([reply('t-1')])
    mail$.messages.set([reply('t-1')])
    ui$.selectedThread.set('t-1')
    compose$.quickReplyDraftId.set('saved@example.com')
    compose$.quickReplyDraftThreadId.set('t-1')
    compose$.quickReplyDraftSaved.set(true)
    compose$.composer.set('Newer than the draft')
    openReplyInFullEditor()
    expect(compose$.tabs.peek()[0].compose?.draftMessageId).toBe('saved@example.com')
    expect(await saveOpenDrafts()).toBe(true)
    expect(saves()).toHaveLength(1)
  })

  it('waits for a file still being added', async () => {
    const id = openDraft('With a file')
    const session = getComposeSession(id)
    const adding = new Promise<void>((resolve) =>
      setTimeout(() => {
        updateComposeDraft(id, { text: 'With the file' })
        resolve()
      }, 20),
    )
    session.pendingEdits.add(adding)
    void adding.finally(() => session.pendingEdits.delete(adding))
    expect(await saveOpenDrafts(new Set())).toBe(true)
    expect(saves()[0].payload).toMatchObject({ body: 'With the file' })
  })

  it('tries again to save a reply left in another thread', async () => {
    mail$.threads.set([reply('t-1'), reply('t-2')])
    ui$.selectedThread.set('t-1')
    compose$.composer.set('Left behind')
    scheduleQuickReplyDraftSave()
    const app = (window as any).go.main.App
    const answer = app.Invoke
    let offline = true
    app.Invoke = async (command: string, payload: unknown) => {
      if (offline && command === 'mail.saveDraft') throw new Error('offline')
      return answer(command, payload)
    }
    ui$.selectedThread.set('t-2')
    expect(await saveOpenDrafts()).toBe(false)
    offline = false
    expect(await saveOpenDrafts()).toBe(true)
    expect(saves()).toHaveLength(1)
    expect(saves()[0].payload).toMatchObject({ body: 'Left behind' })
  })

  it('tells when a message could not be saved', async () => {
    openDraft('No way to save this')
    const app = (window as any).go.main.App
    const answer = app.Invoke
    app.Invoke = async (command: string, payload: unknown) => {
      if (command === 'mail.saveDraft') throw new Error('offline')
      return answer(command, payload)
    }
    expect(await saveOpenDrafts(new Set())).toBe(false)
    app.Invoke = answer
    expect(await saveOpenDrafts(new Set())).toBe(true)
    expect(saves()).toHaveLength(1)
  })

  it('saves a quick reply without waiting for its autosave', async () => {
    const thread = reply('t-1')
    mail$.threads.set([thread])
    mail$.messages.set([thread])
    ui$.selectedThread.set('t-1')
    compose$.composer.set('Just typed')
    scheduleQuickReplyDraftSave()
    expect(await saveOpenDrafts()).toBe(true)
    expect(saves()).toHaveLength(1)
    expect(saves()[0].payload).toMatchObject({ body: 'Just typed' })
  })
})

it('forgets the drafts kept in the browser for good', () => {
  const id = openDraft('Private')
  expect(localStorage.getItem(COMPOSE_TABS_KEY)).toContain('Private')
  localStorage.setItem('meron-theme-cache', 'dark')
  forgetPersistedTabs()
  expect(localStorage.getItem(COMPOSE_TABS_KEY)).toBeNull()
  updateComposeDraft(id, { text: 'Still private' })
  expect(localStorage.getItem(COMPOSE_TABS_KEY)).toBeNull()
  expect(localStorage.getItem('meron-theme-cache')).toBe('dark')
})
