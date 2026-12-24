import { Bell, BellOff, EyeOff, LogOut, SlidersHorizontal } from 'lucide-react'
import type { ChatAccount } from '../../generated/protocol'
import { useTranslation } from '../../lib/i18n'
import { confirmSignOutOfChat, setChatAccount } from '../../states/chats'
import { setAccountSideNavHidden } from '../../states/settings'
import { openSettingsAt } from '../../states/ui'
import { useChatLabels } from '../chats/labels'
import { RailContextMenu, RailMenuItem } from './RailContextMenu'

const secondary = 'text-secondary'

/** Right-click menu for a chat account's tile. */
export function ChatAccountContextMenu({
  account,
  x,
  y,
  onClose,
}: {
  account: ChatAccount
  x: number
  y: number
  onClose: () => void
}) {
  const { t } = useTranslation()
  const label = useChatLabels()
  return (
    <RailContextMenu x={x} y={y} onClose={onClose}>
      <RailMenuItem
        icon={<SlidersHorizontal size={13} className={secondary} />}
        label={t('settings.account.accountSettings')}
        onClick={() => {
          onClose()
          openSettingsAt('chats', '')
        }}
      />
      <RailMenuItem
        icon={account.muted ? <Bell size={13} className={secondary} /> : <BellOff size={13} className={secondary} />}
        label={t(account.muted ? 'settings.account.unmuteNotifications' : 'settings.account.muteNotifications')}
        onClick={() => {
          void setChatAccount(account.id, { muted: !account.muted })
          onClose()
        }}
      />
      <RailMenuItem
        icon={<EyeOff size={13} className={secondary} />}
        label={t('sidenav.actions.hideFromSideNav')}
        onClick={() => {
          setAccountSideNavHidden(account.id, true)
          onClose()
        }}
      />
      <RailMenuItem
        icon={<LogOut size={13} className={secondary} />}
        label={label('signOut')}
        onClick={() => {
          onClose()
          void confirmSignOutOfChat(account)
        }}
      />
    </RailContextMenu>
  )
}
