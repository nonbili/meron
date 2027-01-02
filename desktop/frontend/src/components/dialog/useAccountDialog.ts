import type {
  AppPasswordHint,
  CertificateProbe,
  DiscoveredMailSettings,
  DiscoverySignIn,
} from '../../generated/protocol'
import { useEffect, useRef, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { invoke } from '../../lib/bridge'
import { boot } from '../../boot'
import { ui$, type SetupMode } from '../../states/ui'
import { chats$ } from '../../states/chats'
import { accounts$, mailServersFixed, offersFeeds } from '../../states/accounts'
import { discoverCalendarServer } from '../../states/caldav'
import { settings$ } from '../../states/settings'
import { clearSyncErrorFor } from '../../states/connectivity'
import { openMailAccount } from '../../states/kanban'
import type { OnlineAccount } from '../../states/onlineAccounts'
import { nextRssAccountDisplayName } from '../../states/feeds'
import { errorMessage, plainError } from '../../lib/errors'
import { onMeronServer } from '../../lib/gateway'
import { isGoogleMailbox } from '../../lib/googleMailbox'
import { defaultFeedSettings } from './FeedSettingsFields'
import { securityForPort, serverSelectionAfterDiscovery, type MailSecurity } from './accountSecurity'
import {
  certificateProbePayload,
  shouldPromptForCertificate,
  untrustedCertificateProtocol,
  type CertificateProtocol,
  type CertificatePrompt,
} from '../../lib/certificateTrust'

type AddAccountResult = { account?: { id?: string } }

async function offerDiscoveredCalendar(account: { id: string; email: string }) {
  try {
    const server = await discoverCalendarServer(account.email)
    if (
      server &&
      settings$.calendarEnabled.peek() &&
      ui$.selectedAccount.peek() === account.id &&
      !ui$.setupOpen.peek()
    ) {
      ui$.caldavSetup.set({ email: account.email, server })
    }
  } catch {
    // Calendar discovery is best-effort and must not affect the saved mailbox.
  }
}

// All of the account-setup dialog's state and backend flows: provider OAuth
// (begin + poll), IMAP/SMTP autodiscovery, and the final save. Returned to the
// dialog and its mode-specific form sections, which stay presentational.
export function useAccountDialog() {
  const chosenMode = useValue(ui$.setupMode)
  // A server whose mailboxes are on its own mail servers adds them there:
  // the dialog neither guesses nor asks which.
  const fixedHosts = useValue(mailServersFixed)
  // A Meron server from before it kept feeds has none added, and there is no
  // provider to sign in to where its mailboxes are its own.
  const feeds = useValue(offersFeeds)
  const offered: SetupMode = chosenMode === 'rss' && !feeds ? 'gmail' : chosenMode
  const mode: SetupMode = fixedHosts && offered !== 'rss' ? 'custom' : offered
  const system = useValue(ui$.system)
  const reconnectAccountId = useValue(ui$.reconnectAccountId)
  const accounts = useValue(accounts$)
  const reconnectAccount = accounts.find((account) => account.id === reconnectAccountId) ?? null
  // The same dialog serves two jobs on an existing account. A *reconnect* is
  // repairing a missing keychain credential, so the password is the whole point
  // and must be retyped. *Editing* server settings is the ordinary case — the
  // credential is intact, the UI never holds it, and asking for it again to
  // change a port would be busywork the user cannot always satisfy.
  const editing = !!reconnectAccount && reconnectAccount.needs_reconnect !== true
  const reconnectIdFor = (email: string) =>
    reconnectAccount && email.trim().toLowerCase() === reconnectAccount.email.trim().toLowerCase()
      ? reconnectAccount.id
      : undefined
  const gmailConfigured = !!system?.gmail_oauth_configured
  const outlookConfigured = !!system?.outlook_oauth_configured

  // OAuth providers (Gmail, Outlook) share one sign-in flow; these resolve the
  // active provider's command names, labels, and config gate.
  const oauthProvider: 'gmail' | 'outlook' = mode === 'outlook' ? 'outlook' : 'gmail'
  const oauthConfigured = mode === 'outlook' ? outlookConfigured : gmailConfigured
  const oauthLabel = mode === 'outlook' ? 'Microsoft' : 'Google'

  const [form, setForm] = useState({
    email: '',
    display_name: '',
    sender_name: '',
    imap_host: '',
    imap_host_touched: false,
    imap_port: '993',
    imap_port_touched: false,
    imap_security: 'tls' as MailSecurity,
    imap_security_touched: false,
    smtp_host: '',
    smtp_host_touched: false,
    smtp_port: '465',
    smtp_port_touched: false,
    smtp_security: 'tls' as MailSecurity,
    smtp_security_touched: false,
    username: '',
    username_touched: false,
    password: '',
    feed_url: '',
    feedSettings: defaultFeedSettings,
  })
  // A browser sign-in goes on while another form is filled in and saved, so it
  // has its own of these.
  const [formError, setFormError] = useState('')
  const [oauthError, setOAuthError] = useState('')
  const [savingForm, setSavingForm] = useState(false)
  const [savingOAuth, setSavingOAuth] = useState(false)
  const isOAuth = mode === 'gmail' || mode === 'outlook'
  const [discovering, setDiscovering] = useState(false)
  const [discoverNote, setDiscoverNote] = useState('')
  const [appPasswordHint, setAppPasswordHint] = useState<AppPasswordHint | null>(null)
  // Google and Microsoft mostly refuse passwords: their sign-in, offered instead.
  const [signInHint, setSignInHint] = useState<DiscoverySignIn | null>(null)
  const [advancedOpen, setAdvancedOpen] = useState(false)
  // The desktop's account the form was filled in from. Its password stands in
  // for a blank one only while the form still has its servers and login: the
  // bridge sends it nowhere else.
  const [onlineAccount, setOnlineAccount] = useState<OnlineAccount | null>(null)
  const onlineMail = onlineAccount?.mail
  const onlineAccountId =
    mode === 'custom' &&
    !reconnectAccount &&
    onlineMail &&
    form.email === onlineMail.email &&
    form.username === onlineMail.username &&
    form.imap_host === onlineMail.imap_host &&
    Number(form.imap_port) === onlineMail.imap_port &&
    form.imap_security === onlineMail.imap_security &&
    form.smtp_host === onlineMail.smtp_host &&
    Number(form.smtp_port) === onlineMail.smtp_port &&
    form.smtp_security === onlineMail.smtp_security
      ? onlineAccount.id
      : undefined
  // Another address is another mailbox: its password must not go to the
  // servers filled in for this one, which discovery would leave as they are.
  useEffect(() => {
    if (!onlineMail || form.email === onlineMail.email) return
    setOnlineAccount(null)
    setForm((f) => ({
      ...f,
      sender_name: f.sender_name === onlineMail.sender_name ? '' : f.sender_name,
      imap_host: '',
      imap_host_touched: false,
      imap_port: '993',
      imap_port_touched: false,
      imap_security: 'tls',
      imap_security_touched: false,
      smtp_host: '',
      smtp_host_touched: false,
      smtp_port: '465',
      smtp_port_touched: false,
      smtp_security: 'tls',
      smtp_security_touched: false,
      username: '',
      username_touched: false,
      password: '',
    }))
  }, [onlineMail, form.email])
  const [waitingForGoogle, setWaitingForGoogle] = useState(false)
  const [certPrompt, setCertPrompt] = useState<CertificatePrompt | null>(null)
  // Pins accepted during the save in flight. A bridge can refuse on IMAP and
  // then again on submission, and the second prompt must not drop the first.
  const pins = useRef<{ imap?: string; smtp?: string }>({})
  const autoBeginOAuthKeyRef = useRef('')
  const rssAutoNameRef = useRef('')
  const discoveryGenerationRef = useRef(0)
  const formRef = useRef(form)
  formRef.current = form
  const [exchangedTokens, setExchangedTokens] = useState<null | {
    avatar_url: string
    access_token: string
    refresh_token: string
    expires_in: number
  }>(null)

  const selectCreatedAccount = (before: Set<string>, createdId: string | undefined, open: boolean) => {
    const accounts = accounts$.peek()
    const created =
      (createdId ? accounts.find((acc) => acc.id === createdId) : null) ?? accounts.find((acc) => !before.has(acc.id))
    if (!created) return null
    if (open) {
      openMailAccount(created.id)
      ui$.selectedThread.set('')
    }
    return created
  }

  const offerCalendar = (
    before: Set<string>,
    created: ReturnType<typeof selectCreatedAccount>,
    provider: SetupMode,
  ) => {
    if (
      !created ||
      before.has(created.id) ||
      reconnectAccount ||
      provider === 'rss' ||
      // The server's: it has its own calendars.
      onMeronServer() ||
      !settings$.calendarEnabled.peek()
    )
      return
    if (isGoogleMailbox(created)) {
      if (provider === 'gmail' || gmailConfigured) ui$.googleCalendarSetupEmail.set(created.email)
    } else void offerDiscoveredCalendar(created)
  }

  // Closed: a sign-in begun now is cancelled as it answers.
  const mountedRef = useRef(true)
  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
      if ((window as any)._oauthPollInterval) {
        clearInterval((window as any)._oauthPollInterval)
        ;(window as any)._oauthPollInterval = null
        // A server would still add the mailbox the browser signs in to.
        const state = (window as any)._oauthPollState
        if (state && onMeronServer()) void invoke('oauth.cancelRedirect', { state }).catch(() => {})
      }
    }
  }, [])

  useEffect(() => {
    if (!reconnectAccount) return
    const imapPort = reconnectAccount.imap_port || 993
    const imapSecurity: MailSecurity = reconnectAccount.starttls ? 'starttls' : reconnectAccount.tls ? 'tls' : 'none'
    const smtpPort = reconnectAccount.smtp_port || 465
    const smtpSecurity: MailSecurity = reconnectAccount.smtp_starttls
      ? 'starttls'
      : reconnectAccount.smtp_tls === false
        ? 'none'
        : 'tls'
    setForm({
      email: reconnectAccount.email,
      display_name: reconnectAccount.display_name || '',
      sender_name: reconnectAccount.sender_name || '',
      imap_host: reconnectAccount.imap_host || '',
      imap_host_touched: !!reconnectAccount.imap_host,
      imap_port: String(imapPort),
      imap_port_touched: reconnectAccount.imap_port > 0,
      imap_security: imapSecurity,
      imap_security_touched: imapSecurity !== securityForPort(imapPort),
      smtp_host: reconnectAccount.smtp_host || '',
      smtp_host_touched: !!reconnectAccount.smtp_host,
      smtp_port: String(smtpPort),
      smtp_port_touched: reconnectAccount.smtp_port > 0,
      smtp_security: smtpSecurity,
      smtp_security_touched: smtpSecurity !== securityForPort(smtpPort),
      // Not always the address — a server can use a separate login, and
      // resending the account must preserve it.
      username: reconnectAccount.username || reconnectAccount.email,
      username_touched: true,
      password: '',
      feed_url: '',
      feedSettings: defaultFeedSettings,
    })
    setFormError('')
    setOAuthError('')
    setExchangedTokens(null)
    setAppPasswordHint(null)
    setSignInHint(null)
    setDiscoverNote('')
    setAdvancedOpen(reconnectAccount.auth_type === 'password')
  }, [reconnectAccount])

  // Prefill a default name for RSS accounts so creating one is a single click;
  // the feed URL stays optional (feeds can be added from the account afterwards).
  useEffect(() => {
    if (reconnectAccount) return
    if (mode === 'rss') {
      setForm((f) => {
        if (f.display_name) return f
        const display_name = nextRssAccountDisplayName(accounts)
        rssAutoNameRef.current = display_name
        return { ...f, display_name }
      })
      return
    }
    // Leaving the RSS tab: drop the name we filled in, so it doesn't carry over
    // into the mail forms. A name the user typed themselves stays put.
    setForm((f) => (f.display_name && f.display_name === rssAutoNameRef.current ? { ...f, display_name: '' } : f))
    rssAutoNameRef.current = ''
  }, [mode, reconnectAccount, accounts])

  const setMode = (newMode: SetupMode) => {
    ui$.reconnectAccountId.set('')
    ui$.setupMode.set(newMode)
    setAdvancedOpen(false)
    setAppPasswordHint(null)
    setSignInHint(null)
  }

  /** Fill in the form from one of the desktop's accounts, to check and save. */
  const pickOnlineAccount = (account: OnlineAccount) => {
    const mail = account.mail
    if (!mail) return
    setMode('custom')
    // A lookup for an address typed before must not answer into this form.
    discoveryGenerationRef.current++
    setDiscovering(false)
    setDiscoverNote('')
    setFormError('')
    setCertPrompt(null)
    setOnlineAccount(account)
    setForm((f) => ({
      ...f,
      email: mail.email,
      display_name: '',
      sender_name: mail.sender_name,
      imap_host: mail.imap_host,
      imap_host_touched: true,
      imap_port: String(mail.imap_port),
      imap_port_touched: true,
      imap_security: mail.imap_security,
      imap_security_touched: true,
      smtp_host: mail.smtp_host,
      smtp_host_touched: !!mail.smtp_host,
      smtp_port: String(mail.smtp_port || 465),
      smtp_port_touched: !!mail.smtp_host,
      smtp_security: mail.smtp_security || 'tls',
      smtp_security_touched: !!mail.smtp_host,
      username: mail.username,
      username_touched: true,
      password: '',
    }))
    // GNOME can keep an account that only receives: say what is missing.
    if (!mail.smtp_host) setAdvancedOpen(true)
  }

  /** Whether the form a sign-in was begun in is still the one in front, not
   * another the user went on to while the browser was open. Google and Microsoft
   * share the one OAuth form. */
  const oauthFormInFront = () => {
    const form = ui$.setupMode.peek()
    return mountedRef.current && chats$.adding.peek() === null && (form === 'gmail' || form === 'outlook')
  }

  async function pollProfile(intervalId: any, provider: 'gmail' | 'outlook', state?: string) {
    const addCommand = provider === 'outlook' ? 'account.addOutlookOAuth' : 'account.addGmailOAuth'
    const providerLabel = provider === 'outlook' ? 'Microsoft' : 'Google'
    try {
      const res = await invoke<{
        exchanged: boolean
        error?: string
        // On a Meron server: the mailbox it added, its tokens kept there.
        added?: AddAccountResult
        profile?: {
          email: string
          display_name: string
          avatar_url: string
          access_token: string
          refresh_token: string
          expires_in: number
        }
      }>(`oauth.${provider}PollProfile`, state ? { state } : {})
      // A newer sign-in began while this poll was on its way: its own poll
      // reports it, and this one would only hear it was replaced.
      if ((window as any)._oauthPollInterval !== intervalId) {
        clearInterval(intervalId)
        return
      }

      if (res.error) {
        clearInterval(intervalId)
        ;(window as any)._oauthPollInterval = null
        setWaitingForGoogle(false)
        setOAuthError(res.error)
        return
      }
      if (res.exchanged && res.added) {
        const before = new Set(accounts$.peek().map((acc) => acc.id))
        clearInterval(intervalId)
        ;(window as any)._oauthPollInterval = null
        setWaitingForGoogle(false)
        const id = res.added.account?.id
        if (reconnectAccount) clearSyncErrorFor(id ?? reconnectAccount.id)
        if (mountedRef.current) ui$.reconnectAccountId.set('')
        const inFront = oauthFormInFront()
        if (inFront) ui$.setupOpen.set(false)
        await boot()
        selectCreatedAccount(before, id, inFront)
        return
      }
      if (res.exchanged && res.profile) {
        const before = new Set(accounts$.peek().map((acc) => acc.id))
        clearInterval(intervalId)
        ;(window as any)._oauthPollInterval = null
        setWaitingForGoogle(false)
        setSavingOAuth(true)
        if (oauthFormInFront()) {
          setForm((f) => ({
            ...f,
            email: res.profile!.email,
            display_name: res.profile!.display_name,
          }))
        }
        setExchangedTokens({
          avatar_url: res.profile!.avatar_url,
          access_token: res.profile!.access_token,
          refresh_token: res.profile!.refresh_token,
          expires_in: res.profile!.expires_in,
        })
        const reconnectId = reconnectIdFor(res.profile.email)
        const added = await invoke<AddAccountResult>(addCommand, {
          ...(reconnectId ? { id: reconnectId } : {}),
          email: res.profile.email,
          display_name: res.profile.display_name,
          sender_name: res.profile.display_name,
          avatar_url: res.profile.avatar_url,
          access_token: res.profile.access_token,
          refresh_token: res.profile.refresh_token,
          expires_in: res.profile.expires_in,
        })
        if (reconnectId) clearSyncErrorFor(added.account?.id ?? reconnectId)
        if (mountedRef.current) ui$.reconnectAccountId.set('')
        const inFront = oauthFormInFront()
        if (inFront) ui$.setupOpen.set(false)
        await boot()
        const created = selectCreatedAccount(before, added.account?.id, inFront)
        offerCalendar(before, created, provider)
      }
    } catch (err) {
      console.error('Failed to poll profile', err)
      setWaitingForGoogle(false)
      setOAuthError(errorMessage(err, `${providerLabel} sign-in completed, but account save failed`))
    } finally {
      setSavingOAuth(false)
    }
  }

  async function beginOAuth(provider: 'gmail' | 'outlook' = oauthProvider) {
    const providerLabel = provider === 'outlook' ? 'Microsoft' : 'Google'
    try {
      setOAuthError('')
      ui$.setupMode.set(provider)
      setWaitingForGoogle(true)
      // A poll left from an earlier sign-in would hear this one replaced it.
      if ((window as any)._oauthPollInterval) {
        clearInterval((window as any)._oauthPollInterval)
        ;(window as any)._oauthPollInterval = null
      }
      const res = await invoke<{ url: string; needs_external_browser?: boolean; state?: string }>(
        `oauth.${provider}Begin`,
        // A server signs in to the mailbox it keeps, by its id.
        reconnectAccount ? { reconnect_id: reconnectAccount.id, login_hint: reconnectAccount.email } : {},
      )
      if (!mountedRef.current) {
        // A server would still add the mailbox the browser signs in to.
        if (res.state && onMeronServer()) void invoke('oauth.cancelRedirect', { state: res.state }).catch(() => {})
        return
      }
      if (res.url && !res.needs_external_browser) {
        window.location.href = res.url
      }
      if (res.url) {
        const id = setInterval(() => {
          void pollProfile(id, provider, res.state)
        }, 1000)
        ;(window as any)._oauthPollInterval = id
        ;(window as any)._oauthPollState = res.state
      } else {
        setWaitingForGoogle(false)
      }
    } catch (err) {
      setWaitingForGoogle(false)
      setOAuthError(errorMessage(err, `Failed to begin ${providerLabel} sign in`))
    }
  }

  useEffect(() => {
    if (!reconnectAccount || (mode !== 'gmail' && mode !== 'outlook') || !oauthConfigured || waitingForGoogle) return
    const key = `${reconnectAccount.id}:${mode}`
    if (autoBeginOAuthKeyRef.current === key) return
    autoBeginOAuthKeyRef.current = key
    void beginOAuth()
  }, [reconnectAccount, mode, oauthConfigured, waitingForGoogle])

  async function runDiscovery(email: string) {
    if (fixedHosts || !email.includes('@') || email.endsWith('@')) return
    const requestGeneration = ++discoveryGenerationRef.current
    setDiscoverNote('')
    setAppPasswordHint(null)
    setSignInHint(null)
    setDiscovering(true)
    try {
      const cfg = await invoke<DiscoveredMailSettings>('account.autodiscover', { email })
      if (
        requestGeneration !== discoveryGenerationRef.current ||
        formRef.current.email.trim().toLowerCase() !== email.trim().toLowerCase()
      ) {
        return
      }
      setForm((f) => {
        const imap = serverSelectionAfterDiscovery(
          f.imap_port,
          f.imap_security,
          f.imap_security_touched,
          f.imap_host_touched,
          f.imap_port_touched,
          cfg.imap_host ? cfg.imap_port : 0,
          cfg.imap_security,
        )
        const smtp = serverSelectionAfterDiscovery(
          f.smtp_port,
          f.smtp_security,
          f.smtp_security_touched,
          f.smtp_host_touched,
          f.smtp_port_touched,
          cfg.smtp_host ? cfg.smtp_port : 0,
          cfg.smtp_security,
        )
        return {
          ...f,
          imap_host: f.imap_host_touched || !cfg.imap_host ? f.imap_host : cfg.imap_host,
          imap_port: imap.port,
          imap_security: imap.security,
          smtp_host: f.smtp_host_touched || !cfg.smtp_host ? f.smtp_host : cfg.smtp_host,
          smtp_port: smtp.port,
          smtp_security: smtp.security,
          username: f.username_touched || !cfg.username ? f.username : cfg.username,
        }
      })
      setAppPasswordHint(cfg.app_password_hint ?? null)
      setSignInHint(cfg.sign_in ?? null)
      if (cfg.source === 'guess') {
        setAdvancedOpen(true)
        setDiscoverNote("Couldn't find settings automatically — please verify the servers below.")
      } else {
        setDiscoverNote(`Settings found${cfg.provider_name ? ` for ${cfg.provider_name}` : ''}.`)
      }
    } catch {
      if (requestGeneration === discoveryGenerationRef.current) setDiscoverNote('')
    } finally {
      if (requestGeneration === discoveryGenerationRef.current) setDiscovering(false)
    }
  }

  // A save validates both servers — IMAP first, then the submission server's
  // certificate — so either can be the one that was refused.
  function serverTarget(protocol: CertificateProtocol) {
    return protocol === 'smtp'
      ? {
          host: form.smtp_host.trim(),
          port: Number(form.smtp_port) || 465,
          starttls: form.smtp_security === 'starttls',
        }
      : {
          host: form.imap_host.trim(),
          port: Number(form.imap_port) || 993,
          starttls: form.imap_security === 'starttls',
        }
  }

  // Ask the core what certificate that server actually presented, so the user
  // has something to look at before deciding to pin it. Returns null when even
  // the probe cannot reach the server — then the original error stands.
  async function probeCertificate(protocol: CertificateProtocol): Promise<CertificatePrompt | null> {
    const target = serverTarget(protocol)
    try {
      const res = await invoke<CertificateProbe>(
        'account.probeCert',
        certificateProbePayload({ ...target, protocol }, reconnectAccount?.proxy),
      )
      if (!res?.certificate?.fingerprint) return null
      return { host: target.host, port: target.port, protocol, certificate: res.certificate }
    } catch {
      return null
    }
  }

  // Pin the certificate the user just accepted and retry the save with it. The
  // other server's pin, if one was accepted earlier in this same save, rides
  // along — a bridge can present a certificate on each port.
  async function trustCertificate() {
    const accepted = certPrompt
    setCertPrompt(null)
    if (!accepted) return
    await submit(
      accepted.protocol === 'imap' ? accepted.certificate.fingerprint : pins.current.imap,
      accepted.protocol === 'smtp' ? accepted.certificate.fingerprint : pins.current.smtp,
    )
  }

  function dismissCertPrompt() {
    setCertPrompt(null)
  }

  async function save() {
    await submit()
  }

  async function submit(certPin?: string, smtpCertPin?: string) {
    const setError = isOAuth ? setOAuthError : setFormError
    const setLoading = isOAuth ? setSavingOAuth : setSavingForm
    const savedForm = ui$.setupMode.peek()
    pins.current = { imap: certPin, smtp: smtpCertPin }
    try {
      setError('')
      setCertPrompt(null)
      setLoading(true)
      // Snapshot existing ids so we can jump to the freshly added account below.
      const before = new Set(accounts$.peek().map((acc) => acc.id))
      const reconnectId = reconnectIdFor(form.email)
      let createdId = ''
      if (mode === 'gmail' || mode === 'outlook') {
        const added = await invoke<AddAccountResult>(
          mode === 'outlook' ? 'account.addOutlookOAuth' : 'account.addGmailOAuth',
          {
            ...(reconnectId ? { id: reconnectId } : {}),
            email: form.email,
            display_name: form.display_name,
            sender_name: form.display_name,
            avatar_url: exchangedTokens?.avatar_url || null,
            access_token: exchangedTokens?.access_token || null,
            refresh_token: exchangedTokens?.refresh_token || null,
            expires_in: exchangedTokens?.expires_in || null,
          },
        )
        createdId = added.account?.id ?? ''
      } else if (mode === 'rss') {
        const added = await invoke<AddAccountResult>('account.addRSS', {
          feed_url: form.feed_url,
          display_name: form.display_name,
          ...(form.feed_url.trim() ? { settings: form.feedSettings } : {}),
        })
        createdId = added.account?.id ?? ''
        if (createdId && form.feed_url.trim() && form.feedSettings.fetch_full_article) {
          void invoke('mail.sync', { account_id: createdId }).catch(() => {})
        }
      } else {
        const added = await invoke<AddAccountResult>('account.addPassword', {
          ...(reconnectId ? { id: reconnectId } : {}),
          email: form.email,
          display_name: form.display_name,
          sender_name: form.sender_name,
          ...(fixedHosts
            ? {}
            : {
                imap_host: form.imap_host,
                imap_port: Number(form.imap_port),
                smtp_host: form.smtp_host,
                smtp_port: Number(form.smtp_port),
                username: form.username || form.email,
              }),
          // Omitting the key entirely tells the core to keep the stored
          // password; sending "" would blank it. Only an explicitly typed
          // password replaces what the keychain already holds.
          ...(editing && reconnectId && !form.password ? {} : { password: form.password }),
          ...(onlineAccountId && !form.password ? { online_account_id: onlineAccountId } : {}),
          tls: form.imap_security === 'tls',
          starttls: form.imap_security === 'starttls',
          smtp_tls: form.smtp_security === 'tls',
          smtp_starttls: form.smtp_security === 'starttls',
          // A reconnect keeps the pins the account already carries unless the
          // user has just accepted a new certificate.
          cert_pin: certPin ?? reconnectAccount?.cert_pin ?? '',
          smtp_cert_pin: smtpCertPin ?? reconnectAccount?.smtp_cert_pin ?? '',
        })
        createdId = added.account?.id ?? ''
      }
      if (reconnectId) clearSyncErrorFor(createdId || reconnectId)
      // Unless the user went on to another form, maybe to sign in there, or
      // closed this dialog.
      const inFront = mountedRef.current && chats$.adding.peek() === null && ui$.setupMode.peek() === savedForm
      if (inFront) ui$.setupOpen.set(false)
      else {
        // Nothing of this account may go to the next one's server.
        setForm((now) => ({
          ...now,
          ...(now.password === form.password ? { password: '' } : {}),
          ...(now.email === form.email ? { email: '', username: '' } : {}),
        }))
      }
      if (mountedRef.current) ui$.reconnectAccountId.set('')
      await boot()
      const created = selectCreatedAccount(before, createdId, inFront)
      // When the dialog was opened from within Settings, drop straight into the
      // new account's panel; boot() has refreshed accounts$, so the one id not in
      // the pre-save snapshot is the account we just created.
      if (inFront && ui$.settingsOpen.peek()) {
        if (created) ui$.accountSettingsId.set(created.id)
      }
      offerCalendar(before, created, mode)
    } catch (err) {
      const message = errorMessage(err, 'Could not save account')
      // A server whose certificate does not validate (a local bridge with a
      // self-signed one) is unreachable until its exact certificate is pinned.
      // Offer that instead of dead-ending on the handshake error. Compare the
      // probed certificate with the effective pin on this failed request: a
      // stale reconnect pin is replaceable, while retrying the same pin cannot
      // produce an endless prompt loop.
      const protocol = untrustedCertificateProtocol(message)
      if (protocol) {
        const attemptedPin =
          protocol === 'smtp'
            ? (smtpCertPin ?? reconnectAccount?.smtp_cert_pin ?? undefined)
            : (certPin ?? reconnectAccount?.cert_pin ?? undefined)
        const prompt = await probeCertificate(protocol)
        if (prompt && shouldPromptForCertificate(prompt.certificate.fingerprint, attemptedPin)) {
          setCertPrompt(prompt)
          return
        }
      }
      setError(plainError(message))
      if (mode === 'custom') setAdvancedOpen(true)
    } finally {
      setLoading(false)
    }
  }

  const loading = isOAuth ? savingOAuth : savingForm
  const saveDisabled =
    loading ||
    (mode === 'gmail' || mode === 'outlook'
      ? !exchangedTokens
      : mode === 'rss'
        ? !form.display_name
        : !form.email || (!form.password && !onlineAccountId && !(editing && reconnectIdFor(form.email))))

  return {
    mode,
    setMode,
    oauthConfigured,
    oauthLabel,
    gmailConfigured,
    outlookConfigured,
    form,
    setForm,
    error: isOAuth ? oauthError : formError,
    loading,
    discovering,
    discoverNote,
    appPasswordHint,
    signInHint,
    advancedOpen,
    setAdvancedOpen,
    waitingForGoogle,
    runDiscovery,
    beginOAuth,
    save,
    certPrompt,
    trustCertificate,
    dismissCertPrompt,
    saveDisabled,
    reconnectAccount,
    editing,
    fixedHosts,
    onlineAccountId,
    pickOnlineAccount,
  }
}

export type AccountDialogController = ReturnType<typeof useAccountDialog>
