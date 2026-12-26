import { invoke } from '../lib/bridge'
import { errorMessage } from '../lib/errors'
import { t } from '../lib/i18n'
import type { Message } from '../types'
import { kanban$ } from './kanban'
import { mail$, updateKanbanThread } from './mail'
import { threadData$ } from './threadData'
import { showToast } from './ui'

/** Whether a conversation is muted, by whichever view holds it: a list row, or
 *  its open messages. Tracks them when read in an observing context. */
export function threadMuted(threadId: string): boolean {
  const muted = (item: Message) => item.thread_id === threadId && !!item.muted
  return (
    mail$.threads.get().some(muted) ||
    mail$.messages.get().some(muted) ||
    Object.values(kanban$.threads.get()).some((threads) => threads.some(muted)) ||
    !!threadData$[threadId].messages.get()?.some(muted)
  )
}

/** Stop a conversation's new mail from notifying, or let it again. The core
 *  only saves a setting, so the views follow its answer. */
export async function setThreadMuted(threadId: string, muted: boolean) {
  try {
    await invoke('mail.setMuted', { thread_id: threadId, muted })
  } catch (error) {
    showToast(errorMessage(error, t(muted ? 'chats.mute' : 'chats.unmute')), 'error')
    return
  }
  const change = (item: Message) => (item.thread_id === threadId ? { ...item, muted } : item)
  mail$.threads.set(mail$.threads.peek().map(change))
  mail$.messages.set(mail$.messages.peek().map(change))
  const open = threadData$[threadId].messages.peek()
  if (open) threadData$[threadId].messages.set(open.map(change))
  updateKanbanThread(threadId, change)
}
