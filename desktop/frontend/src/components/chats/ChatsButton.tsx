import { useValue } from '@legendapp/state/react'
import { MessageCircle } from 'lucide-react'
import { clsx } from '../../lib/utils'
import { chats$, listedAccount, openChats } from '../../states/chats'
import { settings$ } from '../../states/settings'
import { ui$ } from '../../states/ui'
import { IconButton } from '../button/IconButton'
import { railIndicator, railTileShape } from '../sidenav/SortableRailItems'
import { UnreadCountBadge } from '../sidenav/UnreadCountBadge'
import { useChatLabels } from './labels'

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
          title={title + (shortcut ? ` (${shortcut})` : '')}
          aria-label={title}
          aria-current={active ? 'page' : undefined}
        >
          <MessageCircle size={19} />
        </button>
        {showUnread && <UnreadCountBadge count={unread} />}
      </div>
    </div>
  )
}
