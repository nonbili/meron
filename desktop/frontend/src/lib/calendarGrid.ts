// Pure helpers for the calendar's month grid. Days are local Dates at
// midnight; the core sends all-day items as UTC midnights (end exclusive) and
// timed ones as instants, so the two are placed on days differently.

const DAY_MS = 86_400_000

/** The first day of the week for the UI language: 0 Sunday … 6 Saturday. */
export function firstDayOfWeek(locale?: string): number {
  try {
    const info = new Intl.Locale(locale ?? navigator.language) as Intl.Locale & {
      weekInfo?: { firstDay: number }
      getWeekInfo?: () => { firstDay: number }
    }
    const firstDay = (info.getWeekInfo?.() ?? info.weekInfo)?.firstDay
    // Intl numbers Monday 1 … Sunday 7.
    if (firstDay) return firstDay % 7
  } catch {
    // An unknown tag, or a webview without Intl.Locale: Sunday.
  }
  return 0
}

/** The seven local dates in the week containing `day`. */
export function weekGrid(day: Date, weekStart: number): Date[] {
  const offset = (day.getDay() - weekStart + 7) % 7
  return Array.from(
    { length: 7 },
    (_, index) => new Date(day.getFullYear(), day.getMonth(), day.getDate() - offset + index),
  )
}

/** The ISO 8601 week number (1–53) of local date `day`: weeks start on
 * Monday, and week 1 is the one holding the year's first Thursday. */
export function isoWeek(day: Date): number {
  // The Thursday of this ISO week decides its year.
  const thursday = new Date(Date.UTC(day.getFullYear(), day.getMonth(), day.getDate()))
  thursday.setUTCDate(thursday.getUTCDate() + 3 - ((thursday.getUTCDay() + 6) % 7))
  const yearStart = Date.UTC(thursday.getUTCFullYear(), 0, 1)
  return Math.floor((thursday.getTime() - yearStart) / DAY_MS / 7) + 1
}

/** The ISO week number to label a row of seven days with, whichever day the
 * row starts on: its middle day always falls in the ISO week that holds most
 * of the row. */
export function rowWeekNumber(row: Date[]): number {
  return isoWeek(row[Math.min(3, row.length - 1)])
}

/** The six weeks a month view shows for `month` (any Date in it), starting on
 *  `weekStart`. Always 42 days, so the grid does not jump between months. */
export function monthGrid(month: Date, weekStart = 0): Date[] {
  const first = new Date(month.getFullYear(), month.getMonth(), 1)
  const offset = (first.getDay() - weekStart + 7) % 7
  return Array.from({ length: 42 }, (_, index) => new Date(first.getFullYear(), first.getMonth(), 1 - offset + index))
}

/** The range a grid covers, as the epoch seconds `calendar.events` takes. A
 *  day either side catches all-day items in zones east or west of UTC. */
export function gridRange(days: Date[]): { from: number; to: number } {
  const first = days[0]
  const last = days[days.length - 1]
  const end = new Date(last.getFullYear(), last.getMonth(), last.getDate() + 1)
  return { from: Math.floor((first.getTime() - DAY_MS) / 1000), to: Math.floor((end.getTime() + DAY_MS) / 1000) }
}

export type DayItem = { start: number; end: number; all_day: boolean }

/** Reschedule from the displayed day, which may be a continuation of the
 * event. A timed event dropped on `hour` moves by as many hours as the slot
 * it was dropped on is from `grabbedHour`, the slot it was taken by (its
 * first by default), so the part of it grabbed stays under the pointer. */
export function droppedEventStart(item: DayItem, from: Date, to: Date, hour?: number, grabbedHour?: number): number {
  const utcMidnight = (day: Date) => Date.UTC(day.getFullYear(), day.getMonth(), day.getDate())
  const days = (utcMidnight(to) - utcMidnight(from)) / DAY_MS
  if (item.all_day) return item.start + (days * DAY_MS) / 1000

  const start = new Date(item.start * 1000)
  const startsOnSourceDay = sameDay(start, from)
  const sourceHour = startsOnSourceDay ? start.getHours() : 0
  const grabbed = grabbedHour ?? sourceHour
  if (!days && (hour === undefined || hour === grabbed)) return item.start

  if (hour === undefined) {
    start.setDate(start.getDate() + days)
  } else if (startsOnSourceDay) {
    // On the hour, as many hours above the drop as it began above the grab.
    return new Date(to.getFullYear(), to.getMonth(), to.getDate(), hour - (grabbed - sourceHour)).getTime() / 1000
  } else {
    // A continuation begins at midnight in its column. Keep the point of the
    // event grabbed under the drop target.
    const target = new Date(to.getFullYear(), to.getMonth(), to.getDate(), hour)
    const grab = new Date(from.getFullYear(), from.getMonth(), from.getDate(), grabbed)
    return item.start + (target.getTime() - grab.getTime()) / 1000
  }
  return start.getTime() / 1000
}

/** How finely a resized event's edge snaps, in minutes. */
export const RESIZE_STEP_MINUTES = 15

/** The new bounds of a timed `item` whose `edge` was dragged to `minute`
 * (from local midnight of `day`, snapped to [RESIZE_STEP_MINUTES]). The edge
 * stays within the day and at least one step from the other edge; the edge
 * not dragged keeps its instant. */
