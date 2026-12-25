import { useValue } from '@legendapp/state/react'
import { BellOff, Eye, LogOut, Pause, Plus, ShieldCheck } from 'lucide-react'
import { onMeronServer } from '../../lib/gateway'
import { mediaUrl } from '../../lib/composerMedia'
import { useTranslation } from '../../lib/i18n'
import { addChatAccount, canCompare, chats$, confirmSignOutOfChat, setChatAccount } from '../../states/chats'
import { setAccountSideNavHidden, settings$ } from '../../states/settings'
import { Avatar } from '../avatar/Avatar'
import { Button } from '../button/Button'
import { WallpaperRow } from '../dialog/AccountWallpaperCard'
import { ToggleRow } from '../dialog/AccountSettingsRows'
import { ServiceIcon } from './ServiceIcon'
import { serviceName, useChatLabels } from './labels'

/** Settings: the chat accounts, adding one, and signing out. */
export function ChatAccountsPanel() {
  const { t } = useTranslation()
  const label = useChatLabels()
  const accounts = useValue(chats$.accounts)
  const services = useValue(chats$.services)
  const leaving = useValue(chats$.leaving)
  const hidden = useValue(settings$.hiddenSideNavAccounts)

  return (
    <div className="flex flex-col gap-4">
      <h3 className="text-sm font-bold">{label('accounts')}</h3>
      {accounts.length === 0 && <p className="text-xs text-secondary">{label('noAccounts')}</p>}
      {accounts.length > 0 && (
        <ul className="divide-rows-border/40 rounded-xl border border-border/60">
          {accounts.map((account) => (
            <li key={account.id}>
              <div className="flex items-center gap-3 px-4 py-3">
                <Avatar name={account.name} src={account.avatar ? mediaUrl(account.avatar) : undefined} size={32} />
                <div className="min-w-0 flex-1">
                  <p className="truncate text-[0.8125rem] font-semibold">{account.name}</p>
                  <p className="flex items-center gap-1.5 text-xs text-secondary">
                    <ServiceIcon service={account.service} size={13} />
                    {serviceName(account.service)}
                  </p>
                  {account.trust === 'verified' && (
                    <p className="flex items-center gap-1 text-xs text-secondary">
                      <ShieldCheck size={12} aria-hidden="true" />
                      {label('verified')}
                    </p>
                  )}
                  {account.trust === 'unverified' && <p className="text-xs text-secondary">{label('unverified')}</p>}
                  {account.trust === 'asked' && (
                    <p className="text-xs text-secondary">{label('verifyAsked', { name: account.name })}</p>
                  )}
                  {account.problem && (
                    <p className="text-xs break-words text-rose-500">
                      {account.signed_out ? label('signedOut') : account.problem}
                    </p>
                  )}
                </div>
                {account.signed_out && services.includes(account.service) && (
                  <Button size="sm" variant="secondary" onClick={() => addChatAccount(account.service, true)}>
                    {label('signInAgain')}
                  </Button>
                )}
                {canCompare(account) && !account.signed_out && (
                  <Button size="sm" variant="secondary" onClick={() => chats$.verifying.set(account.id)}>
                    {label('verify')}
                  </Button>
                )}
                {account.locked && !canCompare(account) && !account.signed_out && (
                  <Button size="sm" variant="secondary" onClick={() => chats$.verifying.set(account.id)}>
                    {label('unlock')}
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="danger"
                  leftIcon={LogOut}
                  disabled={!!leaving[account.id]}
                  onClick={() => void confirmSignOutOfChat(account)}
                >
                  {label('signOut')}
                </Button>
              </div>
              <WallpaperRow
                id={account.id}
                name={account.name}
                wallpaper={account.wallpaper}
                // Servers keep no pictures of the user's.
                canUpload={!onMeronServer()}
                onSelect={(wallpaper) => setChatAccount(account.id, { wallpaper: wallpaper ?? undefined })}
              />
              <ToggleRow
                icon={<Eye size={15} />}
                title={t('settings.account.showInSideNav')}
                hint={t('settings.account.showInSideNavHint')}
                checked={!hidden.includes(account.id)}
                onChange={() => setAccountSideNavHidden(account.id, !hidden.includes(account.id))}
              />
              <ToggleRow
                icon={<BellOff size={15} />}
                title={t('settings.account.muteNotifications')}
                hint={t('settings.account.muteNotificationsHint')}
                checked={account.muted}
                onChange={() => void setChatAccount(account.id, { muted: !account.muted })}
              />
              <ToggleRow
                icon={<Pause size={15} />}
                title={t('settings.account.pauseAccount')}
                hint={[t('settings.account.pauseAccountHint'), account.service === 'signal' && label('pauseHintSignal')]
                  .filter(Boolean)
                  .join(' ')}
                checked={account.paused}
                disabled={!!leaving[account.id]}
                onChange={() => void setChatAccount(account.id, { paused: !account.paused })}
              />
            </li>
          ))}
        </ul>
      )}
      <div className="flex flex-wrap gap-2">
        {services.map((service) => (
          <Button key={service} variant="secondary" leftIcon={Plus} onClick={() => addChatAccount(service)}>
            {label('addAccount', { service: serviceName(service) })}
          </Button>
        ))}
      </div>
    </div>
  )
}
