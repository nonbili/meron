import { useEffect, useRef, useState } from 'react'
import { useTranslation } from '../../lib/i18n'
import { setAliasSmtp } from '../../states/accounts'
import type { Alias, AliasSmtp } from '../../types'
import { SelectInput, TextInput } from '../field/Field'
import { securityAfterPortEdit, type MailSecurity } from './accountSecurity'

// An alias's own SMTP server, for an address with no mailbox to add as an
// account (a forwarding service and a relay). Nothing is saved until the core
// has signed in with it; the password then goes to the secret store, and a
// blank one keeps the saved password as long as nothing else changed.
export function AliasSmtpForm({
  accountId,
  alias,
  onSaved,
  onCancel,
  onBusy,
}: {
  accountId: string
  alias: Alias
  onSaved: (smtp: AliasSmtp | null) => void
  onCancel: () => void
  /** Whether a save is waiting on the server: the alias's other controls
   * hold still meanwhile, or they would contradict what the save stores. */
  onBusy: (busy: boolean) => void
}) {
  const { t } = useTranslation()
  const saved = alias.smtp ?? null
  const [host, setHost] = useState(saved?.host ?? '')
  const [port, setPort] = useState(saved ? String(saved.port) : '587')
  const [security, setSecurity] = useState<MailSecurity>((saved?.security as MailSecurity | undefined) ?? 'starttls')
  const [securityTouched, setSecurityTouched] = useState(!!saved)
  // A saved server without a login stays without one; a new one starts from
  // the address, the usual login.
  const [user, setUser] = useState(saved ? (saved.user ?? '') : alias.email.trim())
  const [password, setPassword] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  // The sign-in can take a while; a form closed meanwhile (its alias removed,
  // another account opened) reports nothing back.
  const mounted = useRef(true)
  useEffect(
    () => () => {
      mounted.current = false
    },
    [],
  )

  const run = async (smtp: AliasSmtp | null) => {
    setBusy(true)
    onBusy(true)
    setError('')
    try {
      await setAliasSmtp(accountId, alias.email, smtp, smtp ? password : '')
      if (!mounted.current) return
      setPassword('')
      onSaved(smtp)
    } catch (err) {
      if (mounted.current) setError(err instanceof Error ? err.message : String(err))
    } finally {
      onBusy(false)
      if (mounted.current) setBusy(false)
    }
  }

  const save = () => run({ host: host.trim(), port: Number.parseInt(port, 10) || 0, security, user: user.trim() })

  return (
    <div className="mt-1.5 flex flex-col gap-1.5 rounded-xl border border-border/60 p-2.5">
      <div className="flex items-center gap-2">
        <TextInput
          value={host}
          onChange={(e) => setHost(e.target.value)}
          className="flex-1"
          placeholder="smtp.example.com"
          aria-label={t('accounts.fields.smtpHost')}
        />
        <TextInput
          value={port}
          inputMode="numeric"
          onChange={(e) => {
            setPort(e.target.value)
            setSecurity((current) => securityAfterPortEdit(current, securityTouched, e.target.value))
          }}
          className="w-16 shrink-0"
          aria-label={t('accounts.fields.port')}
        />
        <SelectInput
          value={security}
          onChange={(e) => {
            setSecurity(e.target.value as MailSecurity)
            setSecurityTouched(true)
          }}
          wrapperClassName="w-28 shrink-0"
          aria-label={t('accounts.fields.smtpSecurity')}
        >
          <option value="tls">TLS</option>
          <option value="starttls">STARTTLS</option>
          <option value="none">{t('accounts.security.none')}</option>
        </SelectInput>
      </div>
      <div className="flex items-center gap-2">
        <TextInput
          value={user}
          onChange={(e) => setUser(e.target.value)}
          className="flex-1"
          placeholder={t('accounts.fields.username')}
          aria-label={t('accounts.fields.username')}
        />
        <TextInput
          type="password"
          value={password}
          onChange={(e) => setPassword(e.target.value)}
          className="flex-1"
          placeholder={saved ? t('accounts.fields.passwordUnchanged') : t('accounts.fields.password')}
          aria-label={t('accounts.fields.password')}
        />
      </div>
      {error && <p className="text-xs text-rose-500 break-words">{error}</p>}
      <div className="flex items-center justify-end gap-3">
        {saved && (
          <button
            onClick={() => void run(null)}
            disabled={busy}
            className="mr-auto text-xs font-semibold text-secondary hover:text-primary disabled:opacity-60 cursor-pointer"
          >
            {t('settings.account.aliasSmtpRemove')}
          </button>
        )}
        <button
          onClick={onCancel}
          disabled={busy}
          className="text-xs font-semibold text-secondary hover:text-primary disabled:opacity-60 cursor-pointer"
        >
          {t('buttons.cancel')}
        </button>
        <button
          onClick={() => void save()}
          disabled={busy || !host.trim()}
          className="text-xs font-semibold text-accent hover:underline disabled:opacity-60 cursor-pointer"
        >
          {busy ? t('settings.account.aliasSmtpChecking') : t('buttons.save')}
        </button>
      </div>
    </div>
  )
}