export function resizedEventBounds(
  item: DayItem,
  day: Date,
  edge: 'start' | 'end',
  minute: number,
): { start: number; end: number } {
  const step = RESIZE_STEP_MINUTES
  const snapped = Math.min(24 * 60, Math.max(0, Math.round(minute / step) * step))
  const at = (minutes: number) =>
    new Date(day.getFullYear(), day.getMonth(), day.getDate(), 0, minutes).getTime() / 1000
  const end = Math.max(item.end, item.start)
  // Both edges stay in this day; when the minimum length would take the
  // edge out of it, the edge stays where it was.
  if (edge === 'start') {
    const start = Math.min(at(snapped), end - step * 60)
    return start < at(0) ? { start: item.start, end } : { start, end }
  }
  const moved = Math.max(at(snapped), item.start + step * 60)
  return moved > at(24 * 60) ? { start: item.start, end } : { start: item.start, end: moved }
}

/** Whether `item` happens on local day `day`. */
export function occursOn(item: DayItem, day: Date): boolean {
  if (item.all_day) {
    // The calendar date, read in UTC, against the day's own date.
    const date = Date.UTC(day.getFullYear(), day.getMonth(), day.getDate()) / 1000
    return item.start <= date && date < Math.max(item.end, item.start + 86_400)
  }
  const dayStart = day.getTime() / 1000
  const dayEnd = new Date(day.getFullYear(), day.getMonth(), day.getDate() + 1).getTime() / 1000
  if (item.end <= item.start) return item.start >= dayStart && item.start < dayEnd
  return item.start < dayEnd && item.end > dayStart
}

/** The shortest an event is drawn in a week column, in minutes, so a brief
 * or zero-length one still has room for its title. */
export const MIN_SLOT_MINUTES = 30

/** A timed item placed in a day's column: its span in minutes from the day's
 * midnight (wall clock, so a DST day still fills 24 rows), and which of the
 * side-by-side columns it takes among the items it overlaps. */
export type DaySlot<T> = { item: T; top: number; bottom: number; column: number; columns: number }

/** Lay out the timed items of `day` the way calendar apps do: each from its
 * start to its end (cut at the day's edges), and items that overlap shared
 * out across columns so none hides another. */
export function layoutDay<T extends DayItem>(items: T[], day: Date): DaySlot<T>[] {
  const minuteOf = (at: Date) => at.getHours() * 60 + at.getMinutes()
  const slots: DaySlot<T>[] = items
    .filter((item) => !item.all_day && occursOn(item, day))
    .map((item) => {
      const start = new Date(item.start * 1000)
      const end = new Date(Math.max(item.end, item.start) * 1000)
      // A late one is drawn up from midnight to its minimum height instead.
      const top = Math.min(sameDay(start, day) ? minuteOf(start) : 0, 24 * 60 - MIN_SLOT_MINUTES)
      const bottom = sameDay(end, day) ? minuteOf(end) : 24 * 60
      return { item, top, bottom: Math.min(24 * 60, Math.max(bottom, top + MIN_SLOT_MINUTES)), column: 0, columns: 1 }
    })
    .sort((a, b) => a.top - b.top || b.bottom - a.bottom)

  // Items that overlap one another, directly or through a chain, share the
  // width; each takes the leftmost column free by its start.
  let cluster: DaySlot<T>[] = []
  let columnEnds: number[] = []
  let clusterEnd = -1
  const close = () => {
    for (const slot of cluster) slot.columns = columnEnds.length
    cluster = []
    columnEnds = []
  }
  for (const slot of slots) {
    if (slot.top >= clusterEnd) close()
    let column = columnEnds.findIndex((end) => end <= slot.top)
    if (column < 0) column = columnEnds.push(slot.bottom) - 1
    else columnEnds[column] = slot.bottom
    slot.column = column
    cluster.push(slot)
    clusterEnd = Math.max(clusterEnd, slot.bottom)
  }
  close()
  return slots
}

export function sameMonth(a: Date, b: Date): boolean {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth()
}

export function sameDay(a: Date, b: Date): boolean {
  return sameMonth(a, b) && a.getDate() === b.getDate()
}

/** `<input type="date">`'s value for a local day. */
export function dateValue(day: Date): string {
  const month = `${day.getMonth() + 1}`.padStart(2, '0')
  const date = `${day.getDate()}`.padStart(2, '0')
  return `${day.getFullYear()}-${month}-${date}`
}

/** `<input type="time">`'s value for a local instant. */
export function timeValue(at: Date): string {
  return `${`${at.getHours()}`.padStart(2, '0')}:${`${at.getMinutes()}`.padStart(2, '0')}`
}

/** A date input's value as the local Date it names, or null when blank. */
export function parseDateValue(value: string): Date | null {
  const [year, month, day] = value.split('-').map(Number)
  if (!year || !month || !day) return null
  return new Date(year, month - 1, day)
}

/** The local instant a date and a time input name together, in epoch seconds. */
export function localInstant(date: string, time: string): number {
  const day = parseDateValue(date)
  if (!day) return 0
  const [hours, minutes] = time.split(':').map(Number)
  day.setHours(hours || 0, minutes || 0, 0, 0)
  return Math.floor(day.getTime() / 1000)
}

/** A date input's day as the UTC midnight the core stores all-day bounds in. */
export function utcDate(date: string): number {
  const day = parseDateValue(date)
  return day ? Date.UTC(day.getFullYear(), day.getMonth(), day.getDate()) / 1000 : 0
}

/** The date input value for an all-day bound (a UTC midnight). */
export function utcDateValue(epochSeconds: number): string {
  const at = new Date(epochSeconds * 1000)
  return dateValue(new Date(at.getUTCFullYear(), at.getUTCMonth(), at.getUTCDate()))
}
