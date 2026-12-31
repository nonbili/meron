import { useId, useState } from 'react'
import { Copy, Pencil } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { copyText } from '../../lib/native'
import { errorMessage } from '../../lib/errors'
import { updateCalendarConnection, type CalendarAccount } from '../../states/caldav'
import { showToast } from '../../states/ui'
import { Button } from '../button/Button'
import { Form } from '../field/Form'
import { TextInput } from '../field/Field'
import { PlainHttpWarning } from '../field/PlainHttpWarning'

/** An address as typed, which may leave out https, or null for none. */
function parseAddress(address: string): URL | null {
  const typed = address.trim()
  try {
    return new URL(typed.includes('://') ? typed : `https://${typed}`)
  } catch {
    return null
  }
}

/** An address to show: never with a login in it. */
function shownAddress(address: string): string {
  const url = parseAddress(address)
  if (!url || (!url.username && !url.password)) return address
  url.username = ''
  url.password = ''
  return url.toString()
}

type Detail = { label: string; value: string; /** As copied, where that says less. */ copied?: string }

function connectionDetails(account: CalendarAccount, t: ReturnType<typeof useTranslation>['t'], locale: string) {
  // A subscription's address is often its only secret: shown to the one who
  // has it, but not copied into a report for others to read.
  const secret = (address: string) => {
    const host = parseAddress(address)?.host
    return account.subscription && host ? `https://${host}/…` : undefined
  }
  const server = parseAddress(account.server_url)
  const details: Detail[] = [
    { label: t('settings.calendars.accountName'), value: account.name },
    {
      label: t('settings.calendars.service'),
      value: account.google ? 'Google Calendar (CalDAV)' : account.subscription ? 'iCalendar (.ics)' : 'CalDAV',
    },
    {
      label: t('settings.calendars.server'),
      value: shownAddress(account.server_url),
      copied: secret(account.server_url),
    },
  ]
  if (server) {
    details.push({
      label: t('accounts.fields.port'),
      value: server.port || (server.protocol === 'http:' ? '80' : '443'),
    })
  }
  if (account.home) details.push({ label: t('settings.calendars.home'), value: shownAddress(account.home) })
  if (!account.subscription) {
    details.push(
      { label: t('settings.calendars.username'), value: account.username },
      {
        label: t('settings.account.signInMethod'),
        value: account.google ? 'Google (OAuth 2.0)' : t('settings.calendars.password'),
      },
    )
  }
  details.push(
    {
      label: t('settings.calendars.status'),
      value: account.last_error
        ? t('settings.calendars.syncFailed', { error: account.last_error })
        : t(account.last_sync_at ? 'settings.calendars.connected' : 'settings.calendars.notSynced'),
    },
    {
      label: t('settings.calendars.lastSync'),
      value: account.last_sync_at
        ? new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'medium' }).format(
            new Date(account.last_sync_at * 1000),
          )
        : '—',
    },
  )
  for (const calendar of account.calendars) {
    const access = t(calendar.read_only ? 'calendar.readOnly' : 'settings.calendars.readWrite')
    const url = calendar.url ?? ''
    const line = (address: string) => (address ? `${access} · ${address}` : access)
    const hidden = secret(url)
    details.push({ label: calendar.name, value: line(shownAddress(url)), copied: hidden && line(hidden) })
  }
  return details
}

/** Where a calendar account connects and how, to read and to copy; a CalDAV
 * server's address and login can be changed in place. Never a password. */
