import { testAccount } from '../../test/account'
import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { accounts$ } from '../../states/accounts'
import { calendar$, type SyncedCalendar } from '../../states/calendar'
import { settings$ } from '../../states/settings'
import type { Account } from '../../types'
import { AccountTogglesSection } from './AccountTogglesSection'

const account: Account = testAccount({
  id: 'account-1',
  email: 'sam@example.org',
  display_name: 'Sam',
  provider: 'custom',
  auth_type: 'password',
  imap_host: 'imap.example.org',
  imap_port: 993,
  smtp_host: 'smtp.example.org',
  smtp_port: 465,
  tls: true,
})

const calendars: SyncedCalendar[] = [
  { id: 'work', name: 'Work', color: '', writable: true, account_id: 'dav', account_name: 'Studio' },
  { id: 'feed', name: 'Holidays', color: '', writable: false, account_id: 'dav', account_name: 'Studio' },
]

describe('invitation calendar for an account', () => {
  let calls: { method: string; payload: any }[]
  let previousGo: PropertyDescriptor | undefined

  beforeEach(() => {
    calls = []
    calendar$.calendars.set(calendars)
    settings$.calendarEnabled.set(true)
    settings$.inviteCalendar.set('work')
    accounts$.set([account])
    previousGo = Object.getOwnPropertyDescriptor(window, 'go')
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (method: string, payload: unknown) => {
            calls.push({ method, payload })
            return method === 'caldav.calendars' ? { calendars } : {}
          },
        },
      },
    }
  })

  afterEach(() => {
    cleanup()
    calendar$.calendars.set([])
    settings$.calendarEnabled.set(false)
    settings$.inviteCalendar.set('')
    accounts$.set([])
    if (previousGo) Object.defineProperty(window, 'go', previousGo)
    else delete (window as any).go
  })

  const picker = () =>
    screen
      .getAllByRole<HTMLSelectElement>('combobox')
      .find((select) => [...select.options].some((option) => option.value === 'work'))!

  it('follows the app-wide calendar until the account picks its own', async () => {
    render(<AccountTogglesSection account={account} isRSS={false} />)
    const select = picker()
    expect(select.selectedOptions[0].textContent).toBe('Default (Work (Studio))')
    // A read-only calendar takes no invitations.
    expect([...select.options].map((option) => option.value)).not.toContain('feed')

    await act(async () => {
      fireEvent.change(select, { target: { value: '' } })
    })
    expect(calls.find((call) => call.method === 'account.setInviteCalendar')?.payload).toEqual({
      id: 'account-1',
      value: '',
    })
  })

  it('shows a calendar since gone as following the default', () => {
    render(<AccountTogglesSection account={{ ...account, invite_calendar: 'gone' }} isRSS={false} />)
    expect(picker().selectedOptions[0].textContent).toBe('Default (Work (Studio))')
  })
})
