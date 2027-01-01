import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { dateValue, timeValue } from '../../lib/calendarGrid'
import { accounts$ } from '../../states/accounts'
import { calendar$, type CalendarItem } from '../../states/calendar'
import { hydrateSettings, settings$ } from '../../states/settings'
import { settleConfirm, ui$ } from '../../states/ui'
import { EventEditorDialog } from './EventEditorDialog'

describe('custom repeat', () => {
  let calls: { method: string; payload: any }[]
  let previousGo: PropertyDescriptor | undefined

  beforeEach(() => {
    calls = []
    calendar$.calendars.set([])
    previousGo = Object.getOwnPropertyDescriptor(window, 'go')
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (method: string, payload: unknown) => {
            calls.push({ method, payload })
            return {}
          },
        },
      },
    }
  })

  afterEach(() => {
    cleanup()
    calendar$.editor.set(null)
    if (previousGo) Object.defineProperty(window, 'go', previousGo)
    else delete (window as any).go
  })

  it('makes a rule from the event’s day and saves it only with the event', async () => {
    // Friday 20 November 2026.
    render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2026, 10, 20).getTime() }} />)
    const editor = within(screen.getByRole('dialog'))
    fireEvent.change(editor.getByRole('textbox', { name: 'Title' }), { target: { value: 'Review' } })
    const repeat = editor.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    const customize = within(repeat).getByRole<HTMLOptionElement>('option', { name: 'Custom…' })
    fireEvent.change(repeat, { target: { value: customize.value } })

    const custom = within(screen.getByRole('dialog', { name: 'Custom repeat' }))
    // Weekly on the event's own weekday to begin with.
    expect(custom.getByRole('button', { name: 'Friday' }).getAttribute('aria-pressed')).toBe('true')
    expect(custom.getByRole('button', { name: 'Monday' }).getAttribute('aria-pressed')).toBe('false')
    fireEvent.change(custom.getByRole('spinbutton', { name: 'Repeat every' }), { target: { value: '2' } })
    fireEvent.click(custom.getByRole('button', { name: 'Monday' }))
    fireEvent.click(custom.getByRole('radio', { name: 'After' }))
    fireEvent.change(custom.getByRole('spinbutton', { name: 'After' }), { target: { value: '5' } })
    expect(custom.getByRole('status').firstElementChild?.textContent).toBe('Every 2 weeks on Mon, Fri, 5 times')

    // The series' own first day stays one of them.
    expect(custom.getByRole<HTMLButtonElement>('button', { name: 'Friday' }).disabled).toBe(true)

    // Clearing the end date while it is chosen leaves the summary, and the
    // dialog, standing.
    fireEvent.click(custom.getByRole('radio', { name: 'On' }))
    fireEvent.change(custom.getByLabelText('On', { selector: 'input[type=date]' }), { target: { value: '' } })
    fireEvent.click(custom.getByRole('radio', { name: 'Never' }))
    fireEvent.click(custom.getByRole('radio', { name: 'On' }))
    expect(custom.getByRole<HTMLButtonElement>('button', { name: 'Done' }).disabled).toBe(true)
    expect(custom.getByRole('status').firstElementChild?.textContent).toBe('Every 2 weeks on Mon, Fri')
    fireEvent.click(custom.getByRole('radio', { name: 'After' }))

    await act(async () => fireEvent.click(custom.getByRole('button', { name: 'Done' })))
    expect(screen.queryByRole('dialog', { name: 'Custom repeat' })).toBeNull()
    expect(calls.some(({ method }) => method === 'calendar.create')).toBe(false)
    // Its weeks start on Sunday, as the picker showed them in English.
    expect(repeat.value).toBe('FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR;WKST=SU;COUNT=5')
    expect(repeat.selectedOptions[0].textContent).toBe('Every 2 weeks on Mon, Fri, 5 times')

    // Moved from Friday to Tuesday, the days move with it, and the weeks too.
    fireEvent.change(editor.getByLabelText('Starts', { selector: 'input[type=date]' }), {
      target: { value: '2026-11-24' },
    })
    expect(repeat.value).toBe('FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,FR;WKST=TH;COUNT=5')

    await act(async () => fireEvent.click(editor.getByRole('button', { name: 'Save' })))
    const create = calls.find(({ method }) => method === 'calendar.create')
    expect(create?.payload.repeat).toBe('FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,FR;WKST=TH;COUNT=5')
  })

  it('takes an end date as typed in a chosen format with the first press of Done', async () => {
    hydrateSettings({ date_format: 'dmy' })
    try {
      render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2026, 10, 20).getTime() }} />)
      const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
      fireEvent.change(repeat, {
        target: { value: within(repeat).getByRole<HTMLOptionElement>('option', { name: 'Custom…' }).value },
      })
      const custom = within(screen.getByRole('dialog', { name: 'Custom repeat' }))
      fireEvent.click(custom.getByRole('radio', { name: 'On' }))
      const until = custom.getByLabelText('On', { selector: 'input[type=text]' })
      fireEvent.change(until, { target: { value: '18/12/2026' } })
      const done = custom.getByRole<HTMLButtonElement>('button', { name: 'Done' })
      expect(done.disabled).toBe(false)
      fireEvent.blur(until)
      await act(async () => fireEvent.click(done))
      expect(screen.queryByRole('dialog', { name: 'Custom repeat' })).toBeNull()
      expect(repeat.value).toContain('UNTIL=20261218')
    } finally {
      act(() => hydrateSettings({ date_format: 'system' }))
    }
  })

  it('closes on Escape without touching the event editor or its repeat', async () => {
    render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2026, 10, 20).getTime() }} />)
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    fireEvent.change(repeat, {
      target: { value: within(repeat).getByRole<HTMLOptionElement>('option', { name: 'Custom…' }).value },
    })
    expect(screen.getByRole('dialog', { name: 'Custom repeat' })).toBeTruthy()
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(screen.queryByRole('dialog', { name: 'Custom repeat' })).toBeNull()
    expect(screen.getAllByRole('dialog')).toHaveLength(1)
    expect(repeat.value).toBe('')
  })

  it('names an event’s own rule, and one only its server can keep', () => {
    const item = {
      id: 'e1',
      key: 'e1@1',
      source: 'event' as const,
      title: 'Review',
      notes: '',
      location: '',
      start: Math.floor(new Date(2026, 10, 20, 9).getTime() / 1000),
      end: Math.floor(new Date(2026, 10, 20, 10).getTime() / 1000),
      all_day: false,
      recurring: true,
      repeat: 'FREQ=MONTHLY;BYDAY=3FR',
      account: '',
      thread_id: '',
      message_id: '',
      response: '',
    }
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    expect(repeat.selectedOptions[0].textContent).toBe('Every month on the third Friday')
    cleanup()

    calendar$.calendars.set([
      { id: 'cal', name: 'Work', color: '', writable: true, account_id: 'dav', account_name: 'Work account' },
    ])
    render(<EventEditorDialog editor={{ mode: 'edit', item: { ...item, repeat: '' } }} />)
    const local = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Calendar' })
    expect(local.selectedOptions[0].textContent).toBe('On this device')
    fireEvent.change(local, { target: { value: 'cal' } })
    expect(within(local).getByRole('option', { name: 'On this device' })).toBeTruthy()
    cleanup()

    render(<EventEditorDialog editor={{ mode: 'edit', item: { ...item, repeat: '', calendar: 'cal' } }} />)
    const server = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    expect(server.selectedOptions[0].textContent).toBe('Set by the calendar server')
  })

  it('counts a custom repeat from the series’ own first day, not the occurrence open', () => {
    // A November occurrence of a series that began on Monday 5 October.
    const start = Math.floor(new Date(2026, 10, 23, 9).getTime() / 1000)
    const item = {
      id: 'e1',
      key: 'e1@2',
      source: 'event' as const,
      title: 'Review',
      notes: '',
      location: '',
      start,
      end: start + 3600,
      all_day: false,
      recurring: true,
      repeat: 'monthly',
      series_date: '2026-10-05',
      account: '',
      thread_id: '',
      message_id: '',
      response: '',
    }
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    fireEvent.change(repeat, {
      target: { value: within(repeat).getByRole<HTMLOptionElement>('option', { name: 'Custom…' }).value },
    })
    const custom = within(screen.getByRole('dialog', { name: 'Custom repeat' }))
    expect(custom.getByRole<HTMLSelectElement>('combobox', { name: 'Day of the month' }).value).toBe('5')
    fireEvent.change(custom.getByRole('combobox', { name: 'Repeat on' }), { target: { value: 'weekdays' } })
    expect(custom.getByRole('group', { name: 'first Monday' })).toBeTruthy()
    fireEvent.click(custom.getByRole('radio', { name: 'On' }))
    expect(custom.getByLabelText<HTMLInputElement>('On', { selector: 'input[type=date]' }).min).toBe('2026-10-05')
  })

  it('places a custom repeat chosen again from the day the event was set to', () => {
    // Tuesday 3 November 2099: the first Tuesday.
    render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2099, 10, 3).getTime() }} />)
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    const starts = screen.getByLabelText<HTMLInputElement>('Starts', { selector: 'input[type=date]' })
    const customize = (fill: (dialog: HTMLElement) => void) => {
      fireEvent.change(repeat, {
        target: { value: within(repeat).getByRole<HTMLOptionElement>('option', { name: 'Custom…' }).value },
      })
      const dialog = screen.getByRole('dialog', { name: 'Custom repeat' })
      fill(dialog)
      fireEvent.click(within(dialog).getByRole('button', { name: 'Done' }))
    }
    const pick = (scope: HTMLElement, name: string, value: string) =>
      fireEvent.change(within(scope).getByRole('combobox', { name }), { target: { value } })
    customize((dialog) => {
      pick(dialog, 'Repeat', 'monthly')
      pick(dialog, 'Repeat on', 'weekdays')
      pick(within(dialog).getByRole('group', { name: 'first Tuesday' }), 'Repeat on', '3')
    })
    expect(starts.value).toBe('2099-11-17')
    customize((dialog) => pick(within(dialog).getByRole('group', { name: 'third Tuesday' }), 'Repeat on', '1'))
    expect(starts.value).toBe('2099-11-03')
  })

  it('shows a date of the rule when it is chosen on a later occurrence', async () => {
    const start = Math.floor(new Date(2026, 11, 15, 9).getTime() / 1000)
    const item = {
      id: 'e1',
      key: 'e1@1',
      source: 'event' as const,
      title: 'Review',
      notes: '',
      location: '',
      start,
      end: start + 3600,
      all_day: false,
      recurring: true,
      repeat: 'monthly',
      series_date: '2024-01-15',
      // Moved here on its own, from the 14th.
      occurrence: start - 86_400,
      account: '',
      thread_id: '',
      message_id: '',
      response: '',
    }
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    fireEvent.change(repeat, {
      target: { value: within(repeat).getByRole<HTMLOptionElement>('option', { name: 'Custom…' }).value },
    })
    const custom = within(screen.getByRole('dialog', { name: 'Custom repeat' }))
    fireEvent.change(custom.getByRole('combobox', { name: 'Repeat on' }), { target: { value: 'weekdays' } })
    const third = within(custom.getByRole('group', { name: 'third Monday' }))
    fireEvent.change(third.getByRole('combobox', { name: 'Day of the week' }), { target: { value: '4' } })
    fireEvent.click(custom.getByRole('button', { name: 'Done' }))
    // The series now starts on 19 January 2024, 4 days later; the third
    // Friday from the open occurrence on is 18 December 2026, not the 19th.
    const starts = screen.getByLabelText<HTMLInputElement>('Starts', { selector: 'input[type=date]' })
    expect(starts.value).toBe('2026-12-18')
    // Another repeat is of the day the event was on.
    const own = repeat.value
    fireEvent.change(repeat, { target: { value: 'weekly' } })
    expect(starts.value).toBe('2026-12-15')
    fireEvent.change(repeat, {
      target: { value: within(repeat).getByRole<HTMLOptionElement>('option', { name: 'Custom…' }).value },
    })
    const again = within(screen.getByRole('dialog', { name: 'Custom repeat' }))
    fireEvent.change(again.getByRole('combobox', { name: 'Repeat' }), { target: { value: 'monthly' } })
    fireEvent.change(again.getByRole('combobox', { name: 'Repeat on' }), { target: { value: 'weekdays' } })
    const friday = within(again.getByRole('group', { name: 'third Monday' }))
    fireEvent.change(friday.getByRole('combobox', { name: 'Day of the week' }), { target: { value: '4' } })
    fireEvent.click(again.getByRole('button', { name: 'Done' }))
    expect([repeat.value, starts.value]).toEqual([own, '2026-12-18'])
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })))
    const update = calls.find(({ method }) => method === 'calendar.update')
    expect(update?.payload).toMatchObject({
      repeat: 'FREQ=MONTHLY;BYDAY=3FR',
      occurrence_start: start,
      start: Math.floor(new Date(2026, 11, 19, 9).getTime() / 1000),
      end: Math.floor(new Date(2026, 11, 19, 10).getTime() / 1000),
    })
  })

  it('keeps where a series starts when its custom repeat is opened again', async () => {
    const start = Math.floor(new Date(2026, 10, 12, 9).getTime() / 1000)
    const item = {
      id: 'e1',
      key: 'e1@1',
      source: 'event' as const,
      title: 'Review',
      notes: '',
      location: '',
      start,
      end: start + 3600,
      all_day: false,
      recurring: true,
      repeat: 'weekly',
      series_date: '2026-01-08',
      account: '',
      thread_id: '',
      message_id: '',
      response: '',
    }
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    const starts = screen.getByLabelText<HTMLInputElement>('Starts', { selector: 'input[type=date]' })
    const customize = (fill?: (dialog: HTMLElement) => void) => {
      fireEvent.change(repeat, {
        target: { value: within(repeat).getByRole<HTMLOptionElement>('option', { name: 'Custom…' }).value },
      })
      const dialog = screen.getByRole('dialog', { name: 'Custom repeat' })
      fill?.(dialog)
      fireEvent.click(within(dialog).getByRole('button', { name: 'Done' }))
    }
    // On the 31st, the series starts on 31 January 2026, and the first from
    // the open occurrence on is 31 December.
    customize((dialog) => {
      const pick = (name: string, value: string) =>
        fireEvent.change(within(dialog).getByRole('combobox', { name }), { target: { value } })
      pick('Repeat', 'monthly')
      pick('Repeat on', 'day')
      pick('Day of the month', '31')
    })
    expect(starts.value).toBe('2026-12-31')
    // Then a day later: the series starts on 1 February.
    fireEvent.change(starts, { target: { value: '2027-01-01' } })
    const moved = 'FREQ=MONTHLY;BYMONTHDAY=1'
    expect(repeat.value).toBe(moved)
    // Done with nothing changed, as often as it is opened.
    customize()
    customize()
    expect([repeat.value, starts.value]).toEqual([moved, '2027-01-01'])
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })))
    const update = calls.find(({ method }) => method === 'calendar.update')
    // As far from 12 November as 1 February is from 8 January.
    expect(update?.payload).toMatchObject({
      repeat: moved,
      start: Math.floor(new Date(2026, 11, 6, 9).getTime() / 1000),
    })
  })

  it('starts a new event on the first date of a rule that leaves its own day out', async () => {
    // Tuesday 3 November 2099, to repeat on third Fridays and last Mondays.
    render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2099, 10, 3).getTime() }} />)
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    fireEvent.change(repeat, {
      target: { value: within(repeat).getByRole<HTMLOptionElement>('option', { name: 'Custom…' }).value },
    })
    const custom = within(screen.getByRole('dialog', { name: 'Custom repeat' }))
    const pick = (scope: typeof custom, name: string, value: string) =>
      fireEvent.change(scope.getByRole('combobox', { name }), { target: { value } })
    fireEvent.change(custom.getByRole('combobox', { name: 'Repeat' }), { target: { value: 'monthly' } })
    pick(custom, 'Repeat on', 'weekdays')
    pick(within(custom.getByRole('group', { name: 'first Tuesday' })), 'Day of the week', '4')
    pick(within(custom.getByRole('group', { name: 'first Friday' })), 'Repeat on', '3')
    fireEvent.click(custom.getByRole('button', { name: 'Add another day' }))
    pick(within(custom.getByRole('group', { name: 'first Friday' })), 'Day of the week', '0')
    pick(within(custom.getByRole('group', { name: 'first Monday' })), 'Repeat on', '-1')
    expect(custom.getByRole('status').textContent).toContain('Every month on the third Friday and last Monday')
    expect(custom.getByRole('status').textContent).toContain('Upcoming: Nov 20, 2099 · Nov 30, 2099')
    expect(custom.getByText('The event will start on Friday, November 20, 2099.')).toBeTruthy()
    fireEvent.click(custom.getByRole('button', { name: 'Done' }))

    expect(repeat.value).toBe('FREQ=MONTHLY;BYDAY=3FR,-1MO')
    expect(screen.getByLabelText<HTMLInputElement>('Starts').value).toBe('2099-11-20')
    expect(screen.getByLabelText<HTMLInputElement>('Ends').value).toBe('2099-11-20')
  })

  it('says what a plain choice comes to', () => {
    render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2099, 11, 31).getTime() }} />)
    fireEvent.change(screen.getByRole('combobox', { name: 'Repeat' }), { target: { value: 'monthly' } })
    const preview = screen.getByRole('status').textContent
    expect(preview).toContain('Every month on day 31')
    expect(preview).toContain('Dec 31, 2099 · Jan 31, 2100 · Mar 31, 2100')
    expect(preview).toContain('Months and years without that date are skipped.')
  })

  it('moves an existing series’ rule with its start, as far as it moves in the series’ zone', async () => {
    // Monday 23:00 UTC, every Monday and Wednesday.
    const start = Date.UTC(2026, 10, 23, 23) / 1000
    const item = {
      id: 'e1',
      key: 'e1@1',
      source: 'event' as const,
      title: 'Review',
      notes: '',
      location: '',
      start,
      end: start + 3600,
      all_day: false,
      recurring: true,
      repeat: 'FREQ=WEEKLY;BYDAY=MO,WE',
      series_date: '2026-11-23',
      series_zone: 'UTC',
      account: '',
      thread_id: '',
      message_id: '',
      response: '',
    }
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    // Two hours later, wherever this device is: Tuesday in UTC.
    const later = new Date((start + 2 * 3600) * 1000)
    fireEvent.change(screen.getByLabelText('Starts', { selector: 'input[type=date]' }), {
      target: { value: dateValue(later) },
    })
    fireEvent.change(screen.getByLabelText('Start time'), { target: { value: timeValue(later) } })
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    expect(repeat.value).toBe('FREQ=WEEKLY;BYDAY=TU,TH')
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })))
    const update = calls.find(({ method }) => method === 'calendar.update')
    expect(update?.payload.repeat).toBe('FREQ=WEEKLY;BYDAY=TU,TH')
  })

  it('saves with Ctrl+Enter from the notes before they are opened', async () => {
    const start = Date.UTC(2026, 10, 23, 9) / 1000
    const item = {
      id: 'e1',
      key: 'e1@1',
      source: 'event' as const,
      title: 'Review',
      notes: 'Bring the agenda',
      location: '',
      start,
      end: start + 3600,
      all_day: false,
      recurring: false,
      repeat: '',
      series_date: '',
      series_zone: '',
      account: '',
      thread_id: '',
      message_id: '',
      response: '',
    }
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    const notes = screen.getByRole('button', { name: 'Notes' })
    await act(async () => fireEvent.keyDown(notes, { key: 'Enter', ctrlKey: true, keyCode: 13 }))
    expect(calls.some(({ method }) => method === 'calendar.update')).toBe(true)
  })

  it('opens the notes with plain Enter', () => {
    const start = Date.UTC(2026, 10, 23, 9) / 1000
    render(
      <EventEditorDialog
        editor={{
          mode: 'edit',
          item: {
            id: 'e1',
            key: 'e1@1',
            source: 'event' as const,
            title: 'Review',
            notes: 'Bring the agenda',
            location: '',
            start,
            end: start + 3600,
            all_day: false,
            recurring: false,
            repeat: '',
            series_date: '',
            series_zone: '',
            account: '',
            thread_id: '',
            message_id: '',
            response: '',
          },
        }}
      />,
    )
    fireEvent.keyDown(screen.getByRole('button', { name: 'Notes' }), { key: 'Enter', keyCode: 13 })
    expect(screen.getByRole('textbox', { name: 'Notes' })).toBeDefined()
    expect(calls.some(({ method }) => method === 'calendar.update')).toBe(false)
  })

  it('counts a repeat chosen after a move from where the series now starts', async () => {
    const start = Math.floor(new Date(2026, 10, 23, 9).getTime() / 1000)
    const item = {
      id: 'e1',
      key: 'e1@1',
      source: 'event' as const,
      title: 'Review',
      notes: '',
      location: '',
      start,
      end: start + 3600,
      all_day: false,
      recurring: true,
      repeat: 'weekly',
      series_date: '2026-11-23',
      account: '',
      thread_id: '',
      message_id: '',
      response: '',
    }
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    // Monday to Tuesday, then a rule picked there.
    fireEvent.change(screen.getByLabelText('Starts', { selector: 'input[type=date]' }), {
      target: { value: '2026-11-24' },
    })
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    fireEvent.change(repeat, {
      target: { value: within(repeat).getByRole<HTMLOptionElement>('option', { name: 'Custom…' }).value },
    })
    const custom = within(screen.getByRole('dialog', { name: 'Custom repeat' }))
    expect(custom.getByRole<HTMLButtonElement>('button', { name: 'Tuesday' }).disabled).toBe(true)
    fireEvent.click(custom.getByRole('button', { name: 'Friday' }))
    await act(async () => fireEvent.click(custom.getByRole('button', { name: 'Done' })))
    expect(repeat.value).toBe('FREQ=WEEKLY;BYDAY=TU,FR')
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })))
    const update = calls.find(({ method }) => method === 'calendar.update')
    // Different from the repeat it opened with, so the core takes it as it is.
    expect(update?.payload.repeat).toBe('FREQ=WEEKLY;BYDAY=TU,FR')
    expect(update?.payload.original.repeat).toBe('weekly')
  })

  it('restores a rule exactly when the start comes back', () => {
    // The last Friday of the month, from Friday 27 November.
    const start = Math.floor(new Date(2026, 10, 27, 9).getTime() / 1000)
    const item = {
      id: 'e1',
      key: 'e1@1',
      source: 'event' as const,
      title: 'Review',
      notes: '',
      location: '',
      start,
      end: start + 3600,
      all_day: false,
      recurring: true,
      repeat: 'FREQ=MONTHLY;BYDAY=-1FR',
      series_date: '2026-11-27',
      series_zone: '',
      account: '',
      thread_id: '',
      message_id: '',
      response: '',
    }
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    const starts = screen.getByLabelText('Starts', { selector: 'input[type=date]' })
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    fireEvent.change(starts, { target: { value: '2026-11-20' } })
    expect(repeat.value).toBe('FREQ=MONTHLY;BYDAY=3FR')
    fireEvent.change(starts, { target: { value: '2026-11-27' } })
    expect(repeat.value).toBe('FREQ=MONTHLY;BYDAY=-1FR')
  })

  it('moves a rule with a series made all-day on the date shown', () => {
    // Monday 23:00 UTC, every Monday and Wednesday.
    const start = Date.UTC(2026, 10, 23, 23) / 1000
    const item = {
      id: 'e1',
      key: 'e1@1',
      source: 'event' as const,
      title: 'Review',
      notes: '',
      location: '',
      start,
      end: start + 3600,
      all_day: false,
      recurring: true,
      repeat: 'FREQ=WEEKLY;BYDAY=MO,WE',
      series_date: '2026-11-23',
      series_zone: 'UTC',
      account: '',
      thread_id: '',
      message_id: '',
      response: '',
    }
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    fireEvent.click(screen.getByRole('checkbox', { name: 'All day' }))
    // All day on the date this device shows, which is Tuesday east of UTC.
    const shown = dateValue(new Date(start * 1000))
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    expect(repeat.value).toBe(shown === '2026-11-23' ? 'FREQ=WEEKLY;BYDAY=MO,WE' : 'FREQ=WEEKLY;BYDAY=TU,TH')
  })

  it('offers an event’s own rule only while its start has not moved', () => {
    const start = Math.floor(new Date(2026, 10, 23, 9).getTime() / 1000)
    const item = {
      id: 'e1',
      key: 'e1@1',
      source: 'event' as const,
      title: 'Review',
      notes: '',
      location: '',
      start,
      end: start + 3600,
      all_day: false,
      recurring: true,
      repeat: 'FREQ=WEEKLY;BYDAY=MO;COUNT=4',
      series_date: '2026-11-23',
      series_zone: '',
      account: '',
      thread_id: '',
      message_id: '',
      response: '',
    }
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    const repeat = screen.getByRole<HTMLSelectElement>('combobox', { name: 'Repeat' })
    const rules = () => [...repeat.options].map((option) => option.value).filter((value) => value.startsWith('FREQ='))
    expect(rules()).toEqual(['FREQ=WEEKLY;BYDAY=MO;COUNT=4'])
    fireEvent.change(screen.getByLabelText('Starts', { selector: 'input[type=date]' }), {
      target: { value: '2026-11-24' },
    })
    expect(rules()).toEqual(['FREQ=WEEKLY;BYDAY=TU;COUNT=4'])
  })
})

