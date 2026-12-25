import { useValue } from '@legendapp/state/react'
import {
  Archive,
  ArchiveRestore,
  Bell,
  BellOff,
  ExternalLink,
  LogOut,
  Pin,
  PinOff,
  SquarePlus,
  Users,
  type LucideIcon,
} from 'lucide-react'
import { useState, type MouseEvent } from 'react'
import type { Chat } from '../../generated/protocol'
import { openChatWindow } from '../../lib/chatWindow'
import { useTranslation } from '../../lib/i18n'
import { threadWindowSession } from '../../lib/windowSession'
import { chatKey, chats$, confirmLeaveChat, hasMembers, setChat, showMembers } from '../../states/chats'
import { chatOfTab, openChatTab, pickChat } from '../../states/chatTabs'
import { compose$ } from '../../states/composeState'
import { settings$ } from '../../states/settings'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { MenuItem } from '../menu/MenuItem'
import { useChatLabels } from './labels'

/** What can be done with a chat as a whole: `open` shows it at an event, and
 *  is missing where there is nothing to do. `onOpen` opens the chat. */
export function useChatMenu(chat: Chat | undefined, onOpen: (chat: Chat) => unknown = pickChat) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const tabs = useValue(settings$.conversationTabs)
  const inTab = useValue(() => !!chat && compose$.tabs.get().some((tab) => chatOfTab(tab) === chatKey(chat)))
  const [at, setAt] = useState<{ x: number; y: number } | null>(null)
  const account = useValue(() => chats$.accounts.get().find(({ id }) => id === chat?.account_id))
  if (!chat || !account || chat.invited) return { open: undefined, menu: null }

  const items: [LucideIcon, string, () => void, boolean?][] = []
  if (tabs && !inTab && !threadWindowSession)
    items.push([SquarePlus, t('threads.actions.openInNewTab'), () => openChatTab(chat)])
  if (!threadWindowSession)
    items.push([ExternalLink, t('threads.actions.openInNewWindow'), () => void openChatWindow(chat)])
  if (hasMembers(chat)) items.push([Users, label('members'), () => showMembers(chat, onOpen)])
  // Who left hears no more of it.
  if (account.can_mute && chat.joined)
    items.push(
      chat.muted
        ? [Bell, label('unmute'), () => setChat(chat, { muted: false })]
        : [BellOff, label('mute'), () => setChat(chat, { muted: true })],
    )
  if (account.can_pin && chat.joined)
    items.push(
      chat.pinned
        ? [PinOff, label('unpin'), () => setChat(chat, { pinned: false })]
        : [Pin, label('pin'), () => setChat(chat, { pinned: true })],
    )
  if (account.can_archive && chat.joined)
    items.push(
      chat.archived
        ? [ArchiveRestore, label('unarchive'), () => setChat(chat, { archived: false })]
        : [Archive, label('archive'), () => setChat(chat, { archived: true })],
    )
  if (chat.joined && (chat.kind === 'direct' ? account.can_leave_direct : account.can_leave))
    items.push([LogOut, label('leave'), () => void confirmLeaveChat(chat), true])
  if (!items.length) return { open: undefined, menu: null }

  const open = (event: MouseEvent<HTMLElement>) => {
    event.preventDefault()
    // From the keyboard there is no pointer to open it at.
    const box = event.currentTarget.getBoundingClientRect()
    setAt({ x: event.clientX || box.left, y: event.clientY || box.bottom })
  }
  const menu = at && (
    <FloatingContextMenu
      x={at.x}
      y={at.y}
      onClose={() => setAt(null)}
      overlay
      className="fixed z-50 min-w-44 shadow-xl"
    >
      {items.map(([Icon, text, run, danger]) => (
        <MenuItem
          key={text}
          icon={<Icon size={13} className={danger ? undefined : 'text-secondary'} />}
          label={text}
          danger={danger}
          onClick={() => {
            setAt(null)
            run()
          }}
        />
      ))}
    </FloatingContextMenu>
  )
  return { open, menu }
}
