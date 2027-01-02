import { testAccount } from '../../test/account'
import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { accounts$ } from '../../states/accounts'
import { settings$ } from '../../states/settings'
import { caldav$, setCalendarTasksEnabled, type CalendarAccount } from '../../states/caldav'
import { settleConfirm, ui$ } from '../../states/ui'
import type { Account, SystemCheck } from '../../types'
import { CalendarAccountsPanel } from './CalendarAccountsPanel'

const mailbox: Account = testAccount({
  id: 'custom',
  email: 'alex@example.test',
  display_name: 'Alex',
  provider: 'custom',
  auth_type: 'password',
  imap_host: 'mail.example.test',
  imap_port: 993,
  smtp_host: 'mail.example.test',
  smtp_port: 465,
  tls: true,
})
const google: Account = {
  ...mailbox,
  id: 'google',
  email: 'sam@example.test',
  display_name: 'Sam Rivera',
  avatar_url: '/media/sam.png',
  provider: 'gmail',
  auth_type: 'gmail_oauth',
}
const discoveredServer = 'https://dav.example.test/calendars/'
const googleCalendars: CalendarAccount = {
  id: 'google-calendars',
  server_url: 'https://dav.example.test/google/',
  username: google.email,
  google: true,
  // Unnamed: the core calls it by its mailbox's name and picture.
  display_name: '',
  name: google.display_name,
  avatar_url: google.avatar_url,
  last_sync_at: 0,
  last_error: '',
  sync_interval: 15,
  calendars: [
    { id: 'personal', name: 'Personal', color: '', read_only: false, enabled: true, events: true, tasks: false },
    { id: 'studio', name: 'Studio', color: '', read_only: false, enabled: true, events: true, tasks: false },
  ],
}

