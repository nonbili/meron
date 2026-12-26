import { useValue } from '@legendapp/state/react'
import { CheckCheck, EyeOff, MessageCircle, Plus, SlidersHorizontal } from 'lucide-react'
import { useState } from 'react'
import { ALL_CHATS, chatSourceAccount } from '../../lib/chatSources'
import { useTranslation } from '../../lib/i18n'
import { clsx } from '../../lib/utils'
import { chats$, isPaused, listedAccount, markChatsRead, openChats } from '../../states/chats'
import { setAllChatsSideNavVisible, settings$ } from '../../states/settings'
import { openSettingsAt, ui$ } from '../../states/ui'
import { IconButton } from '../button/IconButton'
import { RailContextMenu, RailMenuItem } from '../sidenav/RailContextMenu'
import { railIndicator, railTileShape } from '../sidenav/SortableRailItems'
import { UnreadCountBadge } from '../sidenav/UnreadCountBadge'
import { useChatLabels } from './labels'

/** Right-click menu for the tile of all chats. */
function AllChatsMenu({ x, y, onClose }: { x: number; y: number; onClose: () => void }) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const accounts = useValue(chats$.accounts)
  const marking = useValue(chats$.markingAll)
  // What the badge leaves out, as of muted chats, is marked too. While the list
  // is of the archived ones there is no telling.
  const anyUnread = useValue(
    () =>
      chats$.archived.get() ||
      !!chats$.list.get()?.some((chat) => chat.unread > 0 && !chat.invited && !isPaused(chat.account_id)),
  )
  const markAll = async () => {
    onClose()
    chats$.markingAll.set(true)
    try {
      await markChatsRead(accounts.map(({ id }) => ({ accountId: chatSourceAccount(id), folderId: ALL_CHATS })))
    } finally {
      chats$.markingAll.set(false)
    }
  }
  return (
    <RailContextMenu x={x} y={y} onClose={onClose}>
      <RailMenuItem
        className="disabled:cursor-not-allowed disabled:opacity-50"
        disabled={!anyUnread || marking}
        icon={<CheckCheck size={13} className="text-secondary" />}
        label={t('threads.actions.markAllAsRead')}
        onClick={() => void markAll()}
      />
      {accounts.some((account) => account.can_join) && (
        <RailMenuItem
          icon={<Plus size={13} className="text-secondary" />}
          label={label('joinChat')}
          onClick={() => {
            onClose()
            // The chat is shown there once joined.
            openChats()
            chats$.joining.set(true)
          }}
        />
      )}
      <RailMenuItem
        icon={<SlidersHorizontal size={13} className="text-secondary" />}
        label={label('accounts')}
        onClick={() => {
          onClose()
          openSettingsAt(accounts[0]?.id ?? 'general', '')
        }}
      />
      <RailMenuItem
        icon={<EyeOff size={13} className="text-secondary" />}
        label={t('sidenav.actions.hideFromSideNav')}
        onClick={() => {
          onClose()
          setAllChatsSideNavVisible(false)
        }}
      />
    </RailContextMenu>
  )
}

/** Opens everybody's chats: a rail tile, or a header button where the rail is
 *  hidden. */
export function ChatsButton({
  variant = 'header',
  shortcut,
  className,
}: {
  variant?: 'rail' | 'header'
  shortcut?: string
  className?: string
}) {
  const label = useChatLabels()
  const open = useValue(ui$.chatsOpen)
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  // Also for an account without a tile of its own.
  const active = useValue(() => {
    const listed = listedAccount()
    return ui$.chatsOpen.get() && (!listed || settings$.hiddenSideNavAccounts.get().includes(listed.id))
  })
  const shown = useValue(() => chats$.accounts.get().length > 0)
  const showUnread = useValue(settings$.showUnreadAccountBadge)
  const unread = useValue(() => chats$.accounts.get().reduce((sum, account) => sum + account.unread, 0))
  if (!shown) return null
  const title = label('title')
  if (variant === 'header')
    return (
      <IconButton
        icon={MessageCircle}
        iconSize={16}
        label={title}
        size="md"
        radius="lg"
        active={open}
        className={className}
        onClick={() => openChats()}
      />
    )
  return (
    <div className={clsx('relative flex w-full justify-center group', className)}>
      {railIndicator(active)}
      <div className="relative">
        <button
          type="button"
          className={`flex h-10 w-10 items-center justify-center cursor-pointer ${railTileShape(active)} ${
            active
              ? 'bg-accent text-accent-label'
              : 'bg-sidenav-ink/10 text-sidenav-ink/60 group-hover:bg-sidenav-ink/20 group-hover:text-sidenav-ink'
          }`}
          onClick={() => openChats()}
          onContextMenu={(event) => {
            event.preventDefault()
            event.stopPropagation()
            // From the keyboard there is no pointer to open it at.
            const box = event.currentTarget.getBoundingClientRect()
            setMenu({ x: event.clientX || box.right, y: event.clientY || box.top })
          }}
          title={title + (shortcut ? ` (${shortcut})` : '')}
          aria-label={title}
          aria-current={active ? 'page' : undefined}
        >
          <MessageCircle size={19} />
        </button>
        {showUnread && <UnreadCountBadge count={unread} />}
      </div>
      {menu && <AllChatsMenu {...menu} onClose={() => setMenu(null)} />}
    </div>
  )
}
