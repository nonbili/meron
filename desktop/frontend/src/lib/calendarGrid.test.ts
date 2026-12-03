import { describe, expect, it } from 'bun:test'
import {
  droppedEventStart,
  gridRange,
  isoWeek,
  layoutDay,
  resizedEventBounds,
  rowWeekNumber,
  weekGrid,
  localInstant,
  monthGrid,
  occursOn,
  utcDate,
  utcDateValue,
} from './calendarGrid'

describe('monthGrid', () => {
  it('shows six weeks from the week the month starts in', () => {
    // October 2026 starts on a Thursday.
    const sunday = monthGrid(new Date(2026, 9, 15), 0)
    expect(sunday).toHaveLength(42)
    expect(sunday[0].getDay()).toBe(0)
    expect(sunday[0].getDate()).toBe(27)
    expect(sunday[4].getDate()).toBe(1)
    const monday = monthGrid(new Date(2026, 9, 15), 1)
    expect(monday[0].getDay()).toBe(1)
    expect(monday[3].getDate()).toBe(1)
  })

  it('covers its days with a day to spare either side', () => {
    const days = monthGrid(new Date(2026, 9, 1))
    const { from, to } = gridRange(days)
    expect(from).toBe(days[0].getTime() / 1000 - 86_400)
    expect(to).toBe(new Date(2026, 10, 8).getTime() / 1000 + 86_400)
  })
})

describe('occursOn', () => {
  it('places an all-day item on its UTC dates, end exclusive', () => {
    const item = { start: utcDate('2026-10-05'), end: utcDate('2026-10-07'), all_day: true }
    expect(occursOn(item, new Date(2026, 9, 4))).toBe(false)
    expect(occursOn(item, new Date(2026, 9, 5))).toBe(true)
    expect(occursOn(item, new Date(2026, 9, 6))).toBe(true)
    expect(occursOn(item, new Date(2026, 9, 7))).toBe(false)
    expect(utcDateValue(item.start)).toBe('2026-10-05')
  })

  it('places a timed item on every local day it touches', () => {
    const start = localInstant('2026-10-05', '22:00')
    const overnight = { start, end: start + 4 * 3600, all_day: false }
    expect(occursOn(overnight, new Date(2026, 9, 5))).toBe(true)
    expect(occursOn(overnight, new Date(2026, 9, 6))).toBe(true)
    expect(occursOn(overnight, new Date(2026, 9, 7))).toBe(false)
    // Ending at midnight does not reach the next day; an instant has one day.
    const toMidnight = { start, end: localInstant('2026-10-06', '00:00'), all_day: false }
    expect(occursOn(toMidnight, new Date(2026, 9, 6))).toBe(false)
    const instant = { start, end: start, all_day: false }
    expect(occursOn(instant, new Date(2026, 9, 5))).toBe(true)
    expect(occursOn(instant, new Date(2026, 9, 6))).toBe(false)
  })
})

describe('droppedEventStart', () => {
  it('moves a multi-day all-day event from the date grabbed across a month boundary', () => {
    const event = { start: utcDate('2026-10-30'), end: utcDate('2026-11-02'), all_day: true }
    expect(droppedEventStart(event, new Date(2026, 9, 31), new Date(2026, 10, 3))).toBe(utcDate('2026-11-02'))
  })

  it('keeps the continuation of an overnight event under the dropped hour', () => {
    const start = localInstant('2026-10-05', '22:00')
    const event = { start, end: localInstant('2026-10-06', '02:00'), all_day: false }
    expect(droppedEventStart(event, new Date(2026, 9, 6), new Date(2026, 9, 8), 9)).toBe(
      localInstant('2026-10-08', '07:00'),
    )
  })

  it('keeps the hour grabbed under the dropped hour', () => {
    const event = {
      start: localInstant('2026-10-05', '08:00'),
      end: localInstant('2026-10-05', '11:45'),
      all_day: false,
    }
    const day = new Date(2026, 9, 5)
    expect(droppedEventStart(event, day, day, 9, 10)).toBe(localInstant('2026-10-05', '07:00'))
    expect(droppedEventStart(event, day, day, 10, 10)).toBe(event.start)
    expect(droppedEventStart(event, day, new Date(2026, 9, 6), 1, 10)).toBe(localInstant('2026-10-05', '23:00'))
  })

  it('keeps the hour grabbed of a continuation under the dropped hour', () => {
    const event = {
      start: localInstant('2026-10-05', '22:00'),
      end: localInstant('2026-10-06', '04:00'),
      all_day: false,
    }
    expect(droppedEventStart(event, new Date(2026, 9, 6), new Date(2026, 9, 8), 9, 2)).toBe(
      localInstant('2026-10-08', '05:00'),
    )
  })
})