describe('finding calendars for existing mail accounts', () => {
  let calls: { method: string; payload: unknown }[]
  let server: string | null
  let calendarAccounts: CalendarAccount[]
  let connectedAccount: CalendarAccount | undefined
  let refreshedAccounts: CalendarAccount[] | undefined
  let previousGo: PropertyDescriptor | undefined

  beforeEach(() => {
    accounts$.set([mailbox, google, { ...mailbox, id: 'rss', email: 'feed@example.test', auth_type: 'rss' }])
    caldav$.accounts.set([])
    ui$.selectedAccount.set(mailbox.id)
    ui$.system.set({ gmail_oauth_configured: true } as SystemCheck)
    calls = []
    calendarAccounts = []
    connectedAccount = undefined
    refreshedAccounts = undefined
    server = discoveredServer
    previousGo = Object.getOwnPropertyDescriptor(window, 'go')
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (method: string, payload: unknown) => {
            calls.push({ method, payload })
            if (method === 'googleTasks.accounts') return { accounts: [] }
            if (method === 'caldav.discoverServer') return { server_url: server }
            if (method === 'caldav.sync' && refreshedAccounts) calendarAccounts = refreshedAccounts
            if (method === 'caldav.connectGoogle' && connectedAccount) {
              calendarAccounts = [...calendarAccounts, connectedAccount]
              return { account_id: connectedAccount.id, accounts: calendarAccounts }
            }
            if (method === 'caldav.setCalendarEnabled') {
              const { calendar_id, enabled } = payload as { calendar_id: string; enabled: boolean }
              calendarAccounts = calendarAccounts.map((account) => ({
                ...account,
                calendars: account.calendars.map((calendar) =>
                  calendar.id === calendar_id ? { ...calendar, enabled } : calendar,
                ),
              }))
            }
            return { accounts: calendarAccounts }
          },
        },
      },
    }
  })

  afterEach(() => {
    cleanup()
    accounts$.set([])
    caldav$.accounts.set([])
    ui$.selectedAccount.set('')
    ui$.system.set(null)
    if (previousGo) Object.defineProperty(window, 'go', previousGo)
    else delete (window as any).go
  })

  async function find() {
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Find calendars' })))
  }

  it("switches Google Tasks on from the Google account's calendar card", async () => {
    caldav$.accounts.set([googleCalendars])
    calendarAccounts = [googleCalendars]
    const invoke = (window as any).go.main.App.Invoke
    ;(window as any).go.main.App.Invoke = async (method: string, payload: unknown) => {
      if (method === 'googleTasks.connect') {
        calls.push({ method, payload })
        return { accounts: [{ email: google.email, last_error: '', last_sync_at: 0 }] }
      }
      return invoke(method, payload)
    }
    render(<CalendarAccountsPanel />)
    expect(screen.queryByRole('heading', { name: 'Google Tasks' })).toBeNull()
    expect(screen.queryByRole('textbox', { name: 'Email Address' })).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: googleCalendars.name }))
    const toggle = screen.getByRole('switch', { name: 'Google Tasks' })
    expect(toggle.getAttribute('aria-checked')).toBe('false')
    await act(async () => fireEvent.click(toggle))
    expect(calls.filter(({ method }) => method === 'googleTasks.connect')).toEqual([
      { method: 'googleTasks.connect', payload: { login_hint: google.email } },
    ])
    expect(screen.getByRole('switch', { name: 'Google Tasks' }).getAttribute('aria-checked')).toBe('true')
    expect(calls.some(({ method }) => method === 'caldav.connectGoogle')).toBe(false)
  })

  const holidays: CalendarAccount = {
    id: 'holidays',
    server_url: 'https://cal.example.test/holidays.ics',
    username: '',
    google: false,
    subscription: true,
    display_name: '',
    name: 'Town holidays',
    last_sync_at: 1,
    last_error: '',
    sync_interval: 60,
    calendars: [
      {
        id: 'days',
        name: 'Town holidays',
        color: '#12ab34',
        read_only: true,
        enabled: true,
        events: true,
        tasks: false,
      },
    ],
  }

  it('subscribes to a calendar by its address and shows its card', async () => {
    const invoke = (window as any).go.main.App.Invoke
    let refuse = true
    ;(window as any).go.main.App.Invoke = async (method: string, payload: unknown) => {
      if (method !== 'caldav.subscribe') return invoke(method, payload)
      calls.push({ method, payload })
      if (refuse) throw new Error('There is no calendar at this address (404)')
      calendarAccounts = [holidays]
      return { account_id: holidays.id, accounts: calendarAccounts }
    }
    render(<CalendarAccountsPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Subscribe to calendar' }))
    const address = screen.getByRole('textbox', { name: 'Calendar address' })
    fireEvent.change(address, { target: { value: ' webcal://cal.example.test/holidays.ics ' } })
    const subscribe = () => act(async () => fireEvent.click(screen.getByRole('button', { name: 'Subscribe' })))
    await subscribe()
    expect(screen.getByRole('alert').textContent).toContain('no calendar at this address')
    refuse = false
    await subscribe()
    expect(calls.filter(({ method }) => method === 'caldav.subscribe').at(-1)?.payload).toEqual({
      url: 'webcal://cal.example.test/holidays.ics',
      name: '',
    })
    // Opened, with what a subscription has and nothing only a server takes.
    expect(screen.getByText(holidays.server_url)).toBeTruthy()
    expect(screen.getByText('Read-only')).toBeTruthy()
    for (const name of ['New calendar', 'Edit calendar', 'Update password', 'Remove account']) {
      expect(screen.queryByRole('button', { name })).toBeNull()
    }
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Unsubscribe' })))
    await act(async () => settleConfirm(true))
    expect(calls.filter(({ method }) => method === 'caldav.remove').at(-1)?.payload).toEqual({
      account_id: holidays.id,
    })
  })

  it('drops a subscription that arrives after it was cancelled', async () => {
    const invoke = (window as any).go.main.App.Invoke
    const answers: ((value: unknown) => void)[] = []
    ;(window as any).go.main.App.Invoke = (method: string, payload: unknown) =>
      method === 'caldav.subscribe' ? new Promise((resolve) => answers.push(resolve)) : invoke(method, payload)
    render(<CalendarAccountsPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Subscribe to calendar' }))
    fireEvent.change(screen.getByRole('textbox', { name: 'Calendar address' }), {
      target: { value: holidays.server_url },
    })
    const press = (name: string) => act(async () => fireEvent.click(screen.getByRole('button', { name })))
    const removals = () => calls.filter(({ method }) => method === 'caldav.remove')
    const arrive = (index: number) => act(async () => answers[index]({ account_id: holidays.id, accounts: [holidays] }))
    const type = () =>
      fireEvent.change(screen.getByRole('textbox', { name: 'Calendar address' }), {
        target: { value: holidays.server_url.replace('https:', 'webcal:') },
      })
    // Asked for again, from a new form and spelt another way: the first answer is the wanted calendar.
    await press('Subscribe')
    await press('Cancel')
    await press('Cancel')
    await press('Subscribe to calendar')
    type()
    await press('Subscribe')
    await arrive(0)
    expect(removals()).toEqual([])
    caldav$.accounts.set([])
    await press('Cancel')
    await press('Subscribe')
    await press('Cancel')
    await press('Cancel')
    await arrive(2)
    expect(removals().map(({ payload }) => payload)).toEqual([{ account_id: holidays.id }])
  })

  function withGoogleTasks(account: Record<string, unknown>) {
    const invoke = (window as any).go.main.App.Invoke
    ;(window as any).go.main.App.Invoke = async (method: string, payload: unknown) =>
      method === 'googleTasks.accounts'
        ? { accounts: [{ email: google.email, last_sync_at: 0, last_error: '', ...account }] }
        : invoke(method, payload)
  }

  it('shows a Google Tasks failure on the card and opens it', async () => {
    caldav$.accounts.set([googleCalendars])
    calendarAccounts = [googleCalendars]
    withGoogleTasks({ last_error: 'Reconnect Google Tasks' })
    render(<CalendarAccountsPanel />)
    const card = screen.getByRole('button', { name: googleCalendars.name })
    await waitFor(() => expect(card.getAttribute('aria-expanded')).toBe('true'))
    expect(screen.getByText('Sync failed: Reconnect Google Tasks')).toBeTruthy()
    fireEvent.click(card)
    expect(screen.getByText('Google Tasks · Sync failed: Reconnect Google Tasks')).toBeTruthy()
  })

  it('reconnects Google Tasks from its own row when only Tasks fails', async () => {
    caldav$.accounts.set([googleCalendars])
    calendarAccounts = [googleCalendars]
    withGoogleTasks({ last_error: 'Reconnect Google Tasks' })
    const invoke = (window as any).go.main.App.Invoke
    ;(window as any).go.main.App.Invoke = async (method: string, payload: unknown) => {
      if (method !== 'googleTasks.connect') return invoke(method, payload)
      calls.push({ method, payload })
      return { accounts: [{ email: google.email, last_error: '', last_sync_at: 1 }] }
    }
    render(<CalendarAccountsPanel />)
    const reconnect = await screen.findByRole('button', { name: 'Reconnect · Google Tasks' })
    await act(async () => fireEvent.click(reconnect))
    expect(calls.filter(({ method }) => method === 'googleTasks.connect')).toEqual([
      { method: 'googleTasks.connect', payload: { login_hint: google.email } },
    ])
  })

  it('signs in to a Google account without a mailbox for it', async () => {
    accounts$.set([mailbox])
    connectedAccount = googleCalendars
    render(<CalendarAccountsPanel />)
    fireEvent.click(screen.getByRole('button', { name: 'Sign in with Google' }))
    fireEvent.change(screen.getByRole('textbox', { name: 'Email Address' }), { target: { value: google.email } })
    await act(async () => fireEvent.submit(screen.getByRole('textbox', { name: 'Email Address' }).closest('form')!))
    // The address goes along, so the sign-in asks for every scope the
    // account's other Google services hold.
    expect(calls.filter(({ method }) => method === 'caldav.connectGoogle').map(({ payload }) => payload)).toEqual([
      { account_id: undefined, login_hint: google.email },
    ])
  })

  it('hides Google Tasks while Tasks is switched off', async () => {
    const tasksEnabled = settings$.tasksEnabled.peek()
    settings$.tasksEnabled.set(false)
    try {
      caldav$.accounts.set([googleCalendars])
      calendarAccounts = [googleCalendars]
      withGoogleTasks({ last_error: 'Reconnect Google Tasks' })
      render(<CalendarAccountsPanel />)
      await act(async () => {})
      const card = screen.getByRole('button', { name: googleCalendars.name })
      expect(card.getAttribute('aria-expanded')).toBe('false')
      fireEvent.click(card)
      expect(screen.queryByRole('switch', { name: 'Google Tasks' })).toBeNull()
      expect(screen.queryByText(/Reconnect Google Tasks/)).toBeNull()
    } finally {
      settings$.tasksEnabled.set(tasksEnabled)
    }
  })

  it('still lists a Google Tasks account whose calendar account was removed', async () => {
    const invoke = (window as any).go.main.App.Invoke
    ;(window as any).go.main.App.Invoke = async (method: string, payload: unknown) =>
      method === 'googleTasks.accounts'
        ? { accounts: [{ email: google.email, last_error: '', last_sync_at: 0 }] }
        : invoke(method, payload)
    render(<CalendarAccountsPanel />)
    const heading = await screen.findByRole('heading', { name: 'Google Tasks' })
    expect(within(heading.closest('section')!).getByText(google.email)).toBeTruthy()
  })

  it('asks before discarding unsent CalDAV tasks when switching off a list', async () => {
    const invoke = (window as any).go.main.App.Invoke
    ;(window as any).go.main.App.Invoke = async (method: string, payload: { discard_unsent?: boolean }) => {
      if (method === 'caldav.setTasksEnabled') {
        calls.push({ method, payload })
        return { accounts: [], unsent: payload.discard_unsent ? 0 : 2 }
      }
      return invoke(method, payload)
    }
    const disabling = setCalendarTasksEnabled('task-list', false)
    await waitFor(() => expect(ui$.confirm.peek()?.message).toContain('2 changes'))
    settleConfirm(true)
    await disabling
    expect(calls.filter(({ method }) => method === 'caldav.setTasksEnabled').map(({ payload }) => payload)).toEqual([
      { calendar_id: 'task-list', enabled: false },
      { calendar_id: 'task-list', enabled: false, discard_unsent: true },
    ])
  })

  it('looks up only the selected mailbox and prefills the server and username', async () => {
    render(<CalendarAccountsPanel />)
    expect(screen.queryByRole('option', { name: 'feed@example.test' })).toBeNull()
    expect(calls.some(({ method }) => method === 'caldav.discoverServer')).toBe(false)
    await find()
    expect(calls.filter(({ method }) => method === 'caldav.discoverServer')).toEqual([
      { method: 'caldav.discoverServer', payload: { email: mailbox.email } },
    ])
    expect((screen.getByLabelText('Server') as HTMLInputElement).value).toBe(discoveredServer)
    expect((screen.getByLabelText('Username') as HTMLInputElement).value).toBe(mailbox.email)
    expect((screen.getByLabelText('Password') as HTMLInputElement).value).toBe('')
  })

  it('cancels a connection to a server that does not answer', async () => {
    const invoke = (window as any).go.main.App.Invoke
    ;(window as any).go.main.App.Invoke = async (method: string, payload: unknown) =>
      method === 'caldav.add' ? new Promise(() => {}) : invoke(method, payload)
    render(<CalendarAccountsPanel />)
    await find()
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'fictional-app-password' } })
    await act(async () => fireEvent.submit(screen.getByLabelText('Server').closest('form')!))
    expect(screen.getByRole('button', { name: 'Connecting…' })).toBeTruthy()
    const cancel = screen.getByRole('button', { name: 'Cancel' }) as HTMLButtonElement
    expect(cancel.disabled).toBe(false)
    fireEvent.click(cancel)
    // The form stays, as typed, to fix the address.
    expect((screen.getByLabelText('Server') as HTMLInputElement).value).toBe(discoveredServer)
    expect((screen.getByLabelText('Password') as HTMLInputElement).value).toBe('fictional-app-password')
    expect((screen.getByRole('button', { name: 'Connect' }) as HTMLButtonElement).disabled).toBe(false)
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(screen.queryByLabelText('Server')).toBeNull()
  })

  it('falls back to manual setup while keeping the mailbox address filled in', async () => {
    server = null
    render(<CalendarAccountsPanel />)
    await find()
    expect(screen.getByRole('status').textContent).toContain('No calendar server was found')
    expect((screen.getByLabelText('Server') as HTMLInputElement).value).toBe('')
    expect((screen.getByLabelText('Username') as HTMLInputElement).value).toBe(mailbox.email)
  })

  it('uses the mailbox picker to authorize the right Google account when more than one is available', async () => {
    const otherGoogle = { ...google, id: 'other-google', email: 'jordan@example.test' }
    accounts$.set([mailbox, google, otherGoogle])
    ui$.selectedAccount.set(google.id)
    render(<CalendarAccountsPanel />)
    const picker = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Mail accounts' })
    expect(picker.value).toBe(google.id)
    expect(screen.queryByRole('button', { name: 'Connect Google Calendar' })).toBeNull()
    fireEvent.change(picker, { target: { value: otherGoogle.id } })
    expect(calls.some(({ method }) => method === 'caldav.connectGoogle')).toBe(false)
    await find()
    expect(calls.filter(({ method }) => method === 'caldav.connectGoogle')).toEqual([
      { method: 'caldav.connectGoogle', payload: { account_id: undefined, login_hint: otherGoogle.email } },
    ])
    expect(calls.some(({ method }) => method === 'caldav.discoverServer')).toBe(false)
  })

  it('uses Google consent for a Workspace mailbox configured with an app password', async () => {
    accounts$.set([testAccount({ ...mailbox, imap_host: 'imap.gmail.com' })])
    render(<CalendarAccountsPanel />)
    await find()
    expect(calls.filter(({ method }) => method === 'caldav.connectGoogle')).toEqual([
      { method: 'caldav.connectGoogle', payload: { account_id: undefined, login_hint: mailbox.email } },
    ])
    expect(calls.some(({ method }) => method === 'caldav.discoverServer')).toBe(false)
  })

  it('lets an abandoned Google sign-in be cancelled', async () => {
    let finish: (value: unknown) => void = () => {}
    ;(window as any).go.main.App.Invoke = async (method: string, payload: unknown) => {
      calls.push({ method, payload })
      if (method === 'caldav.connectGoogle') return new Promise((resolve) => (finish = resolve))
      return { accounts: calendarAccounts }
    }
    ui$.selectedAccount.set(google.id)
    render(<CalendarAccountsPanel />)
    await find()
    expect(screen.getByRole('status').textContent).toContain('Google')
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(screen.queryByRole('status')).toBeNull()
    expect((screen.getByRole('button', { name: 'Add account' }) as HTMLButtonElement).disabled).toBe(false)
    // A sign-in finished after cancelling opens no picker.
    await act(async () => finish({ account_id: googleCalendars.id, accounts: [googleCalendars] }))
    expect(screen.queryByRole('dialog', { name: 'Choose calendars to sync' })).toBeNull()
  })

  it('opens a picker after authorization and saves each calendar choice', async () => {
    connectedAccount = googleCalendars
    ui$.selectedAccount.set(google.id)
    render(<CalendarAccountsPanel />)
    await find()

    const picker = within(screen.getByRole('dialog', { name: 'Choose calendars to sync' }))
    expect(picker.getByText(google.email)).toBeTruthy()
    expect(picker.getByText(google.display_name)).toBeTruthy()
    expect(picker.getByRole('img', { hidden: true }).getAttribute('src')).toBe(google.avatar_url!)
    const personal = picker.getByRole<HTMLInputElement>('checkbox', { name: 'Personal' })
    const studio = picker.getByRole<HTMLInputElement>('checkbox', { name: 'Studio' })
    expect(personal.checked).toBe(true)
    expect(studio.checked).toBe(true)
    await act(async () => fireEvent.click(studio))
    expect(calls).toContainEqual({
      method: 'caldav.setCalendarEnabled',
      payload: { calendar_id: 'studio', enabled: false },
    })
    expect(studio.checked).toBe(false)
    expect(personal.checked).toBe(true)
    fireEvent.click(picker.getByRole('button', { name: 'Done' }))
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('opens the selected connected mailbox’s picker without repeating Google authorization', async () => {
    calendarAccounts = [
      { ...googleCalendars, id: 'other', username: 'jordan@example.test', calendars: [] },
      googleCalendars,
    ]
    ui$.selectedAccount.set(google.id)
    render(<CalendarAccountsPanel />)
    const choose = await screen.findByRole('button', { name: 'Choose calendars' })
    fireEvent.click(choose)
    const picker = within(screen.getByRole('dialog', { name: 'Choose calendars to sync' }))
    expect(picker.getByText(google.email)).toBeTruthy()
    expect(picker.getAllByRole('checkbox')).toHaveLength(2)
    expect(calls.some(({ method }) => method === 'caldav.connectGoogle')).toBe(false)
  })

  it('shows each account by the name and avatar the core resolves', async () => {
    calendarAccounts = [
      googleCalendars,
      { ...googleCalendars, id: 'custom-name', display_name: 'Shared schedules', name: 'Shared schedules' },
    ]
    render(<CalendarAccountsPanel />)
    const card = await screen.findByRole('button', { name: google.display_name })
    expect(within(card).getByRole('img', { hidden: true }).getAttribute('src')).toBe('/media/sam.png')
    fireEvent.click(card)
    expect(screen.getByRole<HTMLInputElement>('textbox', { name: 'Name' }).value).toBe(google.display_name)
    expect(screen.getByRole('button', { name: 'Shared schedules' })).toBeTruthy()
  })

  it('explains why discovery is limited to the primary calendar and refreshes the picker after sync', async () => {
    const warning = 'Enable the Google Calendar API to discover secondary calendars.'
    calendarAccounts = [
      { ...googleCalendars, calendars: googleCalendars.calendars.slice(0, 1), discovery_warning: warning },
    ]
    refreshedAccounts = [googleCalendars]
    ui$.selectedAccount.set(google.id)
    render(<CalendarAccountsPanel />)
    fireEvent.click(await screen.findByRole('button', { name: 'Choose calendars' }))
    const picker = within(screen.getByRole('dialog', { name: 'Choose calendars to sync' }))
    expect(picker.getByRole('status').textContent).toBe(warning)
    expect(picker.getAllByRole('checkbox')).toHaveLength(1)
    await act(async () => fireEvent.click(picker.getByRole('button', { name: 'Sync now' })))
    expect(calls).toContainEqual({ method: 'caldav.sync', payload: { account_id: googleCalendars.id } })
    expect(picker.queryByRole('status')).toBeNull()
    expect(picker.getAllByRole('checkbox')).toHaveLength(2)
  })

  it('shows the full sync error in the expanded account details', async () => {
    const error = 'calendar Holidays: reading the calendar change list: different collection path'
    calendarAccounts = [{ ...googleCalendars, last_error: error }]
    render(<CalendarAccountsPanel />)
    const card = await screen.findByRole('button', { name: google.display_name })
    expect(card.getAttribute('aria-expanded')).toBe('true')
    const detailsError = screen.getAllByText(`Sync failed: ${error}`).find((node) => node.tagName === 'P')
    expect(detailsError).toBeDefined()
    expect(detailsError?.closest('[hidden]')).toBeNull()
  })

  it('renames a writable CalDAV calendar through its visible Edit action', async () => {
    calendarAccounts = [
      {
        id: 'dav',
        server_url: discoveredServer,
        username: mailbox.email,
        google: false,
        display_name: 'Work account',
        name: 'Work account',
        last_sync_at: 0,
        last_error: '',
        sync_interval: 15,
        calendars: [
          { id: 'work', name: 'Work', color: '', read_only: false, enabled: true, events: true, tasks: false },
        ],
      },
    ]
    render(<CalendarAccountsPanel />)
    const account = await screen.findByRole('button', { name: 'Work account' })
    expect(account.getAttribute('aria-expanded')).toBe('false')
    expect(screen.queryByRole('button', { name: 'Edit calendar' })).toBeNull()
    fireEvent.click(account)
    expect(account.getAttribute('aria-expanded')).toBe('true')
    const edit = screen.getByRole('button', { name: 'Edit calendar' })
    fireEvent.click(edit)
    fireEvent.change(screen.getByRole('textbox', { name: 'Calendar name' }), { target: { value: 'Studio' } })
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })))
    expect(calls).toContainEqual({ method: 'caldav.updateCalendar', payload: { calendar_id: 'work', name: 'Studio' } })
    expect(edit.getAttribute('aria-expanded')).toBe('false')
    fireEvent.click(account)
    expect(account.getAttribute('aria-expanded')).toBe('false')
    expect(screen.queryByRole('button', { name: 'Edit calendar' })).toBeNull()
  })

  const nextcloud: CalendarAccount = {
    id: 'dav',
    server_url: 'https://ada:secret@cloud.example.test:8443/dav',
    home: 'https://ada:secret@cloud.example.test:8443/dav/calendars/ada/',
    username: 'ada',
    google: false,
    display_name: 'Work account',
    name: 'Work account',
    last_sync_at: 1_790_000_000,
    last_error: '',
    sync_interval: 15,
    calendars: [
      {
        id: 'work',
        name: 'Work',
        url: 'https://cloud.example.test:8443/dav/calendars/ada/work/',
        color: '',
        read_only: true,
        enabled: true,
        events: true,
        tasks: false,
      },
    ],
  }

  async function openConnection(account: CalendarAccount) {
    calendarAccounts = [account]
    render(<CalendarAccountsPanel />)
    fireEvent.click(await screen.findByRole('button', { name: account.name }))
    fireEvent.click(screen.getByRole('button', { name: 'Connection' }))
    return within(screen.getByRole('region', { name: 'Connection' }))
  }

  it('shows how an account connects, and copies it without a login or a secret address', async () => {
    const copied: string[] = []
    const clipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard')
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: async (text: string) => void copied.push(text) },
    })
    try {
      const details = await openConnection(nextcloud)
      for (const shown of [
        'CalDAV',
        'https://cloud.example.test:8443/dav',
        '8443',
        'https://cloud.example.test:8443/dav/calendars/ada/',
        'ada',
        'Password',
        'Connected',
        'Read-only · https://cloud.example.test:8443/dav/calendars/ada/work/',
      ])
        expect(details.getByText(shown)).toBeTruthy()
      await act(async () => fireEvent.click(details.getByRole('button', { name: 'Copy details' })))
      expect(copied[0]).toContain('Server: https://cloud.example.test:8443/dav\n')
      expect(copied[0]).not.toContain('secret')
      cleanup()

      const address = 'https://cal.example.test/private-0123abcd/basic.ics'
      const feed = await openConnection({
        ...nextcloud,
        server_url: address,
        home: '',
        username: '',
        subscription: true,
        calendars: [{ ...nextcloud.calendars[0], url: address }],
      })
      expect(feed.getByText(address)).toBeTruthy()
      expect(feed.queryByRole('button', { name: 'Edit connection' })).toBeNull()
      await act(async () => fireEvent.click(feed.getByRole('button', { name: 'Copy details' })))
      expect(copied[1]).toContain('https://cal.example.test/…')
      expect(copied[1]).not.toContain('0123abcd')
    } finally {
      if (clipboard) Object.defineProperty(navigator, 'clipboard', clipboard)
      else delete (navigator as any).clipboard
    }
  })

  it('edits a connection, asking for the password again only for another server', async () => {
    const details = await openConnection({ ...nextcloud, server_url: 'cloud.example.test' })
    fireEvent.click(details.getByRole('button', { name: 'Edit connection' }))
    const server = details.getByRole('textbox', { name: 'Server' })
    const save = details.getByRole<HTMLButtonElement>('button', { name: 'Save' })
    fireEvent.change(server, { target: { value: 'https://cloud.example.test/dav' } })
    expect(save.disabled).toBe(false)
    fireEvent.change(server, { target: { value: 'https://dav.example.test' } })
    expect(save.disabled).toBe(true)
    expect(details.getByText('Enter the password again to use a different server.')).toBeTruthy()
    fireEvent.change(details.getByLabelText('Password'), { target: { value: 'fictional' } })
    await act(async () => fireEvent.click(save))
    expect(calls).toContainEqual({
      method: 'caldav.updateConnection',
      payload: { account_id: 'dav', server_url: 'https://dav.example.test', username: 'ada', password: 'fictional' },
    })
    expect(details.queryByRole('textbox', { name: 'Server' })).toBeNull()
  })

  it('asks before an edited connection loses unsent deletions', async () => {
    const invoke = (window as any).go.main.App.Invoke
    ;(window as any).go.main.App.Invoke = async (method: string, payload: { discard_unsent?: boolean }) => {
      if (method !== 'caldav.updateConnection') return invoke(method, payload)
      calls.push({ method, payload })
      return { accounts: [nextcloud], unsent: payload.discard_unsent ? 0 : 1 }
    }
    const details = await openConnection(nextcloud)
    fireEvent.click(details.getByRole('button', { name: 'Edit connection' }))
    fireEvent.change(details.getByRole('textbox', { name: 'Username' }), { target: { value: 'grace' } })
    const save = async (confirmed: boolean) => {
      await act(async () => fireEvent.click(details.getByRole('button', { name: 'Save' })))
      expect(ui$.confirm.peek()?.message).toContain('1 change')
      await act(async () => settleConfirm(confirmed))
    }
    // Kept: the form stays as it was filled in.
    await save(false)
    expect(details.getByRole<HTMLInputElement>('textbox', { name: 'Username' }).value).toBe('grace')
    await save(true)
    expect(details.queryByRole('textbox', { name: 'Username' })).toBeNull()
    const discards = calls.filter(({ method }) => method === 'caldav.updateConnection')
    expect(discards.map(({ payload }) => (payload as { discard_unsent?: boolean }).discard_unsent)).toEqual([
      undefined,
      undefined,
      true,
    ])
  })

  it("changes a Google calendar's colour from its dot, with no edit button", async () => {
    calendarAccounts = [googleCalendars]
    render(<CalendarAccountsPanel />)
    fireEvent.click(await screen.findByRole('button', { name: google.display_name }))
    expect(screen.queryByRole('button', { name: 'Edit calendar' })).toBeNull()
    const [dot] = screen.getAllByRole('button', { name: 'Colour' })
    fireEvent.click(dot)
    expect(dot.getAttribute('aria-expanded')).toBe('true')
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(dot.getAttribute('aria-expanded')).toBe('false')
    fireEvent.click(dot)
    fireEvent.pointerDown(document.body)
    expect(dot.getAttribute('aria-expanded')).toBe('false')
    fireEvent.click(dot)
    await act(async () => fireEvent.click(screen.getByRole('radio', { name: 'Blue' })))
    expect(calls).toContainEqual({
      method: 'caldav.updateCalendar',
      payload: { calendar_id: 'personal', color: '#3b82f6' },
    })
    expect(dot.getAttribute('aria-expanded')).toBe('false')
  })
})
