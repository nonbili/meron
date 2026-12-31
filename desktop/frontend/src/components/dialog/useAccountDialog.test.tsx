import { testAccount } from '../../test/account'
import { afterEach, beforeEach, describe, expect, it, jest } from 'bun:test'
import { act, cleanup, fireEvent, render, renderHook, screen } from '@testing-library/react'
import { useValue } from '@legendapp/state/react'
import { accounts$ } from '../../states/accounts'
import { caldav$, type CalendarAccount } from '../../states/caldav'
import { connectivity$, dismissSyncError, setSyncError } from '../../states/connectivity'
import { ui$ } from '../../states/ui'
import { settings$ } from '../../states/settings'
import type { Account, SystemCheck } from '../../types'
import { AccountDialog } from './AccountDialog'
import { CaldavSetupDialog } from './CaldavSetupDialog'
import { GoogleCalendarSetupDialog } from './GoogleCalendarSetupDialog'
import { useAccountDialog } from './useAccountDialog'

const account: Account = testAccount({
  id: 'legacy-ada-example-com',
  email: 'ada@example.com',
  display_name: 'Elena Rostova',
  provider: 'custom',
  auth_type: 'password',
  imap_host: '127.0.0.1',
  imap_port: 1143,
  smtp_host: '127.0.0.1',
  smtp_port: 1025,
  tls: false,
  needs_reconnect: true,
})