export function CalendarConnection({ account, editable }: { account: CalendarAccount; editable: boolean }) {
  const { t, i18n } = useTranslation()
  const [editing, setEditing] = useState(false)
  const details = connectionDetails(account, t, i18n.language.replace('_', '-'))

  const copy = async () => {
    try {
      await copyText(details.map(({ label, value, copied }) => `${label}: ${copied ?? value}`).join('\n'))
      showToast(t('common.copied'))
    } catch (error) {
      showToast(errorMessage(error, t('settings.calendars.loadFailed')), 'error')
    }
  }

  if (editing) return <ConnectionForm account={account} onDone={() => setEditing(false)} />
  return (
    <div className="flex flex-col gap-3 px-3.5 py-2.5">
      <dl className="grid grid-cols-[minmax(0,auto)_minmax(0,1fr)] gap-x-4 gap-y-1.5 text-xs">
        {details.map(({ label, value }, index) => (
          <div key={index} className="contents">
            <dt className="text-secondary">{label}</dt>
            <dd className="min-w-0 break-words text-primary select-text">{value}</dd>
          </div>
        ))}
      </dl>
      <div className="flex flex-wrap gap-1.5">
        <Button variant="secondary" size="sm" leftIcon={Copy} onClick={() => void copy()}>
          {t('settings.calendars.copyDetails')}
        </Button>
        {editable && (
          <Button variant="secondary" size="sm" leftIcon={Pencil} onClick={() => setEditing(true)}>
            {t('settings.calendars.editConnection')}
          </Button>
        )}
      </div>
    </div>
  )
}

function ConnectionForm({ account, onDone }: { account: CalendarAccount; onDone: () => void }) {
  const { t } = useTranslation()
  const id = useId()
  const [server, setServer] = useState(shownAddress(account.server_url))
  const [username, setUsername] = useState(account.username)
  const [password, setPassword] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  // The stored password is only ever sent to the server it was given for.
  const elsewhere = parseAddress(server)?.origin !== parseAddress(account.server_url)?.origin
  const canSave = !!server.trim() && !!username.trim() && (!elsewhere || !!password) && !busy

  const save = async () => {
    if (!canSave) return
    setBusy(true)
    setError('')
    try {
      // The one stored, with any login in it, unless changed.
      const address = server === shownAddress(account.server_url) ? account.server_url : server.trim()
      const connection = { server_url: address, username: username.trim(), password }
      if (await updateCalendarConnection(account.id, connection)) onDone()
      else setBusy(false)
    } catch (err) {
      setError(errorMessage(err, t('settings.calendars.addFailed')))
      setBusy(false)
    }
  }

  return (
    <Form
      className="flex flex-col gap-3 px-3.5 py-3"
      onSubmit={(event) => {
        event.preventDefault()
        void save()
      }}
    >
      <TextInput
        autoFocus
        placeholder={t('settings.calendars.serverPlaceholder')}
        aria-label={t('settings.calendars.server')}
        value={server}
        onChange={(event) => setServer(event.target.value)}
        autoCapitalize="off"
        spellCheck={false}
      />
      <TextInput
        placeholder={t('settings.calendars.username')}
        aria-label={t('settings.calendars.username')}
        value={username}
        onChange={(event) => setUsername(event.target.value)}
        autoCapitalize="off"
        spellCheck={false}
      />
      <TextInput
        type="password"
        autoComplete="off"
        placeholder={t(elsewhere ? 'settings.calendars.password' : 'settings.calendars.passwordUnchanged')}
        aria-label={t('settings.calendars.password')}
        aria-describedby={elsewhere ? `${id}-hint` : undefined}
        value={password}
        onChange={(event) => setPassword(event.target.value)}
      />
      {elsewhere && (
        <p id={`${id}-hint`} className="text-[0.6875rem] text-secondary">
          {t('settings.calendars.passwordForNewServer')}
        </p>
      )}
      <PlainHttpWarning server={server} mailPassword={false} />
      {error && (
        <p role="alert" className="text-xs text-rose-500 select-text">
          {error}
        </p>
      )}
      <div className="flex justify-end gap-2">
        <Button variant="secondary" size="sm" disabled={busy} onClick={onDone}>
          {t('buttons.cancel')}
        </Button>
        <Button type="submit" size="sm" disabled={!canSave}>
          {t(busy ? 'settings.calendars.connecting' : 'buttons.save')}
        </Button>
      </div>
    </Form>
  )
}