describe('accepted invitation', () => {
  let calls: { method: string; payload: any }[]
  let previousGo: PropertyDescriptor | undefined
  const invite = {
    id: 'inv',
    key: 'inv@1',
    source: 'invite' as const,
    title: 'Review',
    notes: '',
    location: '',
    start: Math.floor(new Date(2026, 10, 20, 9).getTime() / 1000),
    end: Math.floor(new Date(2026, 10, 20, 10).getTime() / 1000),
    all_day: false,
    recurring: false,
    repeat: '' as const,
    account: 'acct',
    thread_id: 'acct#INBOX#1',
    message_id: 'inv@x',
    response: 'accepted',
  }

  beforeEach(() => {
    calls = []
    calendar$.calendars.set([
      { id: 'cal', name: 'Work', color: '', writable: true, account_id: 'dav', account_name: 'Work account' },
    ])
    previousGo = Object.getOwnPropertyDescriptor(window, 'go')
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (method: string, payload: unknown) => {
            calls.push({ method, payload })
            return {}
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

  it('moves to a synced calendar, keeping the organizer’s title and time', async () => {
    render(<EventEditorDialog editor={{ mode: 'edit', item: invite }} />)
    const editor = within(screen.getByRole('dialog'))
    expect(editor.queryByRole('textbox', { name: 'Title' })).toBeNull()
    const picker = editor.getByRole<HTMLSelectElement>('combobox', { name: 'Calendar' })
    expect(picker.selectedOptions[0].textContent).toBe('On this device')
    fireEvent.change(picker, { target: { value: 'cal' } })
    await act(async () => {
      fireEvent.click(editor.getByRole('button', { name: 'Save' }))
    })
    const update = calls.find((call) => call.method === 'calendar.update')
    expect(update?.payload).toMatchObject({ event_id: 'inv', calendar: 'cal', title: 'Review' })
  })

  it('offers no calendar for one date of a series filed on its own', () => {
    render(<EventEditorDialog editor={{ mode: 'edit', item: { ...invite, invite_occurrence: true } }} />)
    expect(screen.queryByRole('combobox', { name: 'Calendar' })).toBeNull()
  })
})

describe('a new event', () => {
  afterEach(() => {
    cleanup()
    calendar$.calendars.set([])
    calendar$.hiddenCalendars.set([])
    calendar$.lastCalendar.set('')
    settings$.defaultCalendar.set('')
  })

  const synced = (id: string, name: string) => ({
    id,
    name,
    color: '',
    writable: true,
    account_id: 'account',
    account_name: 'Personal',
  })

  it('starts at the week slot it was made from, for an hour', () => {
    render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2026, 10, 20).getTime(), hour: 23 }} />)
    const editor = within(screen.getByRole('dialog'))
    const dates = editor.getAllByDisplayValue(/^2026-11-2[01]$/) as HTMLInputElement[]
    expect(dates.map((input) => input.value)).toEqual(['2026-11-20', '2026-11-21'])
    expect(editor.getByDisplayValue('23:00')).toBeTruthy()
    expect(editor.getByDisplayValue('00:00')).toBeTruthy()
  })

  it('goes in a shown calendar when this device’s is hidden', () => {
    calendar$.calendars.set([synced('work', 'Work'), synced('home', 'Home')])
    calendar$.hiddenCalendars.set(['local', 'work'])
    render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2026, 10, 20).getTime() }} />)
    const picker = within(screen.getByRole('dialog')).getByRole<HTMLSelectElement>('combobox', { name: 'Calendar' })
    expect(picker.value).toBe('home')
  })

  it('starts in the default calendar, whichever was used last', () => {
    calendar$.calendars.set([synced('work', 'Work'), synced('home', 'Home')])
    calendar$.lastCalendar.set('home')
    settings$.defaultCalendar.set('work')
    render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2026, 10, 20).getTime() }} />)
    const picker = within(screen.getByRole('dialog')).getByRole<HTMLSelectElement>('combobox', { name: 'Calendar' })
    expect(picker.value).toBe('work')
  })

  it('asks for a calendar when the default is gone or read-only', () => {
    calendar$.calendars.set([{ ...synced('feed', 'Feed'), writable: false }])
    for (const chosen of ['gone', 'feed']) {
      settings$.defaultCalendar.set(chosen)
      render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2026, 10, 20).getTime() }} />)
      const editor = within(screen.getByRole('dialog'))
      const picker = editor.getByRole<HTMLSelectElement>('combobox', { name: 'Calendar' })
      const save = editor.getByRole<HTMLButtonElement>('button', { name: 'Save' })
      expect(picker.selectedOptions[0].textContent).toBe('Choose a calendar')
      expect(editor.getByRole('alert')).toBeTruthy()
      expect(save.disabled).toBe(true)
      fireEvent.change(picker, { target: { value: '' } })
      expect(editor.queryByRole('alert')).toBeNull()
      expect(save.disabled).toBe(false)
      cleanup()
    }
  })

  it('is not offered this device while its calendar is off', () => {
    settings$.localCalendarEnabled.set(false)
    try {
      calendar$.calendars.set([synced('work', 'Work')])
      render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2026, 10, 20).getTime() }} />)
      const picker = within(screen.getByRole('dialog')).getByRole<HTMLSelectElement>('combobox', { name: 'Calendar' })
      expect([...picker.options].map((option) => option.value)).toEqual(['work'])
      expect(picker.value).toBe('work')
    } finally {
      settings$.localCalendarEnabled.set(true)
    }
  })
})

