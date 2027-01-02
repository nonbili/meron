import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, within, type RenderResult } from '@testing-library/react'
import { testAccount } from '../../test/account'
import { t } from '../../lib/i18n'
import { isMac, setShortcutOverrides } from '../../lib/shortcuts'
import { accounts$ } from '../../states/accounts'
import { calendar$, type SyncedCalendar } from '../../states/calendar'
import { chats$ } from '../../states/chats'
import type { ChatAccount } from '../../generated/protocol'
import { settings$ } from '../../states/settings'
import { openSettingsAt, ui$ } from '../../states/ui'
import type { Account, SystemCheck } from '../../types'
import { CommandPalette } from '../palette/CommandPalette'
import { settingEntries } from '../palette/settingEntries'
import { SettingsDialog } from './SettingsDialog'

const account = (values: Partial<Account>) =>
  testAccount({ display_name: '', provider: 'custom', auth_type: 'password', avatar_url: '', ...values }) as Account

const CALENDAR: SyncedCalendar = {
  id: 'c1',
  name: 'Work',
  color: '#336699',
  writable: true,
  account_id: 'cal1',
  account_name: 'Ada',
}

const previousGo = (window as any).go
const { calendarEnabled, tasksEnabled } = settings$.peek()

beforeEach(() => {
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string) => ({
          accounts: [],
          ...(command === 'caldav.calendars' ? { calendars: [CALENDAR] } : {}),
          ...(command === 'app.notificationPermission' ? { status: 'granted' } : {}),
        }),
      },
    },
  }
  ui$.settingsOpen.set(true)
  ui$.accountSettingsId.set('')
  accounts$.set([account({ id: 'a1', email: 'ada@example.com', display_name: 'Personal' })])
})

afterEach(() => {
  cleanup()
  ui$.settingsOpen.set(false)
  ui$.accountSettingsId.set('')
  ui$.settingsReveal.set('')
  accounts$.set([])
  calendar$.calendars.set([])
  chats$.accounts.set([])
  settings$.calendarEnabled.set(calendarEnabled)
  settings$.tasksEnabled.set(tasksEnabled)
  ;(window as any).go = previousGo
})

const field = (view: RenderResult) => view.getByRole('combobox', { name: 'Search' }) as HTMLInputElement
const type = (view: RenderResult, text: string) => fireEvent.change(field(view), { target: { value: text } })
// The pages' own drop-downs have options too.
const found = (view: RenderResult) => within(view.getByRole('listbox', { name: 'Settings' })).queryAllByRole('option')
const results = (view: RenderResult) => found(view).map((option) => option.textContent)
const settle = (ms: number) => act(() => new Promise((resolve) => setTimeout(resolve, ms)))

it('lists what is found with where it is in place of the pages, and opens it at its row', async () => {
  const view = render(<SettingsDialog />)
  type(view, 'signature')
  expect(results(view)).toEqual(['SignatureComposer', 'SignaturePersonal'])
  expect(view.queryByRole('button', { name: 'Composer' })).toBeNull()
  type(view, 'spell')
  fireEvent.click(found(view)[0])
  await settle(50)
  expect(ui$.accountSettingsId.peek()).toBe('composer')
  expect(document.activeElement).toBe(view.getByRole('switch', { name: 'Spell check' }))
  type(view, '')
  expect(view.queryByRole('button', { name: 'Composer' })).not.toBeNull()
})

it('finds a backup by what it is for, and all of a page by its name', () => {
  const view = render(<SettingsDialog />)
  type(view, 'restore')
  expect(results(view)).toEqual(['Backup fileGeneral'])
  type(view, 'composer')
  expect(results(view)).toContain('Spell checkComposer')
  type(view, 'zzzzzz')
  expect(results(view)).toEqual([])
  expect(view.queryByText('Nothing found')).not.toBeNull()
})

it('moves with the arrows and opens with Enter, but not while an input method composes', () => {
  const view = render(<SettingsDialog />)
  type(view, 'signature')
  fireEvent.keyDown(field(view), { key: 'Enter', isComposing: true })
  fireEvent.keyDown(field(view), { key: 'Enter', keyCode: 229 })
  expect(ui$.accountSettingsId.peek()).toBe('')
  fireEvent.keyDown(field(view), { key: 'ArrowDown' })
  expect(found(view)[1].getAttribute('aria-selected')).toBe('true')
  expect(field(view).getAttribute('aria-activedescendant')).toBe(found(view)[1].id)
  fireEvent.keyDown(field(view), { key: 'Enter', ctrlKey: true })
  expect(ui$.accountSettingsId.peek()).toBe('')
  fireEvent.keyDown(field(view), { key: 'Enter' })
  expect(ui$.accountSettingsId.peek()).toBe('a1')
})