describe('account setup, reconnect and edit', () => {
  let saved: any
  let fail: boolean
  let previousGo: PropertyDescriptor | undefined
  let profileEmail: string
  let listedAccounts: Account[]
  let calendarRequests: unknown[]
  let rejectCalendar: boolean
  let connectedCalendar: CalendarAccount | undefined
  let discoveredServer: string | null
  let discoveryRequests: unknown[]
  let pollError: string

  beforeEach(() => {
    saved = null
    fail = false
    profileEmail = account.email
    listedAccounts = [{ ...account, needs_reconnect: false }]
    calendarRequests = []
    rejectCalendar = false
    connectedCalendar = undefined
    caldav$.accounts.set([])
    discoveredServer = null
    discoveryRequests = []
    pollError = ''
    previousGo = Object.getOwnPropertyDescriptor(window, 'go')
    accounts$.set([account])
    ui$.setupMode.set('custom')
    ui$.reconnectAccountId.set(account.id)
    ui$.googleCalendarSetupEmail.set('')
    ui$.caldavSetup.set(null)
    settings$.calendarEnabled.set(true)
    ui$.setupOpen.set(true)
    ui$.settingsOpen.set(false)
    ui$.system.set(null)
    setSyncError(account.id, 'old connection failure')
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: any) => {
            if (
              command === 'account.addPassword' ||
              command === 'account.addGmailOAuth' ||
              command === 'account.addOutlookOAuth'
            ) {
              saved = payload
              if (fail) throw new Error('reconnect failed')
              return { account: { id: payload.id ?? payload.email } }
            }
            if (command === 'oauth.gmailBegin' || command === 'oauth.outlookBegin')
              return { url: 'https://example.com/oauth', needs_external_browser: true }
            if (command === 'oauth.gmailPollProfile' || command === 'oauth.outlookPollProfile')
              return pollError
                ? { exchanged: false, error: pollError }
                : {
                    exchanged: true,
                    profile: {
                      email: profileEmail,
                      display_name: 'User',
                      access_token: 'access',
                      refresh_token: 'refresh',
                      expires_in: 3600,
                    },
                  }
            if (command === 'account.list') return { accounts: listedAccounts }
            if (command === 'caldav.discoverServer') {
              discoveryRequests.push(payload)
              return { server_url: discoveredServer }
            }
            if (command === 'caldav.add') {
              calendarRequests.push(payload)
              return { accounts: [] }
            }
            if (command === 'caldav.connectGoogle') {
              calendarRequests.push(payload)
              if (rejectCalendar) throw new Error('Sign-in was declined')
              if (connectedCalendar) return { account_id: connectedCalendar.id, accounts: [connectedCalendar] }
              return { accounts: [] }
            }
            if (command === 'app.prefsGet') return { prefs: {} }
            if (command === 'mailto.consumePending') return []
            return {}
          },
        },
      },
    }
  })

  afterEach(() => {
    cleanup()
    jest.useRealTimers()
    dismissSyncError()
    ui$.reconnectAccountId.set('')
    ui$.googleCalendarSetupEmail.set('')
    ui$.caldavSetup.set(null)
    caldav$.accounts.set([])
    if (previousGo) Object.defineProperty(window, 'go', previousGo)
    else delete (window as any).go
  })

  async function reconnect() {
    const hook = renderHook(() => useAccountDialog())
    await act(async () => hook.result.current.setForm((form) => ({ ...form, password: 'new-password' })))
    await act(async () => {
      await hook.result.current.save()
    })
    return hook
  }

  it('retains the original account ID and clears its banner', async () => {
    await reconnect()
    expect(saved.id).toBe(account.id)
    expect(accounts$.peek().map((entry) => entry.id)).toEqual([account.id])
    expect(connectivity$.error.peek()).toBeNull()
    expect(discoveryRequests).toEqual([])
  })

  it('keeps the banner when reconnect fails', async () => {
    fail = true
    const hook = await reconnect()
    expect(hook.result.current.error).toBe('reconnect failed')
    expect(connectivity$.error.peek()).toBe('old connection failure')
  })

  it('keeps errors belonging to a different account', async () => {
    setSyncError('other-account', 'other connection failure')
    await reconnect()
    expect(connectivity$.error.peek()).toBe('other connection failure')
    expect(connectivity$.account.peek()).toBe('other-account')
  })

  it('creates a separate account when the email changes and keeps the original banner', async () => {
    const hook = renderHook(() => useAccountDialog())
    await act(async () =>
      hook.result.current.setForm((form) => ({ ...form, email: 'other@example.com', password: 'new-password' })),
    )
    await act(async () => {
      await hook.result.current.save()
    })
    expect(saved).not.toHaveProperty('id')
    expect(connectivity$.account.peek()).toBe(account.id)
    expect(connectivity$.error.peek()).toBe('old connection failure')
  })

  it('omits the password only when editing the same mailbox', async () => {
    accounts$.set([{ ...account, needs_reconnect: false }])
    const hook = renderHook(() => useAccountDialog())
    expect(hook.result.current.saveDisabled).toBe(false)
    await act(async () => {
      await hook.result.current.save()
    })
    expect(saved.id).toBe(account.id)
    expect(saved).not.toHaveProperty('password')
  })

  it('requires a new password when an edit changes the mailbox', async () => {
    accounts$.set([{ ...account, needs_reconnect: false }])
    const hook = renderHook(() => useAccountDialog())
    await act(async () => hook.result.current.setForm((form) => ({ ...form, email: 'other@example.com' })))
    expect(hook.result.current.saveDisabled).toBe(true)
  })

  for (const provider of ['gmail', 'outlook'] as const) {
    for (const sameMailbox of [true, false]) {
      it(`${provider} polling ${sameMailbox ? 'reuses the ID and clears the banner for the same mailbox' : 'keeps the original account and banner for a different sign-in'}`, async () => {
        jest.useFakeTimers()
        ui$.setupMode.set(provider)
        profileEmail = sameMailbox ? ` ${account.email.toUpperCase()} ` : 'other@example.com'
        const hook = renderHook(() => useAccountDialog())
        await act(async () => {
          await hook.result.current.beginOAuth(provider)
        })
        await act(async () => {
          jest.advanceTimersByTime(1000)
        })
        expect(saved).not.toBeNull()
        expect(ui$.googleCalendarSetupEmail.peek()).toBe('')
        if (sameMailbox) {
          expect(saved.id).toBe(account.id)
          expect(connectivity$.error.peek()).toBeNull()
        } else {
          expect(saved).not.toHaveProperty('id')
          expect(connectivity$.error.peek()).toBe('old connection failure')
        }
      })
    }
  }

  describe('on a server profile', () => {
    beforeEach(() => {
      document.head.innerHTML = '<meta name="meron-profile" content="server-1">'
    })
    afterEach(() => {
      document.head.innerHTML = ''
    })

    it('reconnects a Gmail mailbox the server signs in to, keeping no tokens here', async () => {
      jest.useFakeTimers()
      ui$.setupMode.set('gmail')
      const invoke = (window as any).go.main.App.Invoke
      const begun: any[] = []
      ;(window as any).go.main.App.Invoke = (command: string, payload: any) => {
        if (command === 'oauth.gmailBegin') begun.push(payload)
        if (command === 'oauth.gmailPollProfile')
          return Promise.resolve({
            exchanged: true,
            added: { ok: true, account: { id: account.id, email: account.email } },
          })
        return invoke(command, payload)
      }
      const hook = renderHook(() => useAccountDialog())
      await act(async () => {
        await hook.result.current.beginOAuth('gmail')
      })
      await act(async () => {
        jest.advanceTimersByTime(1000)
      })
      expect(begun).toEqual([{ reconnect_id: account.id, login_hint: account.email }])
      expect(saved).toBeNull()
      expect(ui$.setupOpen.peek()).toBe(false)
      expect(ui$.reconnectAccountId.peek()).toBe('')
      expect(connectivity$.error.peek()).toBeNull()
      expect(ui$.googleCalendarSetupEmail.peek()).toBe('')
    })

    it('leaves the mail servers to a server that has its own only', async () => {
      ui$.system.set({ accounts_locked: true, mailboxes_addable: true, mailbox_hosts: 'configured' } as SystemCheck)
      await reconnect()
      expect(saved.id).toBe(account.id)
      expect(saved.password).toBe('new-password')
      for (const key of ['imap_host', 'imap_port', 'smtp_host', 'smtp_port', 'username'])
        expect(saved).not.toHaveProperty(key)
    })

    it("ends the server's sign-in when the dialog closes", async () => {
      jest.useFakeTimers()
      ui$.setupMode.set('gmail')
      const invoke = (window as any).go.main.App.Invoke
      const cancelled: any[] = []
      ;(window as any).go.main.App.Invoke = (command: string, payload: any) => {
        if (command === 'oauth.gmailBegin')
          return Promise.resolve({ url: 'https://example.com/oauth', needs_external_browser: true, state: 's1' })
        if (command === 'oauth.cancelRedirect') cancelled.push(payload)
        return invoke(command, payload)
      }
      const hook = renderHook(() => useAccountDialog())
      await act(async () => {
        await hook.result.current.beginOAuth('gmail')
      })
      hook.unmount()
      expect(cancelled).toEqual([{ state: 's1' }])
    })

    it('cancels a sign-in the server began after the dialog closed', async () => {
      ui$.setupMode.set('gmail')
      const invoke = (window as any).go.main.App.Invoke
      const cancelled: any[] = []
      let answer: (value: unknown) => void = () => {}
      ;(window as any).go.main.App.Invoke = (command: string, payload: any) => {
        if (command === 'oauth.gmailBegin') return new Promise((resolve) => (answer = resolve))
        if (command === 'oauth.cancelRedirect') cancelled.push(payload)
        return invoke(command, payload)
      }
      const hook = renderHook(() => useAccountDialog())
      let begun: Promise<void> = Promise.resolve()
      act(() => {
        begun = hook.result.current.beginOAuth('gmail')
      })
      hook.unmount()
      answer({ url: 'https://example.com/oauth', needs_external_browser: true, state: 's2' })
      await begun
      expect(cancelled).toEqual([{ state: 's2' }])
      expect((window as any)._oauthPollInterval).toBeFalsy()
    })

    it('asks no mail servers of a server that has its own only, and guesses none', async () => {
      const invoke = (window as any).go.main.App.Invoke
      const discovered: string[] = []
      ;(window as any).go.main.App.Invoke = (command: string, payload: any) => {
        if (command === 'account.autodiscover') discovered.push(payload.email)
        return invoke(command, payload)
      }
      ui$.reconnectAccountId.set('')
      ui$.setupMode.set('custom')
      for (const mailboxHosts of ['any', 'configured'] as const) {
        ui$.system.set({ accounts_locked: true, mailboxes_addable: true, mailbox_hosts: mailboxHosts } as SystemCheck)
        const hook = renderHook(() => useAccountDialog())
        expect(hook.result.current.fixedHosts).toBe(mailboxHosts === 'configured')
        await act(async () => {
          await hook.result.current.runDiscovery('ada@example.com')
        })
        cleanup()
        render(<AccountDialog />)
        fireEvent.click(screen.getByText('Advanced server settings'))
        expect(screen.queryByText('IMAP Host') === null).toBe(mailboxHosts === 'configured')
        cleanup()
      }
      expect(discovered).toEqual(['ada@example.com'])
    })

    it('goes straight to the password of a server that has its own mail servers only', () => {
      ui$.reconnectAccountId.set('')
      ui$.setupMode.set('gmail')
      ui$.system.set({ accounts_locked: true, mailboxes_addable: true, mailbox_hosts: 'configured' } as SystemCheck)
      // On the desktop app's server profile and the server's own page alike.
      for (const page of ['meron-profile', 'meron-gateway']) {
        document.head.innerHTML = `<meta name="${page}" content="server-1">`
        render(<AccountDialog variant="setup" />)
        expect(screen.queryByText('Sign in with Google')).toBeNull()
        expect(screen.queryByText('OAuth')).toBeNull()
        expect(screen.getByText('Advanced server settings')).toBeTruthy()
        cleanup()
      }
    })

    it('offers feeds where the server keeps them, on its own mail servers too', () => {
      ui$.reconnectAccountId.set('')
      ui$.setupMode.set('rss')
      const server = { accounts_locked: true, mailboxes_addable: true } as SystemCheck
      const mode = (system: SystemCheck) => {
        ui$.system.set(system)
        const hook = renderHook(() => useAccountDialog())
        const { mode } = hook.result.current
        hook.unmount()
        return mode
      }
      expect(mode({ ...server, mailbox_hosts: 'any', feeds: true })).toBe('rss')
      expect(mode({ ...server, mailbox_hosts: 'configured', feeds: true })).toBe('rss')
      // One from before it did says nothing of them.
      expect(mode({ ...server, mailbox_hosts: 'any' })).toBe('gmail')
      expect(mode({ ...server, mailbox_hosts: 'configured' })).toBe('custom')
    })
  })

  it('stops waiting and shows why a Google sign-in failed', async () => {
    jest.useFakeTimers()
    ui$.setupMode.set('gmail')
    pollError = 'Allow Meron to access Gmail when signing in to Google'
    const hook = renderHook(() => useAccountDialog())
    await act(async () => {
      await hook.result.current.beginOAuth('gmail')
    })
    expect(hook.result.current.waitingForGoogle).toBe(true)
    await act(async () => {
      jest.advanceTimersByTime(1000)
    })
    expect(hook.result.current.waitingForGoogle).toBe(false)
    expect(hook.result.current.error).toBe(pollError)
    expect(saved).toBeNull()
  })

  it('ignores a poll from an earlier sign-in that answers after the next one began', async () => {
    jest.useFakeTimers()
    ui$.setupMode.set('gmail')
    const invoke = (window as any).go.main.App.Invoke
    const polls: { payload: any; answer: (value: unknown) => void }[] = []
    let begins = 0
    ;(window as any).go.main.App.Invoke = (command: string, payload: any) => {
      if (command === 'oauth.gmailBegin')
        return Promise.resolve({
          url: 'https://example.com/oauth',
          needs_external_browser: true,
          state: `s${++begins}`,
        })
      if (command === 'oauth.gmailPollProfile') return new Promise((answer) => polls.push({ payload, answer }))
      return invoke(command, payload)
    }
    const hook = renderHook(() => useAccountDialog())
    await act(async () => {
      await hook.result.current.beginOAuth('gmail')
    })
    await act(async () => {
      jest.advanceTimersByTime(1000)
    })
    expect(polls.map((poll) => poll.payload)).toEqual([{ state: 's1' }])

    await act(async () => {
      await hook.result.current.beginOAuth('gmail')
    })
    await act(async () => polls[0].answer({ exchanged: false, error: "A newer sign-in took this one's place." }))
    expect(hook.result.current.waitingForGoogle).toBe(true)
    expect(hook.result.current.error).toBe('')
    await act(async () => {
      jest.advanceTimersByTime(1000)
    })
    expect(polls.slice(1).map((poll) => poll.payload)).toEqual([{ state: 's2' }])
  })

  function prepareGmailSetup() {
    jest.useFakeTimers()
    accounts$.set([])
    ui$.setupMode.set('gmail')
    ui$.reconnectAccountId.set('')
    ui$.setupOpen.set(false)
    ui$.system.set({ gmail_oauth_configured: true } as SystemCheck)
    profileEmail = 'new-mailbox@example.test'
    listedAccounts = [{ ...account, id: profileEmail, email: profileEmail, provider: 'gmail', needs_reconnect: false }]
  }

  // App swaps the first-run form for the normal window once boot has loaded the mailbox.
  function SetupFlow() {
    const accounts = useValue(accounts$)
    const setupOpen = useValue(ui$.setupOpen)
    if (!accounts.length) return <AccountDialog variant="setup" />
    return (
      <>
        {setupOpen && <AccountDialog />}
        <GoogleCalendarSetupDialog />
        <CaldavSetupDialog />
      </>
    )
  }

  async function signIn() {
    render(<SetupFlow />)
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Sign in with Google' }))
    })
    await act(async () => {
      jest.advanceTimersByTime(1000)
    })
    expect(accounts$.peek().some((entry) => entry.email === profileEmail)).toBe(true)
  }

  async function addCustomMailbox() {
    const email = 'mailbox@example.test'
    accounts$.set([])
    ui$.reconnectAccountId.set('')
    listedAccounts = [{ ...account, id: email, email, username: email, needs_reconnect: false }]
    render(<CaldavSetupDialog />)
    const hook = renderHook(() => useAccountDialog())
    await act(async () => hook.result.current.setForm((form) => ({ ...form, email, password: 'mail-only' })))
    await act(async () => hook.result.current.save())
    expect(accounts$.peek()[0]?.email).toBe(email)
    expect(discoveryRequests).toEqual([{ email }])
    return email
  }

  it.each([
    ['password', 'gmail'],
    ['sign-in', 'rss'],
  ] as const)('stays with the form in front when a slow %s save finishes', async (slow, next) => {
    prepareGmailSetup()
    const kept = { ...account, id: 'kept@example.test', email: 'kept@example.test', needs_reconnect: false }
    accounts$.set([kept])
    listedAccounts = [kept, ...listedAccounts]
    ui$.setupOpen.set(true)
    ui$.selectedAccount.set(kept.id)
    const command = slow === 'password' ? 'account.addPassword' : 'account.addGmailOAuth'
    const app = (window as any).go.main.App
    const invoke = app.Invoke
    let finish = () => {}
    app.Invoke = async (name: string, payload: any) => {
      if (name === command) await new Promise<void>((done) => (finish = done))
      if (name === 'app.prefsGet') return { prefs: { session_account: kept.id } }
      return invoke(name, payload)
    }
    if (slow === 'password') ui$.setupMode.set('custom')
    const hook = renderHook(() => useAccountDialog())
    await act(async () => {
      if (slow === 'password') {
        hook.result.current.setForm((form) => ({ ...form, email: profileEmail, password: 'mail-only' }))
      } else await hook.result.current.beginOAuth('gmail')
    })
    await act(async () => {
      if (slow === 'password') void hook.result.current.save()
      else jest.advanceTimersByTime(1000)
    })
    act(() => ui$.setupMode.set(next))
    // The other form was saved meanwhile, which closed the dialog.
    if (slow === 'sign-in') ui$.setupOpen.set(false)
    await act(async () => finish())
    expect(accounts$.peek().some((entry) => entry.email === profileEmail)).toBe(true)
    expect(ui$.setupOpen.peek()).toBe(slow === 'password')
    expect(hook.result.current.form.password).toBe('')
    expect(ui$.selectedAccount.peek()).toBe(kept.id)
  })

  it('leaves a newer dialog alone when the save of a closed one finishes', async () => {
    const app = (window as any).go.main.App
    const invoke = app.Invoke
    let finish = () => {}
    app.Invoke = async (name: string, payload: any) => {
      if (name === 'account.addPassword') await new Promise<void>((done) => (finish = done))
      return invoke(name, payload)
    }
    ui$.reconnectAccountId.set('')
    ui$.setupMode.set('custom')
    const closed = renderHook(() => useAccountDialog())
    await act(async () =>
      closed.result.current.setForm((form) => ({ ...form, email: 'slow@example.test', password: 'mail-only' })),
    )
    await act(async () => void closed.result.current.save())
    closed.unmount()
    ui$.reconnectAccountId.set(account.id)
    ui$.setupOpen.set(true)
    renderHook(() => useAccountDialog())
    await act(async () => finish())
    expect(saved?.email).toBe('slow@example.test')
    expect(ui$.setupOpen.peek()).toBe(true)
    expect(ui$.reconnectAccountId.peek()).toBe(account.id)
  })

  it('says why a sign-in failed on its own form only', async () => {
    prepareGmailSetup()
    accounts$.set([{ ...account, needs_reconnect: false }])
    ui$.setupOpen.set(true)
    pollError = 'Access was denied'
    render(<SetupFlow />)
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Sign in with Google' }))
    })
    fireEvent.click(screen.getByRole('tab', { name: 'RSS' }))
    await act(async () => {
      jest.advanceTimersByTime(1000)
    })
    expect(screen.queryByText(pollError)).toBeNull()
    fireEvent.click(screen.getByRole('tab', { name: 'Mail' }))
    expect(screen.getByText(pollError)).toBeTruthy()
  })

  it('leaves another form alone when a sign-in finishes, and asks about the calendar after it', async () => {
    prepareGmailSetup()
    accounts$.set([{ ...account, needs_reconnect: false }])
    ui$.setupOpen.set(true)
    ui$.selectedAccount.set('unified')
    render(<SetupFlow />)
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Sign in with Google' }))
    })
    fireEvent.click(screen.getByRole('tab', { name: 'RSS' }))
    fireEvent.change(screen.getByLabelText('Account Name'), { target: { value: 'My feeds' } })
    await act(async () => {
      jest.advanceTimersByTime(1000)
    })
    expect(accounts$.peek().some((entry) => entry.email === profileEmail)).toBe(true)
    expect((screen.getByLabelText('Account Name') as HTMLInputElement).value).toBe('My feeds')
    expect(screen.getAllByRole('dialog')).toHaveLength(1)
    expect(ui$.selectedAccount.peek()).toBe('unified')
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(screen.getByRole('dialog').textContent).toContain('Google Calendar')
  })

  it('skips the calendar prompt when discovery finds no service', async () => {
    await addCustomMailbox()
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(calendarRequests).toEqual([])
  })

  it('prefills the CalDAV server without copying the mail password into the form and lets the user skip', async () => {
    discoveredServer = 'https://dav.example.test/calendars/'
    const email = await addCustomMailbox()
    expect(screen.getByRole('dialog', { name: 'Connect calendar' })).toBeTruthy()
    expect((screen.getByLabelText('Server') as HTMLInputElement).value).toBe(discoveredServer)
    expect((screen.getByLabelText('Username') as HTMLInputElement).value).toBe(email)
    expect((screen.getByLabelText('Password') as HTMLInputElement).value).toBe('')

    fireEvent.click(screen.getByRole('button', { name: 'Skip' }))
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(calendarRequests).toEqual([])
  })

  it('connects CalDAV only with credentials entered in the optional step', async () => {
    discoveredServer = 'https://dav.example.test/calendars/'
    const email = await addCustomMailbox()
    await act(async () => {
      fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'calendar-only' } })
    })
    await act(async () => fireEvent.click(screen.getByRole('button', { name: /^Connect$/ })))
    expect(calendarRequests).toEqual([
      { server_url: discoveredServer, username: email, password: 'calendar-only', display_name: '' },
    ])
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('connects CalDAV with the mail account password, kept in the core, when the password is left blank', async () => {
    discoveredServer = 'https://dav.example.test/calendars/'
    const email = await addCustomMailbox()
    expect((screen.getByLabelText('Password') as HTMLInputElement).placeholder).toBe(
      'Password (blank uses the mail account’s)',
    )
    await act(async () => fireEvent.click(screen.getByRole('button', { name: /^Connect$/ })))
    expect(calendarRequests).toEqual([
      { server_url: discoveredServer, username: email, password: '', mail_account_id: email, display_name: '' },
    ])
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('needs a password when the CalDAV login differs from the mail account', async () => {
    discoveredServer = 'https://dav.example.test/calendars/'
    await addCustomMailbox()
    await act(async () => {
      fireEvent.change(screen.getByLabelText('Username'), { target: { value: 'someone-else@example.test' } })
    })
    expect((screen.getByRole('button', { name: /^Connect$/ }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('offers Google Calendar after the first Gmail mailbox is saved and lets the user skip', async () => {
    prepareGmailSetup()
    await signIn()
    expect(screen.getByRole('dialog', { name: 'Connect Google Calendar' })).toBeTruthy()
    expect(screen.getByText(profileEmail)).toBeTruthy()
    expect(calendarRequests).toEqual([])

    fireEvent.click(screen.getByRole('button', { name: 'Skip' }))
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(accounts$.peek()[0]?.email).toBe(profileEmail)
    expect(calendarRequests).toEqual([])
  })

  it('opens separate consent for the new Gmail address and keeps mail available after a decline', async () => {
    prepareGmailSetup()
    accounts$.set([account])
    listedAccounts.unshift(account)
    ui$.setupOpen.set(true)
    rejectCalendar = true
    await signIn()

    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Connect Google Calendar' }))
    })
    expect(calendarRequests).toEqual([{ login_hint: profileEmail, account_id: undefined }])
    expect(screen.getByRole('alert').textContent).toBe('Sign-in was declined')
    expect(accounts$.peek().map((entry) => entry.email)).toEqual([account.email, profileEmail])

    rejectCalendar = false
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Connect Google Calendar' }))
    })
    expect(calendarRequests).toHaveLength(2)
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('keeps Calendar setup out of the flow when Calendar is disabled', async () => {
    prepareGmailSetup()
    settings$.calendarEnabled.set(false)
    await signIn()
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('offers calendar selection after Google Calendar authorization during onboarding', async () => {
    prepareGmailSetup()
    connectedCalendar = {
      id: 'google-dav',
      server_url: 'https://dav.example.test/calendars/',
      username: profileEmail,
      display_name: '',
      name: profileEmail,
      google: true,
      last_sync_at: 0,
      last_error: '',
      sync_interval: 15,
      calendars: ['Home', 'Work'].map((name) => ({
        id: name,
        name,
        color: '',
        read_only: false,
        enabled: true,
        events: true,
        tasks: false,
      })),
    }
    await signIn()
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Connect Google Calendar' })))
    expect(screen.getByRole('dialog', { name: 'Choose calendars to sync' })).toBeTruthy()
    expect(screen.getAllByRole('checkbox')).toHaveLength(2)
    fireEvent.click(screen.getByRole('button', { name: 'Done' }))
    expect(screen.queryByRole('dialog')).toBeNull()
  })
})
