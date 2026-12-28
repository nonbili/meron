import { useEffect, useRef, useState, type ReactNode } from 'react'
import { useValue } from '@legendapp/state/react'
import { Copy, LogOut, UserPlus, Users, X } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { invoke } from '../../lib/bridge'
import { copyText } from '../../lib/native'
import { invitationLink, type SharedInfo, type SharedInvitation, type SharedPerson } from '../../states/sharing'
import { confirmAction, showToast, ui$ } from '../../states/ui'
import type { Account } from '../../types'
import { TextInput } from '../field/Field'
import { SettingRow, SettingsGroup, ToggleRow } from './AccountSettingsRows'

function RowButton({ onClick, disabled, children }: { onClick: () => void; disabled?: boolean; children: ReactNode }) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-primary font-bold text-[0.625rem] cursor-pointer transition-colors disabled:opacity-50 disabled:cursor-default"
    >
      {children}
    </button>
  )
}

// Who else on the server has this mailbox: its owner lets them in with links
// good for one person, and takes them out; the others can leave. `shareable`:
// whether the user could share it, if it isn't yet.
export function AccountSharingGroup({ account, shareable }: { account: Account; shareable: boolean }) {
  const { t } = useTranslation()
  const sharingOn = useValue(ui$.system)?.sharing === true
  const shared = account.shared
  const [info, setInfo] = useState<SharedInfo | null>(null)
  const [link, setLink] = useState('')
  const [busy, setBusy] = useState(false)
  // The panel stays mounted from one account to the next: an answer about the
  // one before is not shown for this one.
  const shown = useRef(account.id)
  shown.current = account.id

  useEffect(() => {
    setInfo(null)
    setLink('')
  }, [account.id])

  // Read again as the accounts are: the server says when a mailbox changed.
  useEffect(() => {
    if (!shared) return
    let alive = true
    invoke<SharedInfo>('shared.members', { id: account.id })
      .then((next) => {
        if (alive) setInfo(next)
      })
      .catch(() => {})
    return () => {
      alive = false
    }
  }, [account.id, shared])

  if (!shared && !(sharingOn && shareable)) return null

  /** Runs a command on this mailbox; null when it was refused, which the user is told. */
  const run = async <T,>(command: string, params: Record<string, unknown> = {}): Promise<T | null> => {
    setBusy(true)
    try {
      return await invoke<T>(command, { id: account.id, ...params })
    } catch (error) {
      showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateSetting'), 'error')
      return null
    } finally {
      setBusy(false)
    }
  }
  const update = async (command: string, params?: Record<string, unknown>) => {
    const id = account.id
    const next = await run<SharedInfo>(command, params)
    if (next && shown.current === id) setInfo(next)
  }
  const confirm = (key: 'share' | 'stop' | 'leave') =>
    confirmAction({
      title: t(`sharing.${key}Title`, { email: account.email }),
      message: t(`sharing.${key}Message`),
      confirmLabel: t(`sharing.${key}`),
      cancelLabel: t('buttons.cancel'),
      tone: key === 'share' ? 'default' : 'danger',
    })

  // The accounts are read again once the server says this one changed.
  const share = async () => {
    if (await confirm('share')) await update('shared.share')
  }
  const stop = async () => {
    if (await confirm('stop')) await run('shared.stop')
  }
  const leave = async () => {
    if (await confirm('leave')) await run('shared.leave')
  }

  const invite = async () => {
    const id = account.id
    const invitation = await run<SharedInvitation>('shared.invite')
    if (!invitation?.path) return
    try {
      const next = await invitationLink(invitation.path)
      if (shown.current === id) setLink(next)
    } catch (error) {
      showToast(error instanceof Error ? error.message : t('accounts.toast.failedToUpdateSetting'), 'error')
    }
    await update('shared.members')
  }
  const remove = async (person: SharedPerson) => {
    const confirmed = await confirmAction({
      title: t('sharing.removeTitle', { name: person.name }),
      message: t('sharing.removeMessage'),
      confirmLabel: t('sharing.remove'),
      cancelLabel: t('buttons.cancel'),
      tone: 'danger',
    })
    if (confirmed) await update('shared.removeMember', { member: person.id })
  }
  const withdraw = async (invitation: SharedInvitation) => {
    setLink('')
    await update('shared.revokeInvite', { invitation: invitation.id })
  }

  if (!shared) {
    return (
      <SettingsGroup title={t('sharing.title')}>
        <SettingRow
          title={t('sharing.shareRow')}
          hint={t('sharing.shareHint')}
          control={
            <RowButton disabled={busy} onClick={() => void share()}>
              <Users size={12} />
              {t('sharing.share')}
            </RowButton>
          }
        />
      </SettingsGroup>
    )
  }

  const full = !!info && info.people.length + info.invitations.length >= info.max_people
  return (
    <SettingsGroup title={t('sharing.title')}>
      {(info?.people ?? []).map((person) => (
        <SettingRow
          key={person.id ?? 'owner'}
          title={person.you ? t('sharing.you', { name: person.name }) : person.name}
          control={
            person.owner ? (
              <span className="text-xs text-secondary">{t('sharing.owner')}</span>
            ) : info?.owner ? (
              <RowButton disabled={busy} onClick={() => void remove(person)}>
                <X size={12} />
                {t('sharing.remove')}
              </RowButton>
            ) : null
          }
        />
      ))}
      {(info?.invitations ?? []).map((invitation) => (
        <SettingRow
          key={invitation.id}
          title={t('sharing.pending', {
            date: new Date(invitation.expires).toLocaleDateString([], {
              month: 'short',
              day: 'numeric',
            }),
          })}
          control={
            <RowButton disabled={busy} onClick={() => void withdraw(invitation)}>
              <X size={12} />
              {t('sharing.withdraw')}
            </RowButton>
          }
        />
      ))}
      {link && (
        <div className="flex flex-col gap-1.5 px-3.5 py-2.5">
          <div className="flex items-center gap-2">
            <TextInput
              readOnly
              aria-label={t('sharing.invite')}
              className="min-w-0 flex-1"
              value={link}
              onFocus={(event) => event.currentTarget.select()}
            />
            <RowButton
              onClick={() =>
                void copyText(link).then(
                  () => showToast(t('common.copied'), 'success'),
                  () => {},
                )
              }
            >
              <Copy size={12} />
              {t('common.copy')}
            </RowButton>
          </div>
          <p className="text-[0.65625rem] text-secondary">{t('sharing.linkHint')}</p>
        </div>
      )}
      {info?.owner && sharingOn && (
        <SettingRow
          title={t('sharing.invite')}
          hint={full ? t('sharing.full', { count: info.max_people }) : t('sharing.inviteHint')}
          control={
            <RowButton disabled={busy || full} onClick={() => void invite()}>
              <UserPlus size={12} />
              {t('sharing.createLink')}
            </RowButton>
          }
        />
      )}
      {info?.owner && (
        <ToggleRow
          title={t('sharing.permanentDelete')}
          hint={t('sharing.permanentDeleteHint')}
          checked={info.permanent_delete}
          disabled={busy}
          onChange={() =>
            void update('shared.setPermanentDelete', {
              enabled: !info.permanent_delete,
            })
          }
        />
      )}
      <div className="flex min-h-11 items-center px-3.5 py-2">
        <RowButton disabled={busy} onClick={() => void (shared.member ? leave() : stop())}>
          <LogOut size={12} />
          {shared.member ? t('sharing.leave') : t('sharing.stop')}
        </RowButton>
      </div>
    </SettingsGroup>
  )
}
