import { afterEach, beforeEach, expect, it } from 'bun:test'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { calendar$ } from '../../states/calendar'
import { settings$ } from '../../states/settings'
import { CalendarList } from '../calendar/CalendarFilter'
import { SettingsCalendarsTasksSection } from './SettingsCalendarsTasksSection'

const work = { id: 'work', name: 'Work', color: '#123456', writable: true, account_id: 'a', account_name: 'Personal' }
let previousGo: PropertyDescriptor | undefined
let calendars = [work]

beforeEach(() => {
  previousGo = Object.getOwnPropertyDescriptor(window, 'go')
  Object.defineProperty(window, 'go', {
    configurable: true,
    value: {
      main: { App: { Invoke: async (method: string) => (method === 'caldav.calendars' ? { calendars } : {}) } },
    },
  })
  calendars = [work]
  calendar$.calendars.set(calendars)
  settings$.localCalendarEnabled.set(true)
})

afterEach(() => {
  cleanup()
  settings$.localCalendarEnabled.set(true)
  settings$.defaultCalendar.set('')
  calendar$.calendars.set([])
  if (previousGo) Object.defineProperty(window, 'go', previousGo)
  else delete (window as any).go
})

const local = () => screen.queryByRole('switch', { name: /Use the calendar on this device/ })

it('takes this device out of the calendars when switched off', () => {
  render(
    <>
      <SettingsCalendarsTasksSection />
      <CalendarList />
    </>,
  )
  expect(screen.getByRole('checkbox', { name: 'On this device' })).toBeTruthy()
  calendar$.hiddenCalendars.set(['local'])
  fireEvent.click(local()!)
  // Nor is it left hidden by a filter that no longer lists it.
  expect(calendar$.hiddenCalendars.peek()).toEqual([])
  expect(settings$.localCalendarEnabled.peek()).toBe(false)
  expect(screen.queryByText('On this device')).toBeNull()
  expect(screen.getByRole('checkbox', { name: 'Work' })).toBeTruthy()
})

it('cannot be switched off with no other calendar for new events', () => {
  calendars = [{ ...work, writable: false }]
  calendar$.calendars.set(calendars)
  settings$.localCalendarEnabled.set(false)
  render(
    <>
      <SettingsCalendarsTasksSection />
      <CalendarList />
    </>,
  )
  expect(local()).toBeNull()
  expect(screen.getByRole('checkbox', { name: 'On this device' })).toBeTruthy()
})

const defaultRow = () => document.querySelector<HTMLSelectElement>('[data-setting-title="Default calendar"] select')!

it('chooses the default calendar apart from the one for invitations', () => {
  render(<SettingsCalendarsTasksSection />)
  const row = defaultRow()
  expect([...row.options].map((option) => option.value)).toEqual(['', 'local', 'work'])
  fireEvent.change(row, { target: { value: 'work' } })
  expect(settings$.defaultCalendar.peek()).toBe('work')
  expect(settings$.inviteCalendar.peek()).toBe('')
})

it('asks for another default calendar when it is gone', () => {
  settings$.defaultCalendar.set('gone')
  render(<SettingsCalendarsTasksSection />)
  expect(defaultRow().selectedOptions[0].textContent).toBe('Choose a calendar')
  fireEvent.change(defaultRow(), { target: { value: 'work' } })
  expect([...defaultRow().options].map((option) => option.value)).toEqual(['', 'local', 'work'])
})
