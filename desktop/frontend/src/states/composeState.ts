import { standaloneCompose, STANDALONE_COMPOSE_KEY } from '../lib/composeWindow'
import { threadWindowSession } from '../lib/windowSession'
import { observable } from '@legendapp/state'
import { t as translate } from '../lib/i18n'
import type { ComposeDraft, ComposerAttachment, Message, MessageTab } from '../types'
import { invoke } from '../lib/bridge'
import { persistableAttachments } from '../lib/composerMedia'

// Compose/reader-tab + draft state. Reader tabs open using the account's
// conversation view preference; compose tabs hold a full-editor draft. The
// quick-reply composer (composer / composerAttachments) and per-thread quick
// drafts live here too. Persisted to localStorage (volatile editor buffers, not
// DB settings).

// Persisted full-editor drafts. Attachments are kept as references to their
// files in the composer's folder (composer_media.go), never their content.
export const COMPOSE_TABS_KEY = threadWindowSession
  ? `meron-thread-${threadWindowSession}-tabs`
  : standaloneCompose
    ? STANDALONE_COMPOSE_KEY
    : 'meron-compose-tabs'
// Which tab was on screen and the conversation behind the tabs, so a restart
// reopens where the user left off.
export const TAB_VIEW_KEY = threadWindowSession
  ? `meron-thread-${threadWindowSession}-view`
  : standaloneCompose
    ? 'meron-standalone-compose-view'
    : 'meron-tab-view'

// Local placeholder used until the first save asks meron-core for the stable
// RFC Message-ID. It is never sent to IMAP/SMTP.
/**
 * A placeholder draft id, replaced by a server-allocated one on the first save.
 * Exported because a draft that moves to another account needs a new one: the
 * allocated id belongs to the account whose Drafts folder holds that copy.
 */
export const newDraftMessageId = () => `local-draft-${Date.now()}-${Math.random().toString(36).substring(2, 11)}`

export async function allocateMessageIdentity(accountId: string, draft: boolean): Promise<string> {
  const result = await invoke<{ message_id: string }>('mail.allocateIdentity', { account_id: accountId, draft })
  if (!result.message_id) throw new Error('Core did not allocate a message identity')
  return result.message_id
}

export type PersistedComposeTab = {
  id: string
  subject: string
  compose: ComposeDraft
}
// Thread and reader tabs share the compose tabs' list so the strip keeps its
// order, but only as references: a mail body could use up the quota the drafts
// depend on. Reader tabs fetch theirs again at boot (restoreTabSession).
export type PersistedMailTab = Pick<
  MessageTab,
  | 'id'
  | 'messageId'
  | 'threadId'
  | 'accountId'
  | 'folderId'
  | 'columnKey'
  | 'subject'
  | 'from'
  | 'fromAddr'
  | 'feedIcon'
  | 'viewMode'
  | 'chatId'
> & { kind: 'reader' | 'thread' | 'chat' }
type PersistedTabView = { activeTab?: unknown; conversationThread?: unknown }

export function hasExtraComposeHeaders(compose: Pick<ComposeDraft, 'cc' | 'bcc'>): boolean {
  return !!(compose.cc?.trim() || compose.bcc?.trim())
}
export function loadPersistedTabs(key = COMPOSE_TABS_KEY): MessageTab[] {
  try {
    const raw = localStorage.getItem(key)
    if (!raw) return []
    const parsed = JSON.parse(raw) as (PersistedComposeTab | PersistedMailTab)[]
    if (!Array.isArray(parsed)) return []
    return parsed.flatMap<MessageTab>((t) => {
      if (!t) return []
      if ('kind' in t) {
        if (!t.id || !(t.kind === 'chat' ? t.accountId && t.chatId : t.threadId)) return []
        return [{ ...t, body: '', bodyMissing: t.kind === 'reader' }]
      }
      if (!t.compose || typeof t.compose.to !== 'string') return []
      return [
        {
          id: t.id,
          kind: 'compose',
          messageId: '',
          threadId: '',
          subject: t.subject || t.compose.subject || translate('notify.newMessage'),
          from: '',
          body: '',
          viewMode: 'plain',
          compose: {
            ...t.compose,
            fromEmail: t.compose.fromEmail ?? '',
            showCcBcc: t.compose.showCcBcc && hasExtraComposeHeaders(t.compose),
            // Backfill for tabs persisted before draftMessageId existed, so the
            // first autosave after restart still replaces rather than duplicates.
            draftMessageId: t.compose.draftMessageId || newDraftMessageId(),
            // Tabs saved before attachments were kept have none.
            attachments: persistableAttachments(Array.isArray(t.compose.attachments) ? t.compose.attachments : []),
          },
        },
      ]
    })
  } catch {
    return []
  }
}
function loadPersistedTabView(): PersistedTabView {
  try {
    const parsed = JSON.parse(localStorage.getItem(TAB_VIEW_KEY) ?? 'null') as PersistedTabView | null
    return parsed && typeof parsed === 'object' ? parsed : {}
  } catch {
    return {}
  }
}
const initialTabs = loadPersistedTabs()
const initialView = loadPersistedTabView()
const initialConversationThread =
  typeof initialView.conversationThread === 'string' ? initialView.conversationThread : ''
