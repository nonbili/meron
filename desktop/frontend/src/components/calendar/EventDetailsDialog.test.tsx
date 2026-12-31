import { afterEach, beforeEach, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { useValue } from '@legendapp/state/react'
import { calendar$, openCalendarItem, type CalendarItem } from '../../states/calendar'
import { EventDialog } from './EventDialog'

let calls: { method: string; payload: any }[]
let details: unknown
let previousGo: PropertyDescriptor | undefined

const start = Math.floor(new Date(2026, 10, 20, 9).getTime() / 1000)
const item: CalendarItem = {
  id: 'review',
  key: `review@${start}`,
  source: 'event',
  title: 'Review',
  notes: 'Agenda: https://docs.example.com/agenda',
  location: 'Room 4, https://meet.example.com/abc',
  start,
  end: start + 5400,
  all_day: false,
  recurring: true,
  repeat: 'weekly',
  account: '',
  thread_id: '',
  message_id: '',
  response: '',
  alerts: [15, 60],
  calendar: 'cal',
  occurrence: start,
}
const work = { id: 'cal', name: 'Work', color: '', writable: true, account_id: 'dav', account_name: 'Personal' }

function Host() {
  const editor = useValue(calendar$.editor)
  return editor && <EventDialog editor={editor} />
}

const open = async (opened: CalendarItem) => {
  render(<Host />)
  await act(async () => openCalendarItem(opened))
  return within(screen.getByRole('dialog'))
}

beforeEach(() => {
  calls = []
  details = {}
  calendar$.calendars.set([work])
  previousGo = Object.getOwnPropertyDescriptor(window, 'go')
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (method: string, payload: unknown) => {
          calls.push({ method, payload })
          return method === 'calendar.get' ? details : {}
        },
      },
    },
  }
})

afterEach(() => {
  cleanup()
  calendar$.editor.set(null)
  calendar$.calendars.set([])
  if (previousGo) Object.defineProperty(window, 'go', previousGo)
  else delete (window as any).go
})

it('shows an event to read, with its links and people, and no fields', async () => {
  details = {
    event: item,
    organizer: { name: 'Maya', addr: 'maya@example.com' },
    attendees: [
      { name: 'Ben', addr: 'ben@example.com', partstat: 'accepted' },
      { name: '', addr: 'cleo@example.com', partstat: 'needs-action' },
    ],
  }
  const dialog = await open(item)
  expect(calls).toContainEqual({ method: 'calendar.get', payload: { event_id: 'review', occurrence: start } })
  expect(dialog.getByRole('heading', { name: 'Review' })).toBeTruthy()
  for (const text of ['1 hr 30 min', 'Every week', 'Work (Personal)', '15 minutes before', '1 hour before'])
    expect(dialog.getByText(text)).toBeTruthy()
  expect(dialog.getAllByRole('link').map((link) => link.getAttribute('href'))).toEqual([
    'https://meet.example.com/abc',
    'https://docs.example.com/agenda',
  ])
  expect(dialog.getByText('Organizer: Maya')).toBeTruthy()
  const people = within(dialog.getByRole('list', { name: 'Participants' })).getAllByRole('listitem')
  expect(people.map((person) => person.textContent)).toEqual(['BenBen accepted', 'cleo@example.com'])
  expect(dialog.queryByRole('textbox')).toBeNull()
  expect(dialog.queryByRole('combobox')).toBeNull()
})

it('opens the editor from Edit', async () => {
  const dialog = await open(item)
  await act(async () => fireEvent.click(dialog.getByRole('button', { name: 'Edit' })))
  expect(screen.getAllByRole('dialog')).toHaveLength(1)
  expect(screen.getByRole<HTMLInputElement>('textbox', { name: 'Title' }).value).toBe('Review')
})

it('offers no change to an event of a read-only calendar', async () => {
  calendar$.calendars.set([{ ...work, writable: false }])
  const dialog = await open(item)
  expect(dialog.queryByRole('button', { name: 'Edit' })).toBeNull()
  expect(dialog.queryByRole('button', { name: 'Delete' })).toBeNull()
  expect(dialog.getByRole('button', { name: 'Export series (.ics)' })).toBeTruthy()
})

it('shows an invitation’s answer, and its repeat from its own calendar data', async () => {
  const invite: CalendarItem = { ...item, source: 'invite', repeat: '', calendar: '', response: 'tentative' }
  details = { event: { ...invite, repeat: 'daily' } }
  const dialog = await open(invite)
  expect(dialog.getByText('You said maybe')).toBeTruthy()
  expect(dialog.getByText('Every day')).toBeTruthy()
  expect(dialog.getByText('On this device')).toBeTruthy()
})