it('clears the search on Escape before closing, and takes the keyboard on Ctrl/Cmd+F', () => {
  const view = render(<SettingsDialog />)
  expect(document.activeElement).not.toBe(field(view))
  fireEvent.keyDown(view.getByRole('dialog'), { key: 'f', ...(isMac ? { metaKey: true } : { ctrlKey: true }) })
  expect(document.activeElement).toBe(field(view))
  type(view, 'theme')
  fireEvent.keyDown(field(view), { key: 'Escape', isComposing: true })
  expect(field(view).value).toBe('theme')
  fireEvent.keyDown(field(view), { key: 'Escape' })
  expect(field(view).value).toBe('')
  expect(ui$.settingsOpen.peek()).toBe(true)
  fireEvent.keyDown(field(view), { key: 'Escape' })
  expect(ui$.settingsOpen.peek()).toBe(false)
})

it('follows the settings that other ones depend on while it shows them', () => {
  settings$.calendarEnabled.set(true)
  const view = render(<SettingsDialog />)
  type(view, 'week numbers')
  expect(results(view)).toHaveLength(1)
  act(() => settings$.calendarEnabled.set(false))
  expect(results(view)).toEqual([])
})

it('takes Ctrl/Cmd+F on a keyboard with other letters', () => {
  const view = render(<SettingsDialog />)
  const chord = { key: 'а', code: 'KeyF', ...(isMac ? { metaKey: true } : { ctrlKey: true }) }
  fireEvent.keyDown(view.getByRole('dialog'), chord)
  expect(document.activeElement).toBe(field(view))
})

it('leaves a bare key bound to Find to the field it is typed in', () => {
  setShortcutOverrides({ 'search.thread': { key: 's' } })
  const view = render(<SettingsDialog />)
  act(() => field(view).focus())
  expect(fireEvent.keyDown(field(view), { key: 's' })).toBe(true)
  expect(fireEvent.keyDown(view.getByRole('dialog'), { key: 's' })).toBe(false)
  setShortcutOverrides({})
})

it('finds what needs a synced calendar before any page asked for them', async () => {
  settings$.calendarEnabled.set(true)
  const view = render(<SettingsDialog />)
  type(view, 'accepted invitations')
  await settle(30)
  expect(results(view)[0]).toBe('Add accepted invitations toCalendars & tasks')
})

it('stays on the chosen result when more are found above it', async () => {
  settings$.calendarEnabled.set(true)
  const view = render(<SettingsDialog />)
  type(view, 'calendars')
  const chosen = () => found(view).find((option) => option.getAttribute('aria-selected') === 'true')!.textContent
  fireEvent.keyDown(field(view), { key: 'ArrowUp' })
  const [before, count] = [chosen(), found(view).length]
  await settle(30)
  expect(found(view).length).toBeGreaterThan(count)
  expect(chosen()).toBe(before)
})

it('finds them in the command palette too, which leaves an input method its Enter', async () => {
  settings$.calendarEnabled.set(true)
  ui$.settingsOpen.set(false)
  const view = render(<CommandPalette />)
  act(() => {
    ui$.paletteOpen.set(true)
    ui$.paletteQuery.set('accepted invitations')
  })
  await settle(30)
  expect(view.queryAllByText(/Add accepted invitations to/).length).toBeGreaterThan(0)
  fireEvent.keyDown(view.getByRole('textbox'), { key: 'Enter', keyCode: 229 })
  expect(ui$.paletteOpen.peek()).toBe(true)
  act(() => ui$.paletteOpen.set(false))
  ui$.paletteQuery.set('')
})

it('offers no mailbox settings where accounts are locked, and tells accounts of one name apart', () => {
  accounts$.set([
    account({ id: 'a1', email: 'ada@example.com', display_name: 'Ada' }),
    account({ id: 'a2', email: 'ada@example.org', display_name: 'Ada' }),
  ])
  const titles = () => settingEntries(t).map((entry) => `${entry.place}: ${entry.title}`)
  expect(titles()).toContain('Ada (ada@example.com): Incoming and outgoing servers')
  ui$.system.set({ accounts_locked: true } as SystemCheck)
  expect(titles()).toContain('Ada (ada@example.org): Signature')
  expect(titles().filter((title) => /servers|Ada.*Network/.test(title))).toEqual([])
  ui$.system.set(null)
})

