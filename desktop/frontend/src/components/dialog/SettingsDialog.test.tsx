import { testAccount } from '../../test/account'
import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import { accounts$ } from '../../states/accounts'
import type { Account } from '../../types'
import { ui$, openSettingsAt } from '../../states/ui'
import { settings$ } from '../../states/settings'
import { AccountPanel, SettingsDialog } from './SettingsDialog'
import type { SystemCheck } from '../../types'

const account = (avatar_url: string): Account =>
  testAccount({
    id: 'a1',
    email: 'a1@example.com',
    display_name: 'A One',
    provider: 'custom',
    auth_type: 'password',
    imap_host: 'imap.example.com',
    imap_port: 993,
    smtp_host: 'smtp.example.com',
    smtp_port: 465,
    tls: true,
    avatar_url,
  }) as Account

type Call = { command: string; payload: any }

describe('AccountPanel avatar', () => {
  let calls: Call[] = []

  beforeEach(() => {
    calls = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (command: string, payload: unknown) => {
            calls.push({ command, payload })
            return {}
          },
        },
      },
    }
  })

  afterEach(cleanup)

  it('removes a custom avatar from the settings header', async () => {
    accounts$.set([account('/media/avatars/a1/pic.png')])
    const view = render(<AccountPanel account={accounts$.peek()[0]} />)

    await act(async () => {
      fireEvent.click(view.getByRole('button', { name: 'Remove avatar' }))
    })

    expect(calls.filter((call) => call.command === 'account.setAvatar').map((call) => call.payload)).toEqual([
      { id: 'a1', avatar_url: '' },
    ])
    expect(accounts$.peek()[0].avatar_url).toBe('')
  })

  it('offers no remove button while the account has no custom avatar', () => {
    accounts$.set([account('')])
    const view = render(<AccountPanel account={accounts$.peek()[0]} />)
    expect(view.queryByRole('button', { name: 'Remove avatar' })).toBeNull()
  })

  it('has the initials of the side nav for an account without a name', () => {
    accounts$.set([{ ...account(''), email: 'info@example.com', display_name: '' }])
    const view = render(<AccountPanel account={accounts$.peek()[0]} />)
    expect(view.queryByRole('heading', { name: 'info' })).not.toBeNull()
    expect(view.queryByText('IE')).not.toBeNull()
  })
})

describe('AccountPanel of an OAuth account', () => {
  const outlook = (needs_reconnect: boolean): Account => ({
    ...account(''),
    provider: 'outlook',
    auth_type: 'outlook_oauth',
    imap_host: 'outlook.office365.com',
    smtp_host: 'smtp.office365.com',
    smtp_port: 587,
    smtp_tls: false,
    smtp_starttls: true,
    needs_reconnect,
  })

  afterEach(() => {
    cleanup()
    ui$.assign({ setupOpen: false, setupMode: 'gmail', reconnectAccountId: '' })
  })

  it('shows its servers without editing them, and signs in again while it works', () => {
    const view = render(<AccountPanel account={outlook(false)} />)
    expect(view.queryByText('outlook.office365.com:993 (TLS)')).not.toBeNull()
    expect(view.queryByText('smtp.office365.com:587 (STARTTLS)')).not.toBeNull()
    expect(view.queryByText('Microsoft (OAuth 2.0) · Signed in')).not.toBeNull()
    expect(view.queryByText('Edit')).toBeNull()
    fireEvent.click(view.getByRole('button', { name: 'Reconnect' }))
    expect(ui$.setupOpen.peek()).toBe(true)
    expect(ui$.setupMode.peek()).toBe('outlook')
    expect(ui$.reconnectAccountId.peek()).toBe('a1')
  })

  it('offers one Reconnect when it needs it', () => {
    const view = render(<AccountPanel account={outlook(true)} />)
    expect(view.queryByText('Microsoft (OAuth 2.0) · Needs reconnect')).not.toBeNull()
    expect(view.getAllByRole('button', { name: 'Reconnect' })).toHaveLength(1)
  })
})