describe('one occurrence of a series', () => {
  let calls: { method: string; payload: any }[]
  let previousGo: PropertyDescriptor | undefined
  const start = new Date(2026, 10, 18, 9).getTime() / 1000
  const item: CalendarItem = {
    id: 'standup',
    key: `standup@${start}`,
    source: 'event',
    title: 'Standup',
    notes: '',
    location: '',
    start,
    end: start + 900,
    all_day: false,
    recurring: true,
    repeat: 'daily',
    account: '',
    thread_id: '',
    message_id: '',
    response: '',
    occurrence: start,
  }

  beforeEach(() => {
    calls = []
    previousGo = Object.getOwnPropertyDescriptor(window, 'go')
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (method: string, payload: unknown) => {
            calls.push({ method, payload })
            return {}
          },
        },
      },
    }
  })

  afterEach(() => {
    cleanup()
    settleConfirm(false)
    calendar$.editor.set(null)
    if (previousGo) Object.defineProperty(window, 'go', previousGo)
    else delete (window as any).go
  })

  it('saves a change to this date alone when asked to', async () => {
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    fireEvent.change(screen.getByRole('textbox', { name: 'Title' }), { target: { value: 'Demo' } })
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })))
    expect(ui$.confirm.peek()?.confirmLabel).toBe('This event')
    expect(ui$.confirm.peek()?.alternateLabel).toBe('All events')
    await act(async () => settleConfirm(true))
    const update = calls.find((call) => call.method === 'calendar.update')!.payload
    expect(update).toMatchObject({ event_id: 'standup', title: 'Demo', recurrence_id: start })
    expect(update.original).toBeUndefined()
  })

  it('saves to the whole series with All events', async () => {
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    fireEvent.change(screen.getByRole('textbox', { name: 'Title' }), { target: { value: 'Demo' } })
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })))
    await act(async () => settleConfirm(true, true))
    const update = calls.find((call) => call.method === 'calendar.update')!.payload
    expect(update.recurrence_id).toBeUndefined()
    expect(update.occurrence_start).toBe(start)
  })

  it('saves an alert change to the whole series without asking', async () => {
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    fireEvent.change(screen.getByRole('combobox', { name: 'Alert' }), { target: { value: '-1' } })
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })))
    expect(ui$.confirm.peek()).toBeNull()
    const update = calls.find((call) => call.method === 'calendar.update')!.payload
    expect(update.recurrence_id).toBeUndefined()
  })

  it('deletes only this date, or nothing when cancelled', async () => {
    render(<EventEditorDialog editor={{ mode: 'edit', item }} />)
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Delete' })))
    await act(async () => settleConfirm(false))
    expect(calls.some((call) => call.method === 'calendar.delete')).toBe(false)

    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Delete' })))
    await act(async () => settleConfirm(true))
    const remove = calls.find((call) => call.method === 'calendar.delete')!.payload
    expect(remove).toEqual({ event_id: 'standup', recurrence_id: start })
  })
})