it('calls feeds without a name what the side nav does, not by their made-up address', () => {
  accounts$.set([account({ id: 'rss-1', email: 'rss-1@rss.local', provider: 'rss', auth_type: 'rss' })])
  const entries = settingEntries(t).filter((entry) => entry.page === 'rss-1')
  expect(entries[0]).toMatchObject({ title: 'RSS Feeds', place: '' })
  expect(entries[1].place).toBe('RSS Feeds')
})

it('waits for a row that comes late, until the user goes on', async () => {
  const late = (title: string) => {
    const row = document.createElement('div')
    row.dataset.settingTitle = title
    row.innerHTML = '<button></button>'
    return row
  }
  const view = render(<SettingsDialog />)
  const page = () => view.getByRole('switch', { name: 'Lock scroll while dragging' }).closest('section')!
  for (const goesOn of [false, true]) {
    act(() => openSettingsAt('general', 'Late'))
    await settle(40)
    if (goesOn) fireEvent.pointerDown(document.body)
    const row = late('Late')
    page().append(row)
    await settle(40)
    expect(document.activeElement === row.firstChild).toBe(!goesOn)
    expect(ui$.settingsReveal.peek()).toBe('')
    row.remove()
  }
})

it('keeps the command moved to in the palette when more are found above it', async () => {
  settings$.calendarEnabled.set(true)
  ui$.settingsOpen.set(false)
  const view = render(<CommandPalette />)
  act(() => {
    ui$.paletteOpen.set(true)
    ui$.paletteQuery.set('calendar')
  })
  const highlighted = () =>
    view.container.ownerDocument.querySelector('button.text-primary[class*="bg-accent/10"]')?.textContent
  const count = () => view.getAllByRole('button').length
  fireEvent.keyDown(view.getByRole('textbox'), { key: 'ArrowUp' })
  const [before, listed] = [highlighted(), count()]
  expect(before).toBeTruthy()
  await settle(30)
  expect(count()).toBeGreaterThan(listed)
  expect(highlighted()).toBe(before)
  act(() => ui$.paletteOpen.set(false))
  ui$.paletteQuery.set('')
})

// Listed as a whole: what they show depends on a server or other devices.
const WHOLE_PAGES = new Set(['sync', 'profiles', 'mcp'])

it('lists every row of the pages, by the title it has there', async () => {
  settings$.calendarEnabled.set(true)
  settings$.tasksEnabled.set(true)
  calendar$.calendars.set([CALENDAR])
  accounts$.set([
    account({ id: 'a1', email: 'ada@example.com' }),
    account({ id: 'o1', email: 'ada@gmail.com', provider: 'gmail', auth_type: 'gmail_oauth' }),
    account({ id: 'rss-1', email: '', provider: 'rss', auth_type: 'rss' }),
    account({ id: 'local', email: 'local' }),
    account({ id: 'lost', email: 'lost@example.com', needs_reconnect: true }),
    account({
      id: 'synced',
      email: 'synced@gmail.com',
      provider: 'gmail',
      auth_type: 'gmail_oauth',
      needs_reconnect: true,
      from_sync: true,
    }),
  ])
  chats$.accounts.set([{ id: 'chat1', name: 'Ada', service: 'matrix' } as ChatAccount])
  const entries = settingEntries(t).filter((entry) => entry.row && !WHOLE_PAGES.has(entry.page))
  for (const page of new Set(entries.map((entry) => entry.page))) {
    ui$.accountSettingsId.set(page === 'general' ? '' : page)
    render(<SettingsDialog />)
    await settle(60)
    const titles = (selector: string) =>
      [...document.querySelectorAll(selector)].map((row) => row.getAttribute('data-setting-title')!)
    const shown = titles('[data-setting-title]')
    const listed = entries.filter((entry) => entry.page === page).map((entry) => entry.row)
    // A page's own entry only opens it.
    const missing = entries
      .filter((entry) => entry.page === page && entry.place && !shown.includes(entry.row))
      .map((entry) => entry.row)
    expect({ page, gone: missing }).toEqual({ page, gone: [] })
    // Groups are headings; what is in one is listed by its rows, or by the
    // group where that is the setting.
    const groups = [...document.querySelectorAll('section[data-setting-title]')].filter((group) =>
      listed.includes(group.getAttribute('data-setting-title')!),
    )
    const unlisted = [...document.querySelectorAll('div[data-setting-title]')]
      .filter((row) => !groups.some((group) => group.contains(row)))
      .map((row) => row.getAttribute('data-setting-title')!)
      .filter((title) => !listed.includes(title))
    expect({ page, unlisted }).toEqual({ page, unlisted: [] })
    cleanup()
  }
})