describe('AccountPanel on a server profile', () => {
  beforeEach(() => {
    document.head.innerHTML = '<meta name="meron-profile" content="server-1">'
    ui$.system.set({ accounts_locked: true, mailboxes_addable: true } as SystemCheck)
  })
  afterEach(() => {
    cleanup()
    document.head.innerHTML = ''
    ui$.system.set(null)
  })

  it('edits and removes the mailboxes added there, not the one its users sign in with', () => {
    const added = render(<AccountPanel account={account('')} />)
    expect(added.queryByText('Remove account')).not.toBeNull()
    expect(added.queryByText('Edit')).not.toBeNull()
    cleanup()
    const signIn = render(<AccountPanel account={{ ...account(''), id: 'mail' }} />)
    expect(signIn.queryByText('Remove account')).toBeNull()
    expect(signIn.queryByText('Edit')).toBeNull()
  })

  it('removes feed accounts where the server keeps them', () => {
    const feeds = { ...account(''), id: 'rss-1', provider: 'rss', auth_type: 'rss' } as Account
    expect(render(<AccountPanel account={feeds} />).queryByText('Remove account')).toBeNull()
    cleanup()
    ui$.system.set({ accounts_locked: true, mailboxes_addable: true, feeds: true } as SystemCheck)
    expect(render(<AccountPanel account={feeds} />).queryByText('Remove account')).not.toBeNull()
  })
})

describe('SettingsDialog reveal', () => {
  afterEach(() => {
    cleanup()
    ui$.settingsOpen.set(false)
    ui$.accountSettingsId.set('')
  })

  it('opens the asked-for page and focuses the revealed row', async () => {
    ;(window as any).go = { main: { App: { Invoke: async () => ({}) } } }
    openSettingsAt('composer', 'Spell check')
    const view = render(<SettingsDialog />)
    const toggle = view.getByRole('switch', { name: 'Spell check' })
    await act(() => new Promise((resolve) => requestAnimationFrame(() => resolve(undefined))))
    expect(document.activeElement).toBe(toggle)
    expect(toggle.closest('[data-setting-title]')?.classList.contains('setting-reveal')).toBe(true)
    expect(ui$.settingsReveal.peek()).toBe('')
  })

  it('focuses the editor of a group made of more than setting rows', async () => {
    ;(window as any).go = { main: { App: { Invoke: async () => ({}) } } }
    openSettingsAt('composer', 'Signature')
    render(<SettingsDialog />)
    await act(() => new Promise((resolve) => setTimeout(resolve, 50)))
    await act(() => new Promise((resolve) => requestAnimationFrame(() => resolve(undefined))))
    const editor = document.querySelector('[data-setting-title="Signature"] [contenteditable="true"]')
    expect(editor).not.toBeNull()
    expect(document.activeElement).toBe(editor)
  })

  it("focuses a number row's field rather than its Reset button", async () => {
    ;(window as any).go = { main: { App: { Invoke: async () => ({}) } } }
    const previousScale = settings$.fontScale.peek()
    settings$.fontScale.set(1.2)
    openSettingsAt('general', 'Text size')
    const view = render(<SettingsDialog />)
    await act(() => new Promise((resolve) => requestAnimationFrame(() => resolve(undefined))))
    const row = view.container.ownerDocument.querySelector('[data-setting-title="Text size"]')!
    expect(row.querySelector('[data-setting-control] button')).not.toBeNull()
    expect(document.activeElement).toBe(row.querySelector('[data-setting-control] input'))
    settings$.fontScale.set(previousScale)
  })

  it("reveals a row on an account's own page", async () => {
    ;(window as any).go = { main: { App: { Invoke: async () => ({}) } } }
    accounts$.set([account('')])
    openSettingsAt('a1', 'Load remote images')
    const view = render(<SettingsDialog />)
    const toggle = view.getByRole('switch', { name: 'Load remote images' })
    await act(() => new Promise((resolve) => requestAnimationFrame(() => resolve(undefined))))
    expect(document.activeElement).toBe(toggle)
  })

  it('keeps Calendar and Tasks settings on their own page, reachable with both off', async () => {
    ;(window as any).go = { main: { App: { Invoke: async () => ({ accounts: [] }) } } }
    const calendar = settings$.calendarEnabled.peek()
    const tasks = settings$.tasksEnabled.peek()
    settings$.calendarEnabled.set(false)
    settings$.tasksEnabled.set(false)
    openSettingsAt('general', '')
    const view = render(<SettingsDialog />)
    expect(view.queryByRole('switch', { name: 'Enable Tasks' })).toBeNull()
    fireEvent.click(view.getByRole('button', { name: 'Calendars & tasks' }))
    expect(view.getByRole('switch', { name: 'Enable Calendar' })).toBeTruthy()
    expect(view.queryByRole('heading', { name: 'Accounts' })).toBeNull()
    await act(async () => fireEvent.click(view.getByRole('switch', { name: 'Enable Tasks' })))
    expect(view.getByRole('heading', { name: 'Accounts' })).toBeTruthy()
    settings$.calendarEnabled.set(calendar)
    settings$.tasksEnabled.set(tasks)
  })
})

