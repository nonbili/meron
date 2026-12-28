import { useEffect, useRef, useState, type ReactNode } from 'react'
import { ArrowUpRight, Check, LogIn, LogOut, Pencil, Plus } from 'lucide-react'
import { invoke } from '../../lib/bridge'
import { t, useTranslation } from '../../lib/i18n'
import { openExternal } from '../../lib/native'
import { confirmAction } from '../../states/ui'
import { saveOpenDrafts } from '../../states/openDrafts'
import { openProfile } from '../../lib/profileStorage'
import { loadProfiles, profiles$, type ProfileEntry, type ProfileList } from '../../states/profiles'
import { useValue } from '@legendapp/state/react'
import { Button } from '../button/Button'
import { TextInput } from '../field/Field'
import { Form } from '../field/Form'
import { SettingRow, SettingsGroup } from './AccountSettingsRows'

// Settings' Profiles page, the desktop app's as Android's Profiles section:
// this computer's mail, and the Meron servers the user signed in to, each
// opened in the window in turn (the window loads again on it). Most users
// never add a server, so this page is all of it until they do.

export const MERON_SERVER_DOCS_URL = 'https://meron.im/docs/meron-server'

export type { ProfileEntry, ProfileList }
type ServerInfo = {
  url: string
  name?: string
  sign_in: string
  mailbox_hosts: string
}

/** What the add/sign-in form is at: the address, then the account there. */
type Editor =
  | { step: 'address'; url: string; into?: ProfileEntry }
  | {
      step: 'account'
      info: ServerInfo
      user: string
      password: string
      name: string
      into?: ProfileEntry
    }
  | {
      step: 'edit'
      profile: ProfileEntry
      url: string
      user: string
      password: string
      name: string
      /** Its server signs users in through the browser: no user or password
       *  to give here. */
      browser?: boolean
    }

/** How a server says its users sign in through the browser, at a provider of
 *  its own. */
const BROWSER_SIGN_IN = 'oidc'

/** The address as Go keeps it (normalizeServerURL), to tell a new one:
 *  both sides read alike, the browser dropping a default port (:443) that
 *  Go keeps. */
export function sameServerAddress(typed: string, kept: string) {
  const read = (raw: string) => {
    let value = raw.trim().replace(/\/+$/, '')
    if (!value.includes('://')) value = `https://${value}`
    try {
      const u = new URL(value)
      return `${u.protocol}//${u.host}${u.pathname.replace(/\/+$/, '')}`
    } catch {
      return null
    }
  }
  if (typed.trim() === kept) return true
  const address = read(typed)
  return address !== null && address === read(kept)
}

/** Signing in again is needed: signed out, or at another address or as
 *  another user. Otherwise a password left empty only renames. */
export function editNeedsPassword(form: Extract<Editor, { step: 'edit' }>) {
  return (
    form.profile.signed_out ||
    !sameServerAddress(form.url, form.profile.url) ||
    form.user.trim() !== form.profile.signed_in_as
  )
}

/**
 * Runs a profile command that may close the open profile's message and
 * composer windows: with any open, Go answers windows_open, and the user
 * says so first. Null when they didn't.
 */
export async function closingWindows<T>(command: string, payload: Record<string, unknown>, confirmLabel: string) {
  const answer = await invoke<T | { windows_open: true }>(command, payload)
  if (!answer || !(answer as { windows_open?: boolean }).windows_open) return answer as T
  const sure = await confirmAction({
    message: t('profiles.switchClosesWindows'),
    confirmLabel,
    tone: 'danger',
  })
  return sure ? invoke<T>(command, { ...payload, force: true }) : null
}

/** How long the drafts have to save before the page loads again. */
const SAVE_MS = 15_000

/**
 * Saves what is typed and not saved yet (a quick reply waiting out its
 * autosave, a composer tab) before the page loads again on another profile,
 * or this one on a new sign-in. False when the user, told some couldn't be
 * saved, would rather stay.
 */
export async function draftsSaved() {
  const saved = await Promise.race([
    saveOpenDrafts().catch(() => false),
    new Promise<boolean>((resolve) => setTimeout(() => resolve(false), SAVE_MS)),
  ])
  if (saved) return true
  return confirmAction({
    message: t('profiles.switchUnsavedDrafts'),
    confirmLabel: t('profiles.switch'),
    tone: 'danger',
  })
}

