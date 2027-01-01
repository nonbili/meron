import { useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { FolderInput, Forward, Mail, MailOpen, Reply, ReplyAll, Tag, Trash2 } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { forwardMessage, replyToMessage } from '../../states/compose'
import { actionBarTarget, messageCanReplyAll } from '../../states/composeReply'
import { findLocalThread } from '../../states/mail'
import { markThreadRead, markThreadUnread } from '../../states/mailFlags'
import { deleteThread } from '../../states/mailMoves'
import { openTagDialog } from '../../states/mailTags'
import { settings$ } from '../../states/settings'
import type { ConversationFooterAction } from '../../states/settings'
import type { Message } from '../../types'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { AddToTasksButton } from '../tasks/AddToTasksButton'
import { ThreadMoveCopyItems } from '../threads/ThreadMoveCopyItems'
import { ActionBarButton } from './ActionBarButton'
import { useConversationActions } from './conversationActions'

// One floating row of buttons: at the foot of a reader tab, and under a
// conversation when the setting puts them there instead of the quick-reply box.
function Bar({ children }: { children: ReactNode }) {
  return (
    <footer className="pointer-events-auto flex flex-wrap items-center justify-center gap-2 rounded-2xl border border-border/40 bg-chats p-1.5 shadow-float select-none">
      {children}
    </footer>
  )
}

/** A reader tab's bar: reply, reply all, forward and delete for its message. */
export function ActionBar({
  message,
  forwardDisabled,
  onReply,
  onReplyAll,
  onForward,
  onDelete,
}: {
  message: Message
  /** Forwarding needs the body and its attachments, so it waits for them. */
  forwardDisabled: boolean
  onReply: () => void
  onReplyAll: () => void
  onForward: () => void
  onDelete: () => void
}) {
  const { t } = useTranslation()
  return (
    <Bar>
      <ActionBarButton label={t('chat.actions.reply')} onClick={onReply}>
        <Reply size={15} />
      </ActionBarButton>
      {messageCanReplyAll(message) && (
        <ActionBarButton label={t('chat.actions.replyAll')} onClick={onReplyAll}>
          <ReplyAll size={15} />
        </ActionBarButton>
      )}
      <ActionBarButton label={t('chat.actions.forward')} disabled={forwardDisabled} onClick={onForward}>
        <Forward size={15} />
      </ActionBarButton>
      <ActionBarButton label={t('buttons.delete')} danger onClick={onDelete}>
        <Trash2 size={15} />
      </ActionBarButton>
    </Bar>
  )
}

// The bar under a conversation (the conversation-footer setting's "actions"),
// with the buttons chosen in Settings, in their order. Reply and forward take
// the newest message received (actionBarTarget) and open the full editor, as a
// message's own menu does. The rest take the whole conversation, as the
// header's do: the bar sits under all of it.
export function ConversationActionBar({ thread: shown }: { thread: Message }) {
  const { t } = useTranslation()
  // A tab's stand-in for its thread has neither its star nor its read state.
  const thread = useValue(() => findLocalThread(shown.thread_id)) ?? shown
  const target = useValue(actionBarTarget)
  const chosen = useValue(settings$.conversationFooterActions)
  const { actions } = useConversationActions(thread)

  const button = (id: ConversationFooterAction): ReactNode => {
    switch (id) {
      case 'reply':
        return (
          target && (
            <ActionBarButton key={id} label={t('chat.actions.reply')} onClick={() => replyToMessage(target)}>
              <Reply size={15} />
            </ActionBarButton>
          )
        )
      case 'replyAll':
        return (
          target &&
          messageCanReplyAll(target) && (
            <ActionBarButton key={id} label={t('chat.actions.replyAll')} onClick={() => replyToMessage(target, true)}>
              <ReplyAll size={15} />
            </ActionBarButton>
          )
        )
      case 'forward':
        return (
          target && (
            <ActionBarButton
              key={id}
              label={t('chat.actions.forward')}
              // Forwarding needs the body and its attachments.
              disabled={!!target.body_missing}
              onClick={() => void forwardMessage(target)}
            >
              <Forward size={15} />
            </ActionBarButton>
          )
        )
      case 'delete':
        return (
          <ActionBarButton
            key={id}
            label={t('buttons.delete')}
            danger
            // As the header's delete: deleteThread finds the thread's folder, and
            // whether the delete is permanent and has to be confirmed.
            onClick={() => void deleteThread(thread.thread_id)}
          >
            <Trash2 size={15} />
          </ActionBarButton>
        )
      case 'unread':
        return (
          <ActionBarButton
            key={id}
            label={t(thread.unread ? 'threads.actions.markAsRead' : 'threads.actions.markAsUnread')}
            onClick={() => void (thread.unread ? markThreadRead : markThreadUnread)(thread.thread_id)}
          >
            {thread.unread ? <MailOpen size={15} /> : <Mail size={15} />}
          </ActionBarButton>
        )
      case 'move':
        return <MoveButton key={`${id}:${thread.thread_id}`} thread={thread} />
      case 'tags':
        return (
          <ActionBarButton key={id} label={t('tags.title')} onClick={() => openTagDialog(thread.thread_id)}>
            <Tag size={15} />
          </ActionBarButton>
        )
      case 'tasks':
        return (
          actions.tasks.available && (
            <AddToTasksButton
              key={id}
              title={thread.subject}
              account={thread.account_id}
              threadId={thread.thread_id}
              labelled
            />
          )
        )
      default: {
        const action = actions[id]
        return (
          action.available && (
            <ActionBarButton
              key={id}
              label={action.label}
              danger={action.danger}
              disabled={action.disabled}
              onClick={action.run}
            >
              <action.icon size={15} className={action.active ? 'fill-amber-500 text-amber-500' : ''} />
            </ActionBarButton>
          )
        )
      }
    }
  }

  const buttons = chosen.map(button).filter(Boolean)
  if (buttons.length === 0) return null
  return (
    <div className="px-3 pb-3 pt-1">
      <Bar>{buttons}</Bar>
    </div>
  )
}

// Move to a folder, or copy: the rows of the conversation's own menu, whose
// flyouts list the folders, above the button.
function MoveButton({ thread }: { thread: Message }) {
  const { t } = useTranslation()
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  const ref = useRef<HTMLButtonElement>(null)
  return (
    <>
      <ActionBarButton
        ref={ref}
        label={t('threads.actions.moveTo')}
        active={!!menu}
        aria-haspopup="menu"
        aria-expanded={!!menu}
        onClick={() => {
          const rect = ref.current?.getBoundingClientRect()
          if (rect) setMenu({ x: rect.left, y: rect.top - 8 })
        }}
      >
        <FolderInput size={15} />
      </ActionBarButton>
      {menu && (
        <FloatingContextMenu
          x={menu.x}
          y={menu.y}
          placement="up"
          onClose={() => setMenu(null)}
          overlay
          overlayClassName="fixed inset-0 z-[60]"
          className="fixed z-[61] w-52 shadow-xl"
        >
          <ThreadMoveCopyItems
            threadId={thread.thread_id}
            accountId={thread.account_id}
            folderId={thread.folder_id}
            close={() => setMenu(null)}
          />
        </FloatingContextMenu>
      )}
    </>
  )
}