describe('layoutDay', () => {
  const at = (date: string, time: string) => localInstant(date, time)
  const event = (id: string, from: string, to: string, date = '2026-10-05', endDate = date) => ({
    id,
    start: at(date, from),
    end: at(endDate, to),
    all_day: false,
  })
  const day = new Date(2026, 9, 5)
  const placed = (items: ReturnType<typeof event>[]) =>
    Object.fromEntries(
      layoutDay(items, day).map((slot) => [slot.item.id, [slot.top, slot.bottom, slot.column, slot.columns]]),
    )

  it('spans each item from its start to its end', () => {
    expect(placed([event('a', '09:15', '11:45')])).toEqual({ a: [555, 705, 0, 1] })
  })

  it('cuts an overnight item at the edges of the day and leaves all-day ones out', () => {
    const items = [
      event('late', '22:00', '02:00', '2026-10-05', '2026-10-06'),
      event('early', '23:00', '07:30', '2026-10-04', '2026-10-05'),
      { id: 'all', start: utcDate('2026-10-05'), end: utcDate('2026-10-06'), all_day: true },
    ]
    expect(placed(items)).toEqual({ early: [0, 450, 0, 1], late: [1320, 1440, 0, 1] })
  })

  it('gives a brief item room for its title', () => {
    expect(placed([event('a', '10:00', '10:00')])).toEqual({ a: [600, 630, 0, 1] })
    expect(placed([event('b', '23:59', '23:59')])).toEqual({ b: [1410, 1440, 0, 1] })
  })

  it('shares the width among overlapping items only', () => {
    const items = [
      event('a', '09:00', '11:00'),
      event('b', '10:00', '12:00'),
      event('c', '11:00', '12:00'),
      event('d', '13:00', '14:00'),
    ]
    expect(placed(items)).toEqual({
      a: [540, 660, 0, 2],
      b: [600, 720, 1, 2],
      c: [660, 720, 0, 2],
      d: [780, 840, 0, 1],
    })
  })
})

describe('isoWeek', () => {
  it('numbers weeks from the one holding the first Thursday', () => {
    expect(isoWeek(new Date(2026, 0, 1))).toBe(1) // Thursday
    expect(isoWeek(new Date(2026, 11, 2))).toBe(49)
    // 2027 begins on a Friday: its first days are week 53 of 2026.
    expect(isoWeek(new Date(2027, 0, 1))).toBe(53)
    expect(isoWeek(new Date(2027, 0, 4))).toBe(1)
    // A Sunday ends its ISO week.
    expect(isoWeek(new Date(2026, 10, 29))).toBe(48)
  })

  it('labels a row by the ISO week most of it falls in, whatever day it starts on', () => {
    // Sunday 29 November 2026 to Saturday 5 December: week 49 from Monday on.
    expect(rowWeekNumber(weekGrid(new Date(2026, 11, 2), 0))).toBe(49)
    expect(rowWeekNumber(weekGrid(new Date(2026, 11, 2), 1))).toBe(49)
    expect(rowWeekNumber(weekGrid(new Date(2026, 11, 2), 6))).toBe(49)
  })
})

describe('resizedEventBounds', () => {
  const day = new Date(2026, 11, 2)
  const at = (hour: number, minute = 0) => new Date(2026, 11, 2, hour, minute).getTime() / 1000
  const item = { start: at(9), end: at(10), all_day: false }

  it('moves the dragged edge to the nearest quarter hour, keeping the other', () => {
    expect(resizedEventBounds(item, day, 'end', 11 * 60 + 8)).toEqual({ start: at(9), end: at(11, 15) })
    expect(resizedEventBounds(item, day, 'start', 8 * 60 + 22)).toEqual({ start: at(8, 15), end: at(10) })
  })

  it('keeps at least one step between the edges', () => {
    expect(resizedEventBounds(item, day, 'end', 8 * 60)).toEqual({ start: at(9), end: at(9, 15) })
    expect(resizedEventBounds(item, day, 'start', 12 * 60)).toEqual({ start: at(9, 45), end: at(10) })
  })

  it('leaves an edge where it was rather than cross midnight for the minimum length', () => {
    const late = { start: at(23, 55), end: at(23, 59), all_day: false }
    expect(resizedEventBounds(late, day, 'end', 24 * 60)).toEqual({ start: late.start, end: late.end })
    const early = { start: at(0, 1), end: at(0, 5), all_day: false }
    expect(resizedEventBounds(early, day, 'start', 0)).toEqual({ start: early.start, end: early.end })
  })

  it('stays within the day', () => {
    expect(resizedEventBounds(item, day, 'end', 30 * 60).end).toBe(new Date(2026, 11, 3).getTime() / 1000)
    expect(resizedEventBounds(item, day, 'start', -90).start).toBe(at(0))
  })
})