/** Opens the app on id: the window loads again on it, its drafts saved
 *  first. Null when the user stayed. */
export async function switchProfile(id: string) {
  if (!(await draftsSaved())) return null
  return closingWindows('profile.switch', { id }, t('profiles.switch'))
}

/** Whether the password and mail would cross the network unencrypted to
 *  the server at url: http://, but not on this computer. */
export function readableOnTheWay(url: string) {
  try {
    const { protocol, hostname } = new URL(url)
    if (protocol !== 'http:') return false
    return !(hostname === 'localhost' || hostname === '[::1]' || /^127(\.\d{1,3}){3}$/.test(hostname))
  } catch {
    return false
  }
}

const rowButton =
  'flex h-7 w-7 items-center justify-center rounded-lg text-secondary transition-colors hover:bg-active hover:text-primary cursor-pointer disabled:opacity-50'

export function ProfilesSettingsPanel() {
  const { t } = useTranslation()
  // Shared with the side navigation's switcher, which follows what changes here.
  const list = useValue(profiles$)
  const setList = (next: ProfileList) => profiles$.set(next)
  const [editor, setEditor] = useState<Editor | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  // A sign-in in the browser under way: this page waits for it, and ends it
  // when the user cancels or leaves.
  const [waiting, setWaiting] = useState(false)
  const inBrowser = useRef(false)

  const cancelBrowser = () => {
    if (!inBrowser.current) return
    inBrowser.current = false
    void invoke('profile.cancelSignIn', {}).catch(() => {})
  }
  useEffect(() => cancelBrowser, [])

  /** Signs in with profile.addServer, in the browser where the server has
   *  users sign in there. Null when the user gave it up. */
  const addServer = async (payload: Record<string, unknown>, browser: boolean) => {
    inBrowser.current = browser
    setWaiting(browser)
    try {
      const added = await closingWindows<{ id: string; label: string }>(
        'profile.addServer',
        payload,
        t('profiles.signIn'),
      )
      return browser && !inBrowser.current ? null : added
    } catch (err) {
      if (browser && !inBrowser.current) return null
      throw err
    } finally {
      inBrowser.current = false
      setWaiting(false)
    }
  }

  const openEdit = (profile: ProfileEntry) => {
    setEditor({
      step: 'edit',
      profile,
      url: profile.url,
      user: profile.signed_in_as,
      password: '',
      name: profile.name,
    })
    // Unanswered, it is edited as one with passwords.
    void invoke<ServerInfo>('profile.serverInfo', { url: profile.url })
      .then((info) => {
        if (info.sign_in !== BROWSER_SIGN_IN) return
        setEditor((open) =>
          open?.step === 'edit' && open.profile.id === profile.id ? { ...open, browser: true } : open,
        )
      })
      .catch(() => {})
  }

  useEffect(() => {
    void loadProfiles().catch((err) => setError(String(err)))
  }, [])

  const run = async (work: () => Promise<void>) => {
    setBusy(true)
    setError('')
    try {
      await work()
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  // The window loads again on the profile: nothing more to do here.
  const open = (id: string) =>
    run(async () => {
      await switchProfile(id)
    })

  const signOut = async (profile: ProfileEntry) => {
    const sure = await confirmAction({
      message: t('profiles.signOutConfirm', { server: profile.label }),
      confirmLabel: t('profiles.signOut'),
      tone: 'danger',
    })
    if (!sure) return
    // The open one's page loads again, on this device's mail.
    if (profile.id === openProfile() && !(await draftsSaved())) return
    await run(async () => {
      const left = await closingWindows<ProfileList>('profile.remove', { id: profile.id }, t('profiles.signOut'))
      if (!left) return
      setList(left)
      // Its form, open below, would sign in to a profile no longer there.
      setEditor((open) =>
        open && (open.step === 'edit' ? open.profile.id : open.into?.id) === profile.id ? null : open,
      )
    })
  }

  const lookUp = (url: string, into?: ProfileEntry) =>
    run(async () => {
      const info = await invoke<ServerInfo>('profile.serverInfo', { url })
      setEditor({
        step: 'account',
        info,
        user: into?.signed_in_as ?? '',
        password: '',
        name: into?.name ?? '',
        into,
      })
    })

  const signIn = async (form: Extract<Editor, { step: 'account' }>) => {
    const plain = readableOnTheWay(form.info.url)
    if (
      plain &&
      !(await confirmAction({
        message: t('profiles.plainHttp'),
        confirmLabel: t('profiles.signIn'),
        tone: 'danger',
      }))
    ) {
      return
    }
    // On a server's profile, signing in to it again (its server and user,
    // as the server names them) loads its page again on the new sign-in.
    const open = openProfile()
    if (open !== null && open !== 'local' && !(await draftsSaved())) return
    await run(async () => {
      const added = await addServer(
        {
          url: form.info.url,
          user: form.user,
          password: form.password,
          name: form.name,
          into: form.into?.id ?? '',
          plain_http: plain,
        },
        form.info.sign_in === BROWSER_SIGN_IN,
      )
      if (!added) return
      setEditor(null)
      await loadProfiles()
      // A new server is opened, as it was added to be; the open one signed
      // in to again opens by itself.
      if (list?.active !== added.id) await switchProfile(added.id)
    })
  }

  // As Android's: the name, or signing in again, at another address or as
  // another user too. Another user is a profile of its own (Go keeps one
  // user's drafts from another's), the one edited left as it was.
  const saveEdit = async (form: Extract<Editor, { step: 'edit' }>) => {
    if (!form.password && !editNeedsPassword(form)) {
      await run(async () => {
        setList(
          await invoke<ProfileList>('profile.rename', {
            id: form.profile.id,
            name: form.name,
          }),
        )
        setEditor(null)
      })
      return
    }
    const plain = readableOnTheWay(form.url.trim())
    if (
      plain &&
      !(await confirmAction({
        message: t('profiles.plainHttp'),
        confirmLabel: t('profiles.signIn'),
        tone: 'danger',
      }))
    ) {
      return
    }
    const wasOpen = list?.active === form.profile.id
    // The open one loads again, on the new sign-in.
    if (form.profile.id === openProfile() && !(await draftsSaved())) return
    await run(async () => {
      const added = await addServer(
        {
          url: form.url.trim(),
          user: form.user.trim(),
          password: form.password,
          name: form.name,
          into: form.profile.id,
          plain_http: plain,
        },
        !!form.browser,
      )
      if (!added) return
      setEditor(null)
      const next = await loadProfiles()
      // What was open opens on the new sign-in (Go reopens it itself when it
      // kept its id), and what was signed out opens, signed in to again.
      if (next.active !== added.id && (wasOpen || form.profile.signed_out)) await switchProfile(added.id)
    })
  }

  if (!list) {
    return error ? <ErrorNote message={error} /> : <p className="text-xs text-secondary">{t('common.loading')}</p>
  }

  return (
    <div className="flex flex-col gap-4">
      <h2 className="text-base font-bold leading-tight tracking-tight">{t('profiles.title')}</h2>
      {error && <ErrorNote message={error} />}

      <SettingsGroup title={t('profiles.title')}>
        <ProfileRow
          title={t('profiles.local')}
          hint={t('profiles.localHint')}
          active={list.active === 'local'}
          busy={busy}
          onOpen={() => void open('local')}
        />
        {list.profiles.map((profile) => (
          <ProfileRow
            key={profile.id}
            title={profile.label}
            hint={
              profile.signed_out
                ? t('profiles.signedOutLabel')
                : t('profiles.signedInAs', { name: profile.signed_in_as })
            }
            active={list.active === profile.id}
            busy={busy}
            onOpen={profile.signed_out ? undefined : () => void open(profile.id)}
          >
            {profile.signed_out && (
              <button
                type="button"
                className={rowButton}
                aria-label={t('profiles.signIn')}
                title={t('profiles.signIn')}
                disabled={busy}
                onClick={() => void lookUp(profile.url, profile)}
              >
                <LogIn size={14} />
              </button>
            )}
            <button
              type="button"
              className={rowButton}
              aria-label={t('profiles.edit')}
              title={t('profiles.edit')}
              disabled={busy}
              onClick={() => openEdit(profile)}
            >
              <Pencil size={14} />
            </button>
            <button
              type="button"
              className={rowButton}
              aria-label={t('profiles.signOut')}
              title={t('profiles.signOut')}
              disabled={busy}
              onClick={() => void signOut(profile)}
            >
              <LogOut size={14} />
            </button>
          </ProfileRow>
        ))}
      </SettingsGroup>

      {editor ? (
        <SettingsGroup
          title={
            editor.step === 'edit'
              ? `${t('profiles.edit')} · ${editor.profile.label}`
              : editor.into
                ? editor.into.label
                : t('profiles.addServer')
          }
        >
          <ServerForm
            editor={editor}
            busy={busy}
            waiting={waiting}
            onChange={setEditor}
            onLookUp={(url) => void lookUp(url, editor.step === 'edit' ? undefined : editor.into)}
            onSignIn={(form) => void signIn(form)}
            onSaveEdit={(form) => void saveEdit(form)}
            onCancel={() => {
              cancelBrowser()
              setEditor(null)
            }}
          />
        </SettingsGroup>
      ) : (
        <div className="flex flex-col items-start gap-3 px-1">
          <p className="text-xs text-secondary">
            {t('profiles.intro')} {/* Opens meron.im in the browser: the arrow says it leaves the app. */}
            <button
              type="button"
              className="inline-flex items-center gap-0.5 font-semibold text-accent hover:underline cursor-pointer"
              title={MERON_SERVER_DOCS_URL}
              onClick={() => openExternal(MERON_SERVER_DOCS_URL)}
            >
              {t('profiles.learnMore')}
              <ArrowUpRight size={12} aria-hidden />
            </button>
          </p>
          <Button size="sm" leftIcon={Plus} onClick={() => setEditor({ step: 'address', url: '' })}>
            {t('profiles.addServer')}
          </Button>
        </div>
      )}
    </div>
  )
}

function ProfileRow({
  title,
  hint,
  active,
  busy,
  onOpen,
  children,
}: {
  title: string
  hint: string
  active: boolean
  busy: boolean
  onOpen?: () => void
  children?: ReactNode
}) {
  const { t } = useTranslation()
  return (
    <SettingRow
      title={title}
      control={
        <div className="flex items-center gap-1">
          <span className="mr-1 max-w-56 truncate text-[0.6875rem] text-secondary">{hint}</span>
          {active ? (
            <span className="flex h-7 items-center gap-1 px-2 text-xs font-semibold text-accent">
              <Check size={13} />
            </span>
          ) : (
            onOpen && (
              <Button size="sm" variant="secondary" disabled={busy} onClick={onOpen}>
                {t('profiles.open')}
              </Button>
            )
          )}
          {children}
        </div>
      }
    />
  )
}

function ServerForm({
  editor,
  busy,
  waiting,
  onChange,
  onLookUp,
  onSignIn,
  onSaveEdit,
  onCancel,
}: {
  editor: Editor
  busy: boolean
  /** For the user to finish signing in in the browser. */
  waiting: boolean
  onChange: (editor: Editor) => void
  onLookUp: (url: string) => void
  onSignIn: (form: Extract<Editor, { step: 'account' }>) => void
  onSaveEdit: (form: Extract<Editor, { step: 'edit' }>) => void
  onCancel: () => void
}) {
  const { t } = useTranslation()
  const actions = (submit: string) => (
    <div className="flex justify-end gap-2">
      {/* A sign-in under way can't be called back, but one in the browser:
          it ends as it ends. */}
      <Button type="button" size="sm" variant="secondary" disabled={busy && !waiting} onClick={onCancel}>
        {t('buttons.cancel')}
      </Button>
      <Button type="submit" size="sm" disabled={busy}>
        {submit}
      </Button>
    </div>
  )
  const browserNote = (
    <p role="status" className="text-xs text-secondary">
      {waiting ? t('profiles.browserWaiting') : t('profiles.browserSignIn')}
    </p>
  )
  if (editor.step === 'address') {
    return (
      <Form
        className="flex flex-col gap-3 px-3.5 py-3"
        onSubmit={(event) => {
          event.preventDefault()
          onLookUp(editor.url)
        }}
      >
        <TextInput
          required
          autoFocus
          // Not type="url": an address without https:// is one too.
          inputMode="url"
          spellCheck={false}
          aria-label={t('profiles.serverAddress')}
          placeholder="https://mail.example.com"
          value={editor.url}
          onChange={(event) => onChange({ ...editor, url: event.target.value })}
        />
        {actions(t('profiles.continue'))}
      </Form>
    )
  }
  if (editor.step === 'edit') {
    const needsPassword = editNeedsPassword(editor)
    // Where the server isn't asked, an address in the name says email.
    const byEmail = editor.user.includes('@')
    const field = (label: string, input: ReactNode, hint?: string) => (
      <div className="flex flex-col gap-1">
        <label className="flex flex-col gap-1">
          <span className="text-[0.6875rem] font-semibold text-secondary">{label}</span>
          {input}
        </label>
        {hint && <span className="text-[0.6875rem] text-secondary">{hint}</span>}
      </div>
    )
    return (
      <Form
        className="flex flex-col gap-3 px-3.5 py-3"
        onSubmit={(event) => {
          event.preventDefault()
          onSaveEdit(editor)
        }}
      >
        {field(
          t('profiles.name'),
          <TextInput
            autoFocus
            maxLength={80}
            placeholder={editor.profile.server_name || editor.profile.url}
            value={editor.name}
            onChange={(event) => onChange({ ...editor, name: event.target.value })}
          />,
        )}
        {field(
          t('profiles.serverAddress'),
          <TextInput
            required
            inputMode="url"
            spellCheck={false}
            value={editor.url}
            onChange={(event) => onChange({ ...editor, url: event.target.value })}
          />,
        )}
        {readableOnTheWay(editor.url.trim()) && <p className="text-xs text-rose-500">{t('profiles.plainHttp')}</p>}
        {editor.browser && browserNote}
        {!editor.browser &&
          field(
            byEmail ? t('profiles.email') : t('profiles.userName'),
            <TextInput
              required
              autoComplete="username"
              spellCheck={false}
              value={editor.user}
              onChange={(event) => onChange({ ...editor, user: event.target.value })}
            />,
          )}
        {!editor.browser &&
          field(
            t('profiles.password'),
            <TextInput
              required={needsPassword}
              type="password"
              autoComplete="current-password"
              value={editor.password}
              onChange={(event) => onChange({ ...editor, password: event.target.value })}
            />,
            needsPassword ? t('profiles.passwordAgain') : t('profiles.passwordKeep'),
          )}
        {actions(editor.password || (editor.browser && needsPassword) ? t('profiles.signIn') : t('buttons.save'))}
      </Form>
    )
  }
  const withUserName = editor.info.sign_in === 'local'
  const browser = editor.info.sign_in === BROWSER_SIGN_IN
  return (
    <Form
      className="flex flex-col gap-3 px-3.5 py-3"
      onSubmit={(event) => {
        event.preventDefault()
        onSignIn(editor)
      }}
    >
      <p className="text-xs text-secondary">
        {editor.info.name ? `${editor.info.name} · ${editor.info.url}` : editor.info.url}
      </p>
      {readableOnTheWay(editor.info.url) && <p className="text-xs text-rose-500">{t('profiles.plainHttp')}</p>}
      {browser && browserNote}
      {!browser && (
        <>
          <TextInput
            required
            autoFocus={!editor.into}
            autoComplete="username"
            spellCheck={false}
            aria-label={withUserName ? t('profiles.userName') : t('profiles.email')}
            placeholder={withUserName ? t('profiles.userName') : t('profiles.email')}
            type={withUserName ? 'text' : 'email'}
            value={editor.user}
            onChange={(event) => onChange({ ...editor, user: event.target.value })}
          />
          <TextInput
            required
            autoFocus={!!editor.into}
            type="password"
            autoComplete="current-password"
            aria-label={t('profiles.password')}
            placeholder={t('profiles.password')}
            value={editor.password}
            onChange={(event) => onChange({ ...editor, password: event.target.value })}
          />
        </>
      )}
      {!editor.into && (
        <TextInput
          maxLength={80}
          aria-label={t('profiles.name')}
          placeholder={t('profiles.name')}
          value={editor.name}
          onChange={(event) => onChange({ ...editor, name: event.target.value })}
        />
      )}
      {actions(t('profiles.signIn'))}
    </Form>
  )
}

function ErrorNote({ message }: { message: string }) {
  return (
    <p role="alert" className="rounded-xl bg-rose-500/10 px-3.5 py-2 text-xs text-rose-500">
      {message}
    </p>
  )
}
