import { useValue } from '@legendapp/state/react'
import { MessageCircle } from 'lucide-react'
import { clsx } from '../../lib/utils'
import { chats$, openChats } from '../../states/chats'
import { ui$ } from '../../states/ui'
import { IconButton } from '../button/IconButton'
import { railIndicator, railTileShape } from '../sidenav/SortableRailItems'
import { UnreadCountBadge } from '../sidenav/UnreadCountBadge'
import { useChatLabels } from './labels'

/** Whether the rail has anything to open: accounts are added in Settings. */
export const useHasChats = () => useValue(() => chats$.accounts.get().length > 0 || ui$.chatsOpen.get())

/** Opens the chats: a rail tile, or a header button where the rail is hidden. */
export function ChatsButton({ variant = 'header', className }: { variant?: 'rail' | 'header'; className?: string }) {
  const label = useChatLabels()
  const open = useValue(ui$.chatsOpen)
  const shown = useHasChats()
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
        onClick={openChats}
      />
    )
  return (
    <div className={clsx('relative flex w-full justify-center group', className)}>
      {railIndicator(open)}
      <div className="relative">
        <button
          type="button"
          className={`flex h-10 w-10 items-center justify-center cursor-pointer ${railTileShape(open)} ${
            open
              ? 'bg-accent text-accent-label'
              : 'bg-sidenav-ink/10 text-sidenav-ink/60 group-hover:bg-sidenav-ink/20 group-hover:text-sidenav-ink'
          }`}
          onClick={openChats}
          title={title}
          aria-label={title}
          aria-current={open ? 'page' : undefined}
        >
          <MessageCircle size={19} />
        </button>
        <UnreadCountBadge count={unread} />
      </div>
    </div>
  )
}