// The saved tab when it can still be shown, else the last one: with no tab
// active and nothing behind them, nothing would show the restored tabs, and the
// kanban pane would stay closed with them stranded out of sight.
const initialActiveTab = (() => {
  const saved = initialView.activeTab
  if (saved === '' && initialConversationThread) return ''
  if (typeof saved === 'string' && initialTabs.some((tab) => tab.id === saved)) return saved
  return initialTabs.at(-1)?.id ?? ''
})()

export const compose$ = observable({
  // Reader tabs for messages opened in "HTML mode"; activeTab "" = conversation view.
  // Re-hydrate the tabs persisted from the previous run.
  tabs: initialTabs,
  activeTab: initialActiveTab,
  // The thread shown by Current while a pinned thread retargets selectedThread
  // for actions and shortcuts. Current keeps its own mounted conversation.
  conversationThread: initialConversationThread,
  // The chat Current shows instead, while it is for one (see chatTabs.ts).
  currentChat: '',
  composer: '',
  composerAttachments: [] as ComposerAttachment[],
  // The quick reply's end-to-end encryption: null follows the default (on
  // when answering an encrypted message), true/false is the user's choice for
  // this thread (keyed by thread id so a thread switch drops it). `draft`: the
  // box holds a draft that was saved encrypted, whose text may quote decrypted
  // mail: it stays encrypted unless switched off on purpose (encryptedDraft,
  // in the full editor too).
  // `byUser`: switched off by the user (not because a recipient had no key),
  // which keeps it off rather than being encrypted again by default.
  quickReplyEncrypt: null as null | { threadId: string; on: boolean; draft?: boolean; byUser?: boolean },
  // The quick reply's OpenPGP sign switch for a reply that isn't encrypted:
  // null follows the account's "Sign unencrypted mail", otherwise the user's
  // choice for this thread (keyed like quickReplyEncrypt).
  quickReplySign: null as null | { threadId: string; on: boolean },
  // The message the user chose to answer in `threadId` (its menu's Reply),
  // quoted whatever the setting says. Null answers the conversation (see
  // pickReplyTarget). Cleared with the reply.
  quickReplyChosen: null as null | { threadId: string; message: Message },
  // Server-side draft backing the active thread's quick reply, shared with the
  // full composer's saveDraft/discardDraft mechanism (mail.saveDraft/
  // mail.discardDraft) rather than a separate persistence path. Reset on
  // thread switch; re-derived from the thread's tail message when it's a
  // saved draft (see hydrateQuickReplyFromTailDraft below).
  quickReplyDraftId: '',
  quickReplyDraftSaved: false,
  // Exact owner of quickReplyDraftId. The selected thread can change before
  // its card or messages load, so neither collection is a reliable ownership
  // proxy when the quick-reply component mounts or remounts.
  quickReplyDraftThreadId: '',
  // Normalized ids of the server-side drafts a send has taken over, kept until
  // the post-send discard settles. The quick reply clears its own draft state
  // the moment it hands the text to the send, so without this a background
  // thread refresh landing in that window would render the still-cached draft
  // right above the message it was just sent as.
  sendingDraftIds: [] as string[],
  // Send-as address explicitly chosen for the active thread's quick reply, set
  // by the From indicator's picker. Empty means "auto" — fall back to the alias
  // the original was delivered to (detectReplyFrom). Reset on thread switch, so
  // an override never leaks into the next conversation.
  quickReplyFrom: '',
  // People Reply all would reach whom the user added to the quick reply's Cc
  // from its recipient line (or a draft saved that way), as bare lowercased
  // addresses. Null until the user picks: whom the default-reply setting says
  // (nobody, or everyone Reply all reaches). Reset like quickReplyFrom on a
  // thread switch, and after a send or an escalation to the full editor.
  quickReplyAdded: null as string[] | null,
  // The user switched the signature off for this quick reply. The box holds
  // only what they write; the replying account's signature is added below it
  // on save and send while this is false (see quickReplyOutgoingText). A
  // quick reply cannot change sending account (its From picker only offers
  // aliases of the one account, which share its signatures), so on/off and
  // which of them (quickReplySignatureKey) is all there is to track.
  quickReplySignatureOff: false,
  // The box holds a saved draft's signature that isn't the account's current
  // one as inserted (an edited or older copy). The switch is then off and
  // can't be turned on, which would put a second signature under that one
  // (see quickReplyDraftSignature). Cleared with the reply.
  quickReplySignatureUnmanaged: false,
  // Which of the account's signatures this quick reply goes out with, as a
  // `SignatureOption` key; null for the one the account starts with. Cleared
  // with the reply.
  quickReplySignatureKey: null as string | null,
})