describe('SettingsDialog remote senders', () => {
  afterEach(() => {
    cleanup()
    ui$.settingsOpen.set(false)
    settings$.remoteImageSenders.set([])
  })

  it('adds a normalized address from an empty allowlist and prevents duplicates', () => {
    settings$.remoteImageSenders.set([])
    openSettingsAt('messages', '')
    const view = render(<SettingsDialog />)
    const row = document.querySelector('[data-setting-title="Always load remote content"]')!
    fireEvent.click(row.querySelector('button')!)

    const address = view.getByRole('textbox', { name: 'Email Address' })
    const add = view.getByRole('button', { name: 'Add' })
    fireEvent.change(address, { target: { value: 'newsletter' } })
    expect(add.hasAttribute('disabled')).toBe(true)

    fireEvent.change(address, { target: { value: ' Newsletter <News@Example.COM> ' } })
    fireEvent.click(add)
    expect(view.getByText('news@example.com')).toBeTruthy()
    expect(settings$.remoteImageSenders.peek()).toEqual(['news@example.com'])

    fireEvent.change(address, { target: { value: 'NEWS@example.com' } })
    expect(add.hasAttribute('disabled')).toBe(true)
    fireEvent.click(view.getByRole('button', { name: 'Stop allowing this sender' }))
    expect(add.hasAttribute('disabled')).toBe(false)
  })
})

describe('SettingsDialog advanced pages', () => {
  beforeEach(() => {
    ;(window as any).go = { main: { App: { Invoke: async () => ({}) } } }
  })
  afterEach(() => {
    cleanup()
    ui$.settingsOpen.set(false)
    ui$.accountSettingsId.set('')
  })

  it('folds MCP access and the rest away under Advanced until asked for', () => {
    const view = render(<SettingsDialog />)
    const advanced = view.getByRole('button', { name: 'Advanced' })
    expect(advanced.getAttribute('aria-expanded')).toBe('false')
    expect(view.queryByRole('button', { name: 'MCP access' })).toBeNull()
    fireEvent.click(advanced)
    expect(advanced.getAttribute('aria-expanded')).toBe('true')
    fireEvent.click(view.getByRole('button', { name: 'MCP access' }))
    expect(ui$.accountSettingsId.peek()).toBe('mcp')
  })

  it('is open while one of its pages shows, opened from elsewhere say', () => {
    ui$.accountSettingsId.set('mcp')
    const view = render(<SettingsDialog />)
    const advanced = view.getByRole('button', { name: 'Advanced' })
    expect(advanced.getAttribute('aria-expanded')).toBe('true')
    fireEvent.click(advanced)
    expect(view.getByRole('button', { name: 'MCP access' })).toBeTruthy()
  })
})
