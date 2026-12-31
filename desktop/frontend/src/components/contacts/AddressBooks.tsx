import { useEffect, useId, useRef, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { BookUser, Download, HardDrive, KeyRound, Plus, RefreshCw, Search, Trash2, Upload } from 'lucide-react'
import { invoke } from '../../lib/bridge'
import { errorMessage } from '../../lib/errors'
import { isGoogleMailbox } from '../../lib/googleMailbox'
import { useTranslation } from '../../lib/i18n'
import { accounts$, accountsLocked } from '../../states/accounts'
import { sameDavAccount, useOnlineAccounts } from '../../states/onlineAccounts'
import { sync$ } from '../../states/sync'
import { confirmAction, showToast, ui$ } from '../../states/ui'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { SelectInput, TextInput } from '../field/Field'
import { Switch } from '../dialog/AccountSettingsRows'
import { OnlineAccountPicker } from '../dialog/OnlineAccountPicker'
import { PlainHttpWarning } from '../field/PlainHttpWarning'
import { Form } from '../field/Form'

type Account = {
  id: string
  username: string
  server: string
  google?: boolean
  /** The address book on this device: no server, nothing to sync. */
  local?: boolean
  books: { id: string; name: string; enabled: boolean; skipped?: number; count?: number }[]
}

type Form = {
  server: string
  email: string
  discovered: boolean
  /** The desktop's account these are from, whose password a blank one stands for. */
  onlineAccountId?: string
}

const sameLogin = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase()

// Address books synced over CardDAV (or Google Contacts), set up like synced
// calendars: pick a mail account and let discovery find its server.
export function AddressBooks({ onChange }: { onChange: () => void }) {
  const { t: translate } = useTranslation()
  const t = (key: string) => translate(`contacts.addressBooks${key}`, { defaultValue: labels[key] })
  const [listed, setAccounts] = useState<Account[]>([])
  const local = listed.find((account) => account.local)
  const accounts = listed.filter((account) => !account.local)
  const [busy, setBusy] = useState(false)
  const [waitingForGoogle, setWaitingForGoogle] = useState(false)
  // Bumped to abandon a running step (a Google sign-in left in the browser):
  // its late answer still reloads the list but no longer holds the panel.
  const attempt = useRef(0)
  const [error, setError] = useState('')
  const [form, setForm] = useState<Form | null>(null)
  const [mailboxId, setMailboxId] = useState('')
  const googleConfigured = !!useValue(ui$.system)?.gmail_oauth_configured
  // A shared demo's address books stay as they are.
  const accountsKept = useValue(accountsLocked)
  const activeMailboxId = useValue(ui$.selectedAccount)
  // Mail accounts that could have an address book and do not have one here yet.
  const mailboxes = useValue(accounts$).filter(
    (account) =>
      account.email &&
      account.auth_type !== 'rss' &&
      account.auth_type !== 'local' &&
      (!isGoogleMailbox(account) || googleConfigured) &&
      !accounts.some((book) => sameLogin(book.username, account.email)),
  )
  const mailbox = mailboxes.find((account) => account.id === (mailboxId || activeMailboxId)) ?? mailboxes[0]

  const onlineAccounts = useOnlineAccounts().filter(
    ({ contacts }) =>
      contacts && !accounts.some((account) => sameDavAccount(contacts, account.server, account.username)),
  )

  const contactsRevision = useValue(sync$.contactsRevision)
  const reload = async () => setAccounts((await invoke<{ accounts: Account[] }>('carddav.accounts')).accounts)
  useEffect(() => {
    void reload().catch((err) => setError(String(err)))
  }, [contactsRevision])

  async function run(work: () => Promise<unknown>) {
    if (busy) return false
    const current = ++attempt.current
    const live = () => attempt.current === current
    setBusy(true)
    setError('')
    let ok = true
    try {
      await work()
    } catch (err) {
      ok = false
      if (live()) setError(errorMessage(err, t('Failed')))
    } finally {
      onChange()
      try {
        await reload()
      } catch (err) {
        if (live()) setError(String(err))
      }
      if (live()) {
        setBusy(false)
        setWaitingForGoogle(false)
      }
    }
    return ok && live()
  }

  /** Stop waiting for the running step; whatever it returns later is ignored. */
  function abandon() {
    attempt.current++
    setBusy(false)
    setWaitingForGoogle(false)
  }

  function connectGoogle(options: { account?: Account; email?: string } = {}) {
    void run(async () => {
      setWaitingForGoogle(true)
      const res = await invoke<{ sync_error?: string }>('carddav.connectGoogle', {
        account_id: options.account?.id,
        login_hint: options.account?.username ?? options.email,
      })
      if (res.sync_error) throw new Error(res.sync_error)
    })
  }

  function find() {
    if (!mailbox) return
    if (isGoogleMailbox(mailbox)) {
      connectGoogle({ email: mailbox.email })
      return
    }
    void run(async () => {
      let server: string | null = null
      try {
        server = (await invoke<{ server_url: string | null }>('carddav.discoverServer', { email: mailbox.email }))
          .server_url
      } catch {
        // Fall through to entering the server by hand.
      }
      setForm({ server: server ?? '', email: mailbox.email, discovered: !!server })
    })
  }

  async function remove(account: Account) {
    const confirmed = await confirmAction({
      title: t('Disconnect'),
      message: translate('contacts.addressBooksDisconnectConfirm', {
        name: account.username,
        defaultValue: 'Stop syncing {name}? Its contacts are removed from this device; the server keeps them.',
      }),
      confirmLabel: t('Disconnect'),
      tone: 'danger',
    })
    if (confirmed) void run(() => invoke('carddav.remove', { account_id: account.id }))
  }

  return (
    <div className="min-h-0 flex-1 stack-y-5 overflow-y-auto p-3">
      {local && <LocalBookCard count={local.books[0]?.count ?? 0} locked={busy} t={t} onRun={run} />}
      <p className="px-1 text-xs leading-relaxed text-secondary">{t('Description')}</p>
      {waitingForGoogle && (
        <div className="flex items-center gap-2 rounded-xl border border-border/60 bg-raised/80 px-3 py-2">
          <p role="status" className="min-w-0 flex-1 text-xs text-secondary">
            {translate('accounts.oauth.waitingForSignIn', { provider: 'Google' })}
          </p>
          <Button variant="secondary" size="sm" onClick={abandon}>
            {translate('buttons.cancel')}
          </Button>
        </div>
      )}
      {error && (
        <p role="alert" className="break-words px-1 text-xs text-rose-500 select-text">
          {error}
        </p>
      )}
      {accounts.length > 0 && (
        <div className="flex flex-col gap-2">
          {accounts.map((account) => (
            <AccountCard
              key={account.id}
              account={account}
              locked={busy}
              t={t}
              translate={translate}
              onRun={run}
              onReconnect={
                account.google && googleConfigured && !accountsKept ? () => connectGoogle({ account }) : undefined
              }
              onRemove={accountsKept ? undefined : () => void remove(account)}
            />
          ))}
        </div>
      )}
      {!accountsKept && !form && (
        <OnlineAccountPicker
          accounts={onlineAccounts}
          disabled={busy}
          onPick={({ id, contacts }) =>
            contacts &&
            setForm({ server: contacts.server, email: contacts.username, discovered: true, onlineAccountId: id })
          }
        />
      )}
      {!accountsKept && (
        <section>
          <h3 className="mb-2 px-1 text-[0.75rem] font-semibold text-secondary">{t('Add')}</h3>
          <div className="flex flex-col gap-3 rounded-2xl border border-border/60 bg-raised/80 p-3.5 shadow-sm shadow-black/[0.03] dark:shadow-black/30">
            {form ? (
              <ServerForm
                key={`${form.email}:${form.server}`}
                initial={form}
                disabled={busy}
                t={t}
                // While connecting, stop and keep the form to fix it; then close.
                onCancel={() => (busy ? abandon() : setForm(null))}
                onSubmit={(input) =>
                  run(async () => {
                    const result = await invoke<{ account_id: string }>('carddav.add', input)
                    await invoke('carddav.sync', { account_id: result.account_id })
                  }).then((ok) => ok && setForm(null))
                }
              />
            ) : (
              <>
                {mailbox ? (
                  <Form
                    className="flex flex-col gap-2"
                    onSubmit={(event) => {
                      event.preventDefault()
                      find()
                    }}
                  >
                    <SelectInput
                      fieldSize="md"
                      aria-label={t('Mailbox')}
                      value={mailbox.id}
                      disabled={busy}
                      onChange={(event) => setMailboxId(event.target.value)}
                    >
                      {mailboxes.map((account) => (
                        <option key={account.id} value={account.id}>
                          {account.email}
                        </option>
                      ))}
                    </SelectInput>
                    <Button type="submit" leftIcon={Search} disabled={busy}>
                      {busy ? translate('settings.calendars.connecting') : t('Find')}
                    </Button>
                  </Form>
                ) : (
                  <p className="text-xs text-secondary">{t('NoMailbox')}</p>
                )}
                <div className="border-t border-border/40 pt-3">
                  <Button
                    variant="ghost"
                    size="sm"
                    leftIcon={Plus}
                    disabled={busy}
                    onClick={() => setForm({ server: '', email: '', discovered: false })}
                  >
                    {t('Manual')}
                  </Button>
                </div>
              </>
            )}
          </div>
        </section>
      )}
    </div>
  )
}

function ServerForm({
  initial,
  disabled,
  t,
  onCancel,
  onSubmit,
}: {
  initial: Form
  disabled: boolean
  t: (key: string) => string
  onCancel: () => void
  onSubmit: (input: {
    server_url: string
    username: string
    password: string
    mail_account_id?: string
    online_account_id?: string
  }) => void
}) {
  const { t: translate } = useTranslation()
  const [server, setServer] = useState(initial.server)
  const [username, setUsername] = useState(initial.email)
  const [password, setPassword] = useState('')
  const login = username.trim()
  // A mail account on the same login usually opens the address book too, so
  // its password (which stays in the core) can stand in for a blank one. Not
  // in a form from the desktop's account: edited, it needs one typed.
  const mailAccount = useValue(accounts$).find(
    (account) =>
      !!login &&
      !initial.onlineAccountId &&
      account.auth_type === 'password' &&
      !account.needs_reconnect &&
      sameLogin(account.username || account.email, login),
  )
  // Only for the server and login it is for: the bridge sends it nowhere else.
  const onlineAccountId =
    server.trim() === initial.server && login === initial.email ? initial.onlineAccountId : undefined
  const canSubmit = !!server.trim() && !!login && (!!password || !!onlineAccountId || !!mailAccount) && !disabled

  return (
    <Form
      className="flex flex-col gap-2.5"
      onSubmit={(event) => {
        event.preventDefault()
        if (!canSubmit) return
        onSubmit({
          server_url: server.trim(),
          username: login,
          password,
          mail_account_id: password ? undefined : mailAccount?.id,
          ...(!password && onlineAccountId ? { online_account_id: onlineAccountId } : {}),
        })
      }}
    >
      {initial.email && !initial.onlineAccountId && (
        <p role="status" className="text-xs text-secondary">
          {initial.discovered ? t('Found') : t('NotFound')}
        </p>
      )}
      <TextInput
        fieldSize="md"
        autoFocus={!initial.discovered}
        placeholder={translate('settings.calendars.serverPlaceholder')}
        aria-label={t('Server')}
        value={server}
        onChange={(event) => setServer(event.target.value)}
        autoCapitalize="off"
        spellCheck={false}
      />
      <TextInput
        fieldSize="md"
        placeholder={translate('settings.calendars.username')}
        aria-label={translate('settings.calendars.username')}
        value={username}
        onChange={(event) => setUsername(event.target.value)}
        autoComplete="username"
        autoCapitalize="off"
        spellCheck={false}
      />
      <TextInput
        fieldSize="md"
        type="password"
        autoFocus={initial.discovered && !onlineAccountId && !mailAccount}
        placeholder={translate(
          onlineAccountId
            ? 'accounts.online.password'
            : mailAccount
              ? 'settings.calendars.passwordFromMail'
              : 'settings.calendars.password',
        )}
        aria-label={translate('settings.calendars.password')}
        value={password}
        onChange={(event) => setPassword(event.target.value)}
        autoComplete="current-password"
      />
      <PlainHttpWarning server={server} mailPassword={!password && !!mailAccount} />
      <p className="text-[0.6875rem] text-secondary">
        {translate(onlineAccountId ? 'accounts.online.passwordHint' : 'settings.calendars.passwordHint')}
      </p>
      <div className="flex justify-end gap-2">
        <Button variant="secondary" size="sm" onClick={onCancel}>
          {translate('buttons.cancel')}
        </Button>
        <Button type="submit" size="sm" disabled={!canSubmit}>
          {disabled ? translate('settings.calendars.connecting') : t('Connect')}
        </Button>
      </div>
    </Form>
  )
}

/** The address book on this device: what it holds, and vCard import and export. */
function LocalBookCard({
  count,
  locked,
  t,
  onRun,
}: {
  count: number
  locked: boolean
  t: (key: string) => string
  onRun: (work: () => Promise<unknown>) => Promise<boolean>
}) {
  const { t: translate } = useTranslation()
  const id = useId()
  return (
    <section
      aria-labelledby={`${id}-name`}
      className="overflow-hidden rounded-2xl border border-border/60 bg-raised/80 shadow-sm shadow-black/[0.03] dark:shadow-black/30"
    >
      <div className="flex items-center gap-3 px-3.5 py-2.5">
        <span aria-hidden className="grid size-8 shrink-0 place-items-center rounded-full bg-accent/10 text-accent">
          <HardDrive size={16} />
        </span>
        <span className="flex min-w-0 flex-1 flex-col">
          <span id={`${id}-name`} className="truncate text-xs font-semibold text-primary">
            {translate('contacts.localBook', { defaultValue: 'Local address book' })}
          </span>
          <span className="truncate text-[0.6875rem] text-secondary">
            {translate('contacts.localBookCount', {
              count,
              defaultValue: '{count, plural, one {{count} contact} other {{count} contacts}}',
            })}
          </span>
        </span>
      </div>
      <p className="border-t border-border/40 px-3.5 py-2 text-xs leading-relaxed text-secondary">
        {t('LocalDescription')}
      </p>
      <div className="flex flex-wrap items-center gap-1.5 border-t border-border/40 bg-hover/40 px-3.5 py-2">
        <Button
          variant="secondary"
          size="sm"
          leftIcon={Upload}
          disabled={locked}
          onClick={() =>
            void onRun(async () => {
              const result = await invoke<{
                cancelled?: boolean
                imported?: number
                skipped?: number
                unreadable?: number
              }>('contacts.importVcf')
              if (result.cancelled) return
              const imported = result.imported ?? 0
              const skipped = result.skipped ?? 0
              const unreadable = result.unreadable ?? 0
              // Whatever was left out is said, so a partial import doesn't
              // pass for a whole one.
              const parts = [
                translate('contacts.addressBooksImported', {
                  count: imported,
                  defaultValue: '{count, plural, one {Imported {count} contact.} other {Imported {count} contacts.}}',
                }),
                skipped > 0 &&
                  translate('contacts.addressBooksImportSkipped', {
                    count: skipped,
                    defaultValue: 'Skipped, already saved or without an email address: {count}.',
                  }),
                unreadable > 0 &&
                  translate('contacts.addressBooksImportUnreadable', {
                    count: unreadable,
                    defaultValue: 'Could not be read: {count}.',
                  }),
              ]
              showToast(parts.filter(Boolean).join(' '), imported === 0 && unreadable > 0 ? 'error' : 'success')
            })
          }
        >
          {t('Import')}
        </Button>
        <Button
          variant="ghost"
          size="sm"
          leftIcon={Download}
          disabled={locked || count === 0}
          onClick={() =>
            void onRun(async () => {
              const result = await invoke<{ saved: boolean }>('contacts.exportVcf')
              if (result.saved) showToast(t('Exported'), 'success')
            })
          }
        >
          {t('Export')}
        </Button>
      </div>
    </section>
  )
}

function AccountCard({
  account,
  locked,
  t,
  translate,
  onRun,
  onReconnect,
  onRemove,
}: {
  account: Account
  locked: boolean
  t: (key: string) => string
  translate: ReturnType<typeof useTranslation>['t']
  onRun: (work: () => Promise<unknown>) => Promise<boolean>
  onReconnect?: () => void
  onRemove?: () => void
}) {
  const id = useId()

  return (
    <section
      aria-labelledby={`${id}-name`}
      className="overflow-hidden rounded-2xl border border-border/60 bg-raised/80 shadow-sm shadow-black/[0.03] dark:shadow-black/30"
    >
      <div className="flex items-center gap-3 px-3.5 py-2.5">
        <span aria-hidden className="grid size-8 shrink-0 place-items-center rounded-full bg-accent/10 text-accent">
          <BookUser size={16} />
        </span>
        <span className="flex min-w-0 flex-1 flex-col">
          <span id={`${id}-name`} className="truncate text-xs font-semibold text-primary" title={account.username}>
            {account.username}
          </span>
          <span className="truncate text-[0.6875rem] text-secondary" title={account.server}>
            {account.google ? 'Google Contacts' : account.server}
          </span>
        </span>
      </div>
      <div className="border-t border-border/40 px-1.5 py-1.5">
        {account.books.length === 0 && <p className="px-2 py-1.5 text-xs text-secondary">{t('NoBooks')}</p>}
        {account.books.map((book) => (
          <div key={book.id}>
            <div className="flex min-h-9 items-center gap-2 rounded-lg px-2 hover:bg-hover">
              <span
                className={`min-w-0 flex-1 truncate text-xs ${book.enabled ? 'text-primary' : 'text-secondary'}`}
                title={book.name}
              >
                {book.name}
              </span>
              <Switch
                checked={book.enabled}
                label={book.name}
                onChange={() => {
                  if (locked) return
                  const enabled = !book.enabled
                  void onRun(async () => {
                    await invoke('carddav.setBookEnabled', { book_id: book.id, enabled })
                    if (enabled) await invoke('carddav.sync', { account_id: account.id })
                  })
                }}
              />
            </div>
            {!!book.skipped && (
              <p className="px-2 pb-1 text-[0.6875rem] text-secondary">
                {translate('contacts.addressBooksSkipped', {
                  count: book.skipped,
                  defaultValue: '{count} unreadable vCards skipped.',
                })}
              </p>
            )}
          </div>
        ))}
      </div>
      <div className="flex flex-wrap items-center gap-1.5 border-t border-border/40 bg-hover/40 px-3.5 py-2">
        <Button
          variant="secondary"
          size="sm"
          leftIcon={RefreshCw}
          disabled={locked}
          onClick={() => void onRun(() => invoke('carddav.sync', { account_id: account.id }))}
        >
          {translate('settings.calendars.syncNow')}
        </Button>
        {onReconnect && (
          <Button variant="ghost" size="sm" leftIcon={KeyRound} disabled={locked} onClick={onReconnect}>
            {t('ReconnectGoogle')}
          </Button>
        )}
        {onRemove && (
          <IconButton
            icon={Trash2}
            size="sm"
            label={t('Disconnect')}
            className="ms-auto text-rose-600 hover:text-rose-600 dark:text-rose-400"
            disabled={locked}
            onClick={onRemove}
          />
        )}
      </div>
    </section>
  )
}

const labels: Record<string, string> = {
  Description:
    'Sync contacts from a CardDAV server or Google Contacts. Add and edit them from the contacts list; changes are saved to the server.',
  Failed: 'Could not connect the address book.',
  Add: 'Add an address book',
  Mailbox: 'Mail account',
  Find: 'Find address book',
  NoMailbox: 'Add a mail account to find its address book, or enter a server.',
  Manual: 'Enter server',
  Found: 'Found an address book server. Sign in to connect it.',
  NotFound: 'No address book server was found automatically. Enter the server address.',
  NoBooks: 'No address books on this account.',
  Disconnect: 'Disconnect',
  Server: 'CardDAV server URL',
  Connect: 'Connect',
  ReconnectGoogle: 'Reconnect',
  LocalDescription:
    'Contacts saved here stay on this device and are included in backups. Import or export a vCard file to move them to or from another app.',
  Import: 'Import vCard…',
  Export: 'Export vCard…',
  Exported: 'Contacts exported.',
}
