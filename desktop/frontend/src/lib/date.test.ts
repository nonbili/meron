import { afterEach, beforeEach, describe, expect, it, setSystemTime } from 'bun:test'
import { clockOptions } from './dateLocale'
import {
  formatDuration,
  formatEventRange,
  formatSendTime,
  formatThreadDate,
  taskIsOverdue,
  fromDateInputValue,
} from './date'

// Fixed reference: Wednesday 2026-06-10 15:30 local time.
const NOW = new Date(2026, 5, 10, 15, 30, 0)

// Epoch seconds for a local Date.
const sec = (d: Date) => Math.floor(d.getTime() / 1000)

beforeEach(() => {
  setSystemTime(NOW)
})

afterEach(() => {
  setSystemTime()
})

describe('formatThreadDate', () => {
  it('returns empty for unknown (0)', () => {
    expect(formatThreadDate(0)).toBe('')
  })

  it('formats a same-day timestamp as HH:MM', () => {
    expect(formatThreadDate(sec(new Date(2026, 5, 10, 9, 5)))).toBe(
      new Date(2026, 5, 10, 9, 5).toLocaleTimeString([], clockOptions()),
    )
  })

  it('formats yesterday as month + day', () => {
    expect(formatThreadDate(sec(new Date(2026, 5, 9, 9, 0)))).toMatch(/Jun 9/)
  })

  it('formats earlier this week as month + day', () => {
    // Monday 2026-06-08, two days before the fixed "now".
    expect(formatThreadDate(sec(new Date(2026, 5, 8, 9, 0)))).toMatch(/Jun 8/)
  })

  it('formats older dates as month + day', () => {
    expect(formatThreadDate(sec(new Date(2026, 4, 1, 9, 0)))).toMatch(/May 1/)
  })

  it('includes the year for prior-year dates', () => {
    expect(formatThreadDate(sec(new Date(2025, 11, 31, 9, 0)))).toMatch(/2025/)
  })
})

describe('taskIsOverdue', () => {
  it('only marks dates before today overdue', () => {
    expect(taskIsOverdue(fromDateInputValue('2026-06-09'))).toBe(true)
    expect(taskIsOverdue(fromDateInputValue('2026-06-10'))).toBe(false)
    expect(taskIsOverdue(fromDateInputValue('2026-06-11'))).toBe(false)
    expect(taskIsOverdue(0)).toBe(false)
  })

  it('becomes overdue at the next local midnight', () => {
    const due = fromDateInputValue('2026-03-08')
    expect(taskIsOverdue(due, new Date(2026, 2, 8, 23, 59, 59).getTime())).toBe(false)
    expect(taskIsOverdue(due, new Date(2026, 2, 9).getTime())).toBe(true)
  })
})

describe('formatEventRange', () => {
  it('an all-day event shows its UTC dates whatever the local zone', () => {
    const christmasEve = Date.UTC(2026, 11, 24) / 1000
    const oneDay = formatEventRange(christmasEve, christmasEve + 86_400, true)
    expect(oneDay).toMatch(/\b24\b/)
    expect(oneDay).not.toMatch(/\b25\b/)
    const twoDays = formatEventRange(christmasEve, christmasEve + 2 * 86_400, true)
    expect(twoDays).toMatch(/\b24\b/)
    expect(twoDays).toMatch(/\b25\b/)
    expect(twoDays).not.toMatch(/\b26\b/)
  })

  it('a timed event spans its start and end, and an unknown start shows nothing', () => {
    const start = new Date(2026, 9, 22, 10, 0).getTime() / 1000
    const range = formatEventRange(start, start + 3600, false)
    expect(range).toMatch(/\b10:00\b/)
    expect(range).toMatch(/\b11:00\b/)
    expect(formatEventRange(start, start, false)).not.toMatch(/[–-]\s*\d/)
    expect(formatEventRange(0, 0, false)).toBe('')
  })
})

// An explicit midnight is a timed deadline; a date-only deadline lasts all day.
describe('task due times', () => {
  it('round-trips midnight and a chosen local time', async () => {
    const { taskDueAt, taskDueTime } = await import('./date')
    const midnight = taskDueAt('2026-06-10', '00:00')
    expect(midnight).toBe(fromDateInputValue('2026-06-10'))
    expect(taskDueTime(midnight, true)).toBe('00:00')
    expect(taskDueTime(midnight, false)).toBe('')
    const at = taskDueAt('2026-06-10', '14:35')
    expect(taskDueTime(at, true)).toBe('14:35')
    expect(taskDueAt('2026-06-10', '')).toBe(midnight)
    expect(taskDueAt('', '14:35')).toBe(0)
  })

  it('marks a timed task overdue immediately after its deadline', async () => {
    const { taskDueAt } = await import('./date')
    const due = taskDueAt('2026-06-10', '14:35')
    expect(taskIsOverdue(due, due * 1000, true)).toBe(false)
    expect(taskIsOverdue(due, (due + 1) * 1000, true)).toBe(true)
    expect(taskIsOverdue(due, (due + 1) * 1000, false)).toBe(false)
  })
})

describe('formatSendTime', () => {
  const labels = { today: 'Today', tomorrow: 'Tomorrow' }
  const at = (date: Date, compact = false) => formatSendTime(sec(date), labels, compact)
  const time = (date: Date) => date.toLocaleTimeString([], clockOptions())

  it('names today and tomorrow', () => {
    const today = new Date(2026, 5, 10, 16, 30)
    const tomorrow = new Date(2026, 5, 11, 9, 0)
    expect(at(today)).toBe(`Today, ${time(today)}`)
    expect(at(today, true)).toBe(time(today))
    expect(at(tomorrow)).toBe(`Tomorrow, ${time(tomorrow)}`)
    expect(at(tomorrow, true)).toBe(`Tomorrow, ${time(tomorrow)}`)
  })

  it('leaves out the year until it changes', () => {
    const later = new Date(2026, 11, 14, 9, 0)
    const day = later.toLocaleDateString([], { month: 'short', day: 'numeric' })
    const weekday = later.toLocaleDateString([], { weekday: 'short' })
    expect(at(later)).toBe(`${weekday}, ${day}, ${time(later)}`)
    expect(at(later, true)).toBe(`${day}, ${time(later)}`)
    const nextYear = new Date(2027, 0, 4, 9, 0)
    expect(at(nextYear, true)).toBe(
      nextYear.toLocaleDateString([], { month: 'short', day: 'numeric', year: 'numeric' }),
    )
  })

  it('returns empty for unknown (0)', () => {
    expect(formatSendTime(0, labels)).toBe('')
  })
})

describe('formatDuration', () => {
  it('counts days, hours and minutes, leaving out what is zero', () => {
    expect(formatDuration(0, 5400, false)).toBe('1 hr 30 min')
    expect(formatDuration(0, 3 * 86_400, true)).toBe('3 days')
  })

  it('says nothing for an instant or a single whole day', () => {
    expect(formatDuration(100, 100, false)).toBe('')
    expect(formatDuration(0, 86_400, true)).toBe('')
  })
})