it('leaves an end time that is not one to be corrected when the start moves', () => {
  const localeIs12 = !!new Intl.DateTimeFormat([], { hour: 'numeric' }).resolvedOptions().hour12
  hydrateSettings({ time_format: localeIs12 ? '24' : '12' })
  try {
    render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2026, 10, 20).getTime() }} />)
    const end = screen.getByLabelText<HTMLInputElement>('End time')
    fireEvent.change(end, { target: { value: '15:7' } })
    fireEvent.blur(end)
    fireEvent.change(screen.getByLabelText('Start time'), { target: { value: '14:00' } })
    expect(end.value).toBe('15:7')
    expect(end.form!.checkValidity()).toBe(false)
    fireEvent.change(end, { target: { value: '15:07' } })
    expect(end.validity.valid).toBe(true)
  } finally {
    cleanup()
    hydrateSettings({ time_format: 'system' })
  }
})

describe('guests', () => {
  let calls: { method: string; payload: any }[]
  let answers: Record<string, unknown>
  let previousGo: PropertyDescriptor | undefined
  const start = Math.floor(new Date(2026, 10, 20, 9).getTime() / 1000)
  const item: CalendarItem = {
    id: 'e1',
    key: 'e1@1',
    source: 'event',
    title: 'Review',
    notes: '',
    location: '',
    start,
    end: start + 3600,
    all_day: false,
    recurring: false,
    repeat: '',
    account: '',
    thread_id: '',
    message_id: '',
    response: '',
    alerts: null,
  }
  const account = (id: string) => ({ id, email: id, provider: 'imap', auth_type: 'password' }) as any

  beforeEach(() => {
    calls = []
    answers = { 'calendar.guestSender': { server: false, from: 'sam@example.org', account: 'sam@example.org' } }
    calendar$.calendars.set([])
    accounts$.set([account('sam@example.org'), account('sam@work.example')])
    previousGo = Object.getOwnPropertyDescriptor(window, 'go')
    ;(window as any).go = {
      main: {
        App: {
          Invoke: async (method: string, payload: unknown) => {
            calls.push({ method, payload })
            return answers[method] ?? {}
          },
        },
      },
    }
  })

  afterEach(() => {
    cleanup()
    accounts$.set([])
    if (previousGo) Object.defineProperty(window, 'go', previousGo)
    else delete (window as any).go
  })

  const saved = async (method: string) => {
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })))
    return calls.find((call) => call.method === method)?.payload
  }
  const type = (name: string, value: string) =>
    act(async () => fireEvent.change(screen.getByRole('textbox', { name }), { target: { value } }))

  it('invites from an account that can send when the usual one has to sign in again', async () => {
    accounts$.set([{ ...account('sam@example.org'), needs_reconnect: true }, account('sam@work.example')])
    render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2026, 10, 20).getTime() }} />)
    await type('Title', 'Review')
    await type('Participants', 'maya@example.com, ')
    expect((await saved('calendar.create')).send_from).toBe('sam@work.example')
  })

  it('invites people to a new event, needed or not, from the account chosen', async () => {
    render(<EventEditorDialog editor={{ mode: 'new', day: new Date(2026, 10, 20).getTime() }} />)
    expect(screen.queryByRole('textbox', { name: 'Optional participants' })).toBeNull()
    await type('Participants', '"Doe, Maya" <maya@example.com>, ')
    await type('Optional participants', 'lee@example.com, maya@example.com')
    fireEvent.change(screen.getByRole('combobox', { name: 'Send invitations from' }), {
      target: { value: 'sam@work.example' },
    })
    const payload = await saved('calendar.create')
    expect(payload.guests).toEqual([
      { name: 'Doe, Maya', addr: 'maya@example.com', optional: false },
      { name: '', addr: 'lee@example.com', optional: true },
    ])
    expect(payload.send_from).toBe('sam@work.example')
  })

  it('sends an event’s guests only once they are changed', async () => {
    answers['calendar.get'] = {
      event: item,
      organizer: { name: '', addr: 'sam@example.org' },
      attendees: [{ name: '', addr: 'maya@example.com', partstat: 'accepted' }],
    }
    await act(async () => void render(<EventEditorDialog editor={{ mode: 'edit', item }} />))
    expect(screen.getByText('maya@example.com')).toBeTruthy()
    // Invited from one account already, which the event keeps.
    expect(screen.queryByRole('combobox', { name: 'Send invitations from' })).toBeNull()
    expect('guests' in (await saved('calendar.update'))).toBe(false)
    cleanup()
    calls = []
    await act(async () => void render(<EventEditorDialog editor={{ mode: 'edit', item }} />))
    await type('Optional participants', 'lee@example.com')
    expect((await saved('calendar.update')).guests).toHaveLength(2)
  })

  it('leaves the guests of someone else’s event alone', async () => {
    answers['calendar.get'] = { event: item, organized_elsewhere: true }
    await act(async () => void render(<EventEditorDialog editor={{ mode: 'edit', item }} />))
    expect(screen.queryByRole('textbox', { name: 'Participants' })).toBeNull()
  })
})
