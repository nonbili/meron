import { useValue } from '@legendapp/state/react'
import { BellOff, Eye, LogOut, Pause } from 'lucide-react'
import type { ReactNode } from 'react'
import type { ChatAccount } from '../../generated/protocol'
import { onMeronServer } from '../../lib/gateway'
import { mediaUrl } from '../../lib/composerMedia'
import { useTranslation } from '../../lib/i18n'
import { addChatAccount, canCompare, chats$, confirmSignOutOfChat, setChatAccount } from '../../states/chats'
import { setAccountSideNavHidden, settings$ } from '../../states/settings'
import { Avatar } from '../avatar/Avatar'
import { Button } from '../button/Button'
import { WallpaperRow } from '../dialog/AccountWallpaperCard'
import { SettingsGroup, ToggleRow } from '../dialog/AccountSettingsRows'
import { ServiceIcon } from './ServiceIcon'
import { serviceName, useChatLabels } from './labels'

/** What is wrong with an account, or what it waits for, with the way out. */
function Notice({ problem = false, text, action }: { problem?: boolean; text: string; action?: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-4 rounded-2xl border border-border/60 bg-raised/80 px-3.5 py-2.5 shadow-sm shadow-black/[0.03] dark:shadow-black/30">
      <p className={`min-w-0 text-xs break-words ${problem ? 'text-rose-500' : 'text-secondary'}`}>{text}</p>
      {action}
    </div>
  )
}

/** Settings: one chat account. */
export function ChatAccountPanel({ account }: { account: ChatAccount }) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const canSignIn = useValue(chats$.services).includes(account.service)
  const leaving = !!useValue(chats$.leaving[account.id])
  const shownInSideNav = !useValue(settings$.hiddenSideNavAccounts).includes(account.id)
  const verifyButton = (text: string) => (
    <Button size="sm" onClick={() => chats$.verifying.set(account.id)}>
      {text}
    </Button>
  )

  return (
    <div className="flex flex-col gap-4">
      <div className="flex min-w-0 items-center gap-3">
        <Avatar name={account.name} src={account.avatar ? mediaUrl(account.avatar) : undefined} size={40} />
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-[0.9375rem] leading-tight font-bold tracking-tight">{account.name}</h2>
          <p className="mt-0.5 flex items-center gap-1.5 text-[0.65625rem] font-medium text-secondary">
            <ServiceIcon service={account.service} size={13} />
            {[serviceName(account.service), account.trust === 'verified' && label('verified')]
              .filter(Boolean)
              .join(' · ')}
          </p>
        </div>
      </div>

      {account.signed_out ? (
        <Notice
          problem
          text={label('signedOut')}
          action={
            canSignIn && (
              <Button size="sm" onClick={() => addChatAccount(account.service, true)}>
                {label('signInAgain')}
              </Button>
            )
          }
        />
      ) : (
        <>
          {account.problem && <Notice problem text={account.problem} />}
          {canCompare(account) ? (
            <Notice
              text={account.trust === 'asked' ? label('verifyAsked', { name: account.name }) : label('unverified')}
              action={verifyButton(label('verify'))}
            />
          ) : (
            account.locked && <div>{verifyButton(label('unlock'))}</div>
          )}
        </>
      )}

      <SettingsGroup title={t('settings.pages.appearance')}>
        <WallpaperRow
          id={account.id}
          name={account.name}
          wallpaper={account.wallpaper}
          // Servers keep no pictures of the user's.
          canUpload={!onMeronServer()}
          onSelect={(wallpaper) => setChatAccount(account.id, { wallpaper: wallpaper ?? undefined })}
        />
      </SettingsGroup>
      <SettingsGroup title={t('settings.account.visibility')}>
        <ToggleRow
          icon={<Eye size={15} />}
          title={t('settings.account.showInSideNav')}
          hint={t('settings.account.showInSideNavHint')}
          checked={shownInSideNav}
          onChange={() => setAccountSideNavHidden(account.id, shownInSideNav)}
        />
      </SettingsGroup>
      <SettingsGroup title={t('settings.account.notificationsSync')}>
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
          disabled={leaving}
          onChange={() => void setChatAccount(account.id, { paused: !account.paused })}
        />
      </SettingsGroup>

      <button
        type="button"
        disabled={leaving}
        onClick={() => void confirmSignOutOfChat(account)}
        className="mt-1 flex cursor-pointer items-center gap-1.5 self-start rounded-lg px-2 py-1 text-xs font-semibold text-secondary transition-colors hover:text-rose-500 disabled:cursor-default disabled:opacity-50"
      >
        <LogOut size={12} />
        {label('signOut')}
      </button>
    </div>
  )
}
