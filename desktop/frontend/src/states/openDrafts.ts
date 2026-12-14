import type { ComposeDraft } from '../types'
import { compose$, loadPersistedTabs } from './composeState'
import { draftIdOfFailedSave } from './composeSend'
import { allDraftSavesLanded, getComposeSession, isDraftUnsaved, setDraftUnsaved } from './composeSessions'
import { isUnwrittenNewMessage, updateComposeDraft, writeComposeDraft } from './messageTabs'
import { settleQuickReplyDrafts } from './quickReply'
import { settleQuickReplySends } from './quickReplySend'

const draftOf = (tabId: string) => compose$.tabs.peek().find((tab) => tab.id === tabId)?.compose

const neverSaved = (draft: ComposeDraft) => draft.draftMessageId.startsWith('local-draft-')

// Only edits made here are saved: the browser's other tabs may hold the same
// draft, and an older version of it must not replace theirs. One that was
// never saved and nobody edited since is left to a single tab (`savedElsewhere`).
const needsSave = (tabId: string, draft: ComposeDraft, savedElsewhere?: Set<string>) =>
  neverSaved(draft) && isUnwrittenNewMessage(draft)
    ? false
    : isDraftUnsaved(tabId) || (!!savedElsewhere && !savedElsewhere.has(tabId) && neverSaved(draft))

async function saveTab(tabId: string, savedElsewhere?: Set<string>): Promise<boolean> {
  const session = getComposeSession(tabId)
  while (session.pendingEdits.size > 0 || session.attachmentFetches.size > 0) {
    await Promise.allSettled([...session.pendingEdits, ...session.attachmentFetches])
    // The tab takes them in once they are here.
    await new Promise((resolve) => setTimeout(resolve))
  }
  let saved = true
  const save = async () => {
    const draft = draftOf(tabId)
    if (!draft || !needsSave(tabId, draft, savedElsewhere)) return
    saved = false
    // Being sent or closed, or with no account to save it to.
    if (session.savesStopped || !draft.accountId) return
    let draftMessageId: string | undefined
    try {
      draftMessageId = await writeComposeDraft(draft)
      saved = draftOf(tabId) === draft
      if (saved) setDraftUnsaved(tabId, false)
    } catch (error) {
      console.error('Saving a draft before signing out failed:', error)
      draftMessageId = draftIdOfFailedSave(error)
      // It may get an id all the same, and still has to be saved.
      setDraftUnsaved(tabId, true)
    }
    if (draftMessageId && draftMessageId !== draft.draftMessageId && draftOf(tabId)?.accountId === draft.accountId)
      updateComposeDraft(tabId, { draftMessageId })
  }
  // After any autosave already running, so two never write the same draft.
  const run = session.saveChain.then(save, save)
  session.saveChain = run
  await run
  return saved
}

/** The compose tabs here whose message is in Drafts. */
export const savedDraftTabs = () =>
  compose$.tabs.peek().flatMap((tab) => (tab.compose && !neverSaved(tab.compose) ? [tab.id] : []))

// Takes in the messages a browser tab that has since been closed left in the
// browser's storage before they were ever saved.
function adoptLeftDrafts(savedElsewhere: Set<string>) {
  const tabs = compose$.tabs.peek()
  const left = loadPersistedTabs().filter(
    ({ id, compose }) =>
      compose &&
      neverSaved(compose) &&
      !isUnwrittenNewMessage(compose) &&
      !savedElsewhere.has(id) &&
      !tabs.some((tab) => tab.id === id),
  )
  if (left.length > 0) compose$.tabs.set([...tabs, ...left])
}

/** Saves what has been written in this tab to Drafts. False when some of it
 *  couldn't be. With `savedElsewhere`, the compose tabs the browser's other
 *  tabs have saved, it also saves drafts nobody has. */
export async function saveOpenDrafts(savedElsewhere?: Set<string>): Promise<boolean> {
  if (savedElsewhere) adoptLeftDrafts(savedElsewhere)
  const results = await Promise.all([
    allDraftSavesLanded(),
    settleQuickReplyDrafts(),
    settleQuickReplySends(),
    ...compose$.tabs.peek().flatMap((tab) => (tab.compose ? [saveTab(tab.id, savedElsewhere)] : [])),
  ])
  return results.every(Boolean)
}
