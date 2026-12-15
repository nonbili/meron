import { useEffect, useState } from 'react'
import { Plus, Send, Trash2 } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { accounts$, accountsLocked, canSendThrough, setAccountAliases, setAliasSmtp } from '../../states/accounts'
import { showToast } from '../../states/ui'
import type { Account, Alias } from '../../types'
import { SelectInput, TextInput } from '../field/Field'
import { SettingRow, SettingsGroup } from './AccountSettingsRows'
import { AliasSmtpForm } from './AliasSmtpForm'

// Send-as alias editor. Keeps all rows locally (including a half-typed one) and
// persists the list minus blank-email rows on every change. Each alias can send
// through another mail account's server (`send_via`) or a server of its own
// (`smtp`, saved by its form), for an address whose mail is forwarded here.
export function AccountAliasesCard({ account }: { account: Account }) {
  const { t } = useTranslation()
  const [aliasesVal, setAliasesVal] = useState<Alias[]>([])
  const others = useValue(accounts$).filter((other) => other.id !== account.id && canSendThrough(other))
  // In a shared demo, how an alias sends stays as it is: its own server
  // would be a new way out.
  const locked = useValue(accountsLocked)

  // Seed when switching accounts only — not on every persist, so a half-typed
  // row isn't wiped by the normalized list coming back.
  useEffect(() => {
    setAliasesVal(account.aliases ?? [])
    setSmtpOpen(null)
    setRouteOpen(null)
  }, [account.id])

  // The alias whose "Send through" picker was opened from its button. Most
  // aliases send through this account, so the picker stays out of the way
  // unless asked for, or the alias already sends some other way.
  const [routeOpen, setRouteOpen] = useState<number | null>(null)

  // The alias whose SMTP server form is open, by row.
  const [smtpOpen, setSmtpOpen] = useState<number | null>(null)
  // Whether that form's save is waiting on the server: until it answers, the
  // row's picker and remove button stay put.
  const [smtpChecking, setSmtpChecking] = useState(false)

  // Picking how an alias sends: its own server opens the form (nothing is
  // saved until it signs in); anything else first takes a saved server away.
  const chooseSendThrough = async (i: number, value: string) => {
    if (value === OWN_SMTP) {
      setSmtpOpen(i)
      return
    }
    setSmtpOpen(null)
    // Stays open after the choice, even "This account": hiding the picker
    // under the user's hand would drop keyboard focus mid-choice.
    setRouteOpen(i)
    const alias = aliasesVal[i]
    if (alias.smtp) {
      try {
        await setAliasSmtp(account.id, alias.email, null)
      } catch (err) {
        showToast(err instanceof Error ? err.message : String(err), 'error')
        return
      }
    }
    updateAliases(aliasesVal.map((a, j) => (j === i ? { ...withSendVia(a, value), smtp: undefined } : a)))
  }

  const updateAliases = (next: Alias[]) => {
    setAliasesVal(next)
    void setAccountAliases(
      account.id,
      next.filter((a) => a.email.trim()),
    )
  }

  return (
    <SettingsGroup title={t('settings.account.sending')}>
      <SettingRow
        title={t('settings.account.aliases')}
        hint={t('settings.account.aliasesHint')}
        control={
          <button
            onClick={() => updateAliases([...aliasesVal, { email: '', name: '' }])}
            className="flex items-center gap-1 text-xs font-semibold text-accent hover:underline cursor-pointer"
          >
            <Plus size={12} /> {t('settings.account.addAlias')}
          </button>
        }
      />
      {aliasesVal.map((alias, i) => {
        const route = sendThroughValue(alias, smtpOpen === i, others)
        const showRoute = !locked && !!alias.email.trim() && (route !== '' || routeOpen === i)
        return (
          <div key={i} className="px-3.5 py-2">
            <div className="flex items-center gap-2">
              {/* A server of its own is saved under the address, and goes with
                it: the address is fixed until the server is removed, so a
                stray keystroke can't drop the server and its password. */}
              <TextInput
                type="email"
                value={alias.email}
                readOnly={!!alias.smtp}
                title={alias.smtp ? t('settings.account.aliasSmtpLocksAddress') : undefined}
                onChange={(e) =>
                  updateAliases(aliasesVal.map((a, j) => (j === i ? { ...a, email: e.target.value } : a)))
                }
                className="min-w-24 flex-1 font-medium read-only:text-secondary"
                placeholder="alias@example.com"
              />
              <TextInput
                type="text"
                value={alias.name ?? ''}
                onChange={(e) =>
                  updateAliases(aliasesVal.map((a, j) => (j === i ? { ...a, name: e.target.value } : a)))
                }
                className="w-36 min-w-16 shrink"
                placeholder={t('settings.account.aliasNamePlaceholder')}
              />
              {/* Hidden, but holding its place, when there is nothing to
                toggle: no address yet, or the alias already sends elsewhere. */}
              <button
                onClick={() => setRouteOpen(routeOpen === i ? null : i)}
                className={`flex h-6 w-6 shrink-0 items-center justify-center rounded-full hover:bg-active transition-colors cursor-pointer ${
                  routeOpen === i ? 'text-accent' : 'text-secondary'
                } ${locked || !alias.email.trim() || route !== '' ? 'invisible' : ''}`}
                title={t('settings.account.aliasSendVia')}
                aria-label={t('settings.account.aliasSendVia')}
                aria-expanded={showRoute}
              >
                <Send size={13} />
              </button>
              <button
                disabled={smtpChecking && smtpOpen === i}
                onClick={() => {
                  setSmtpOpen(null)
                  setRouteOpen(null)
                  updateAliases(aliasesVal.filter((_, j) => j !== i))
                }}
                className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full hover:bg-active text-secondary transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed"
                aria-label={t('settings.account.removeAlias')}
              >
                <Trash2 size={13} />
              </button>
            </div>
            {showRoute && (
              <div
                className="mt-1.5 flex min-w-0 items-center gap-2"
                title={t('settings.account.aliasSendViaHint', { email: alias.email.trim() })}
              >
                <span className="shrink-0 pl-1 text-xs text-secondary">{t('settings.account.aliasSendVia')}</span>
                <SelectInput
                  value={route}
                  onChange={(e) => void chooseSendThrough(i, e.target.value)}
                  disabled={smtpChecking && smtpOpen === i}
                  aria-label={t('settings.account.aliasSendVia')}
                  wrapperClassName="w-52 min-w-0 shrink"
                >
                  <option value="">{t('settings.account.aliasSendViaSelf')}</option>
                  {others.map((other) => (
                    <option key={other.id} value={other.id}>
                      {other.email}
                    </option>
                  ))}
                  <option value={OWN_SMTP}>{t('settings.account.aliasSendViaSmtp')}</option>
                </SelectInput>
                {alias.smtp && smtpOpen !== i && (
                  <button
                    onClick={() => setSmtpOpen(i)}
                    className="min-w-0 truncate text-xs text-accent hover:underline cursor-pointer"
                  >
                    {alias.smtp.host}
                  </button>
                )}
              </div>
            )}
            {smtpOpen === i && alias.email.trim() && (
              <AliasSmtpForm
                accountId={account.id}
                alias={alias}
                onSaved={(smtp) => {
                  // By address, not row: rows can move while the server signs in.
                  const saved = alias.email.trim().toLowerCase()
                  setAliasesVal((list) =>
                    list.map((a) =>
                      a.email.trim().toLowerCase() === saved ? { ...withSendVia(a, ''), smtp: smtp ?? undefined } : a,
                    ),
                  )
                  setSmtpOpen(null)
                }}
                onCancel={() => setSmtpOpen(null)}
                onBusy={setSmtpChecking}
              />
            )}
          </div>
        )
      })}
    </SettingsGroup>
  )
}

// The alias linked to send through `via`, or through its own account when empty.
function withSendVia(alias: Alias, via: string): Alias {
  const { send_via: _, ...rest } = alias
  return via ? { ...rest, send_via: via } : rest
}

const OWN_SMTP = '__smtp__'

// What the alias's "Send through" picker shows: its own server (saved, or
// being set up), the account it is linked to, or this account.
function sendThroughValue(alias: Alias, editing: boolean, others: Account[]): string {
  if (alias.smtp || editing) return OWN_SMTP
  return others.some((other) => other.id === alias.send_via) ? (alias.send_via ?? '') : ''
}
