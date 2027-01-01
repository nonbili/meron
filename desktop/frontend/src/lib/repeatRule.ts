// The repeat rules the custom repeat editor can say, as the core keeps them in
// an event's `repeat` (see meron-core/src/calendar/rrule.rs): a plain choice
// (`weekly`), or an RRULE in a fixed canonical form, so a rule saved without
// changes compares equal to the one the editor opened with.

import { formatDate } from './dateLocale'

export type RepeatFreq = 'daily' | 'weekly' | 'monthly' | 'yearly'

/** 0 Monday … 6 Sunday, as RRULE orders weekdays. */
export type RuleWeekday = 0 | 1 | 2 | 3 | 4 | 5 | 6

export type RepeatEnd = { kind: 'never' } | { kind: 'count'; count: number } | { kind: 'until'; date: string }

/** An nth weekday of a month: 1–5, or -1 for the last. */
export type NthWeekday = { nth: number; weekday: RuleWeekday }

/** Where in its month a monthly or yearly rule falls: a day (-1 the last),
 * one or more nth weekdays, or the first (1) or last (-1) business day. */
export type RepeatPlace =
  { kind: 'day'; day: number } | { kind: 'weekdays'; days: NthWeekday[] } | { kind: 'business'; nth: 1 | -1 }

export type RepeatRule = {
  freq: RepeatFreq
  interval: number
  /** A weekly rule's days. */
  weekdays: RuleWeekday[]
  /** Where in the month a monthly or yearly rule falls; null for the date
   * the series starts on. */
  place: RepeatPlace | null
  /** A yearly rule's month (1–12), always with a `place` in it. */
  month: number | null
  /** The day weeks start on, which picks the weeks an every-other-week rule
   * on several days skips; Monday, RFC 5545's default, otherwise. The editor
   * keeps it but does not offer it. */
  weekStart?: RuleWeekday
  /** `until` is the last day, `YYYY-MM-DD`. */
  end: RepeatEnd
}

export const PLAIN_REPEATS: RepeatFreq[] = ['daily', 'weekly', 'monthly', 'yearly']
export const MAX_INTERVAL = 999
export const MAX_COUNT = 999
const CODES = ['MO', 'TU', 'WE', 'TH', 'FR', 'SA', 'SU']
const BUSINESS_DAYS = 'MO,TU,WE,TH,FR'
/** The nth weekdays a rule can name, in the order the core keeps them. */
export const NTHS = [1, 2, 3, 4, 5, -1]

function sortedPlaces(days: NthWeekday[]): NthWeekday[] {
  const order = ({ nth, weekday }: NthWeekday) => NTHS.indexOf(nth) * 7 + weekday
  return [...days]
    .sort((a, b) => order(a) - order(b))
    .filter((day, at, all) => !at || order(day) !== order(all[at - 1]))
}

export function isPlainRepeat(value: string): value is RepeatFreq {
  return (PLAIN_REPEATS as string[]).includes(value)
}

/** A BYDAY within a month, as the core keeps it. */
function parsePlaces(byDay: string, setPos: string | undefined): RepeatPlace | null {
  if (setPos !== undefined) {
    if (byDay !== BUSINESS_DAYS || (setPos !== '1' && setPos !== '-1')) return null
    return { kind: 'business', nth: setPos === '1' ? 1 : -1 }
  }
  const days: NthWeekday[] = []
  for (const token of byDay.split(',')) {
    const match = /^\+?(-1|[1-5])(MO|TU|WE|TH|FR|SA|SU)$/.exec(token)
    if (!match) return null
    days.push({ nth: Number(match[1]), weekday: CODES.indexOf(match[2]) as RuleWeekday })
  }
  return { kind: 'weekdays', days: sortedPlaces(days) }
}

/** A stored repeat (plain or RRULE) as a rule, or null for none or for one
 * outside what the editor says. */
export function parseRepeat(value: string): RepeatRule | null {
  if (isPlainRepeat(value))
    return { freq: value, interval: 1, weekdays: [], place: null, month: null, end: { kind: 'never' } }
  if (!value.includes('=')) return null
  const parts = new Map<string, string>()
  for (const part of value.split(';')) {
    if (!part) continue
    const [key, val] = part.split('=')
    if (!key || val === undefined) return null
    parts.set(key.toUpperCase(), val.toUpperCase())
  }
  const freq = parts.get('FREQ')?.toLowerCase()
  if (!freq || !isPlainRepeat(freq)) return null
  const interval = Number(parts.get('INTERVAL') ?? 1)
  if (!Number.isInteger(interval) || interval < 1) return null
  const rule: RepeatRule = { freq, interval, weekdays: [], place: null, month: null, end: { kind: 'never' } }
  const byDay = parts.get('BYDAY')
  const monthDay = parts.get('BYMONTHDAY')
  const setPos = parts.get('BYSETPOS')
  const month = parts.get('BYMONTH')
  if (byDay && freq === 'weekly' && !monthDay && !setPos && !month) {
    const days = byDay.split(',').map((code) => CODES.indexOf(code))
    if (days.some((day) => day < 0)) return null
    rule.weekdays = [...new Set(days)].sort((a, b) => a - b) as RuleWeekday[]
    const weekStart = parts.get('WKST')
    if (weekStart && CODES.indexOf(weekStart) < 0) return null
    if (weekStart) rule.weekStart = CODES.indexOf(weekStart) as RuleWeekday
  } else if (byDay || monthDay || setPos || month) {
    if (freq !== 'monthly' && freq !== 'yearly') return null
    if (byDay && !monthDay) rule.place = parsePlaces(byDay, setPos)
    else if (monthDay && !byDay && !setPos && /^(-1|[1-9]|[12]\d|3[01])$/.test(monthDay))
      rule.place = { kind: 'day', day: Number(monthDay) }
    if (!rule.place || (freq === 'yearly') !== !!month) return null
    if (month) {
      if (!/^([1-9]|1[0-2])$/.test(month)) return null
      rule.month = Number(month)
    }
  }
  const count = parts.get('COUNT')
  const until = parts.get('UNTIL')
  if (count) rule.end = { kind: 'count', count: Number(count) }
  else if (until && /^\d{8}$/.test(until))
    rule.end = { kind: 'until', date: `${until.slice(0, 4)}-${until.slice(4, 6)}-${until.slice(6, 8)}` }
  else if (until) return null
  return rule
}

/** The rule as the core keeps it: a plain choice when it says no more. */
export function formatRepeat(rule: RepeatRule): string {
  const weekdays = rule.freq === 'weekly' ? rule.weekdays : []
  const month = rule.freq === 'yearly' ? rule.month : null
  const place = rule.freq === 'monthly' || month ? rule.place : null
  if (rule.interval === 1 && !weekdays.length && !place && rule.end.kind === 'never') return rule.freq
  const parts = [`FREQ=${rule.freq.toUpperCase()}`]
  if (rule.interval !== 1) parts.push(`INTERVAL=${rule.interval}`)
  if (weekdays.length)
    parts.push(
      `BYDAY=${[...weekdays]
        .sort((a, b) => a - b)
        .map((d) => CODES[d])
        .join(',')}`,
    )
  if (place && month) parts.push(`BYMONTH=${month}`)
  if (place?.kind === 'day') parts.push(`BYMONTHDAY=${place.day}`)
  if (place?.kind === 'weekdays')
    parts.push(
      `BYDAY=${sortedPlaces(place.days)
        .map(({ nth, weekday }) => `${nth}${CODES[weekday]}`)
        .join(',')}`,
    )
  if (place?.kind === 'business') parts.push(`BYDAY=${BUSINESS_DAYS}`, `BYSETPOS=${place.nth}`)
  // Written only where it picks the weeks, as the core keeps it.
  if (rule.weekStart && rule.interval > 1 && weekdays.length > 1) parts.push(`WKST=${CODES[rule.weekStart]}`)
  if (rule.end.kind === 'count') parts.push(`COUNT=${rule.end.count}`)
  if (rule.end.kind === 'until') parts.push(`UNTIL=${rule.end.date.replaceAll('-', '')}`)
  return parts.join(';')
}

/** A date's weekday, Monday 0. */
export function ruleWeekday(date: Date): RuleWeekday {
  return ((date.getDay() + 6) % 7) as RuleWeekday
}

function daysInMonth(date: Date): number {
  return new Date(date.getFullYear(), date.getMonth() + 1, 0).getDate()
}

/** Which of its weekday in the month a date is (1–5), and whether it is the
 * last of them. */
export function weekdayPlace(date: Date): { nth: number; last: boolean } {
  return { nth: Math.ceil(date.getDate() / 7), last: date.getDate() + 7 > daysInMonth(date) }
}

function onNthWeekday({ nth, weekday }: NthWeekday, date: Date): boolean {
  const place = weekdayPlace(date)
  return ruleWeekday(date) === weekday && (nth === -1 ? place.last : place.nth === nth)
}

/** Whether a date is at `place` in its month. */
function atPlace(place: RepeatPlace, date: Date): boolean {
  if (place.kind === 'day') return date.getDate() === (place.day === -1 ? daysInMonth(date) : place.day)
  if (place.kind === 'weekdays') return place.days.some((day) => onNthWeekday(day, date))
  const weekday = ruleWeekday(date)
  // The month's end day, or the business day nearest it over a weekend.
  if (place.nth === 1) return weekday < 5 && (date.getDate() === 1 || (weekday === 0 && date.getDate() <= 3))
  const left = daysInMonth(date) - date.getDate()
  return weekday < 5 && (left === 0 || (weekday === 4 && left <= 2))
}

/** A moved place, or the nearest week free if `taken` has its weekday there
 * already, so that a series keeps as many dates. A fifth is also the last. */
function freePlace({ nth, weekday }: NthWeekday, taken: NthWeekday[]): NthWeekday {
  const week = (n: number) => (n === -1 ? 5 : n)
  const isFree = (n: number) => !taken.some((day) => day.weekday === weekday && week(day.nth) === week(n))
  if (isFree(nth)) return { nth, weekday }
  const away = (n: number) => Math.abs(week(n) - week(nth))
  const [nearest = nth] = [1, 2, 3, 4, -1].filter(isFree).sort((a, b) => away(a) - away(b))
  return { nth: nearest, weekday }
}

/** A place in the month moved with its series, as the core moves it: one
 * that holds the new start already stays. */
function movedPlace(place: RepeatPlace, from: Date, to: Date): RepeatPlace {
  if (atPlace(place, to)) return place
  if (place.kind !== 'weekdays') return { kind: 'day', day: to.getDate() }
  const weekday = ruleWeekday(to)
  const { nth, last } = weekdayPlace(to)
  // A lone one is where the series starts, whatever it said.
  if (place.days.length === 1 && !onNthWeekday(place.days[0], from))
    return { kind: 'weekdays', days: [{ nth, weekday }] }
  // All of them move as far as the start does, so that any date of the series
  // dragged elsewhere is what lands there.
  // Into another month, by the weeks between if that is less: the last Thursday
  // is one week back from the first.
  const within = nth - weekdayPlace(from).nth
  const across = Math.trunc((dayNumber(to) - dayNumber(from)) / 7)
  const sameMonth = to.getFullYear() === from.getFullYear() && to.getMonth() === from.getMonth()
  const weeks = sameMonth || Math.abs(within) <= Math.abs(across) ? within : across
  const shift = weekday + 7 - ruleWeekday(from)
  // The one it starts on goes first, to where the start is.
  const days: NthWeekday[] = []
  for (const day of place.days.filter((day) => onNthWeekday(day, from)))
    days.push(freePlace({ nth: day.nth === -1 && last ? -1 : nth, weekday }, days))
  for (const day of place.days.filter((day) => !onNthWeekday(day, from))) {
    const moved = day.nth + weeks
    const place = {
      nth: day.nth === -1 || moved > 5 ? -1 : Math.max(moved, 1),
      weekday: ((day.weekday + shift) % 7) as RuleWeekday,
    }
    days.push(freePlace(place, days))
  }
  if (!days.some((day) => onNthWeekday(day, to))) days.push({ nth, weekday })
  return { kind: 'weekdays', days: sortedPlaces(days) }
}

function addDays(date: Date, days: number): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate() + days)
}

/** Days since 1970, of a date as the calendar names it. */
function dayNumber(date: Date): number {
  return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / 86_400_000
}

/** Whether a series starting on `first` falls on `date`, its end aside. */
function fallsOn(rule: RepeatRule, first: Date, date: Date): boolean {
  if (rule.freq === 'daily') return (dayNumber(date) - dayNumber(first)) % rule.interval === 0
  if (rule.freq === 'weekly') {
    // 1 January 1970 was a Thursday.
    const week = (day: Date) => Math.floor((dayNumber(day) + 3 - (rule.weekStart ?? 0)) / 7)
    const days = rule.weekdays.length ? rule.weekdays : [ruleWeekday(first)]
    return days.includes(ruleWeekday(date)) && (week(date) - week(first)) % rule.interval === 0
  }
  const years = date.getFullYear() - first.getFullYear()
  const months = years * 12 + date.getMonth() - first.getMonth()
  if ((rule.freq === 'yearly' ? years : months) % rule.interval !== 0) return false
  if (rule.freq === 'yearly' && date.getMonth() + 1 !== (rule.month ?? first.getMonth() + 1)) return false
  return atPlace(rule.place ?? { kind: 'day', day: first.getDate() }, date)
}

/** How far ahead a rule's dates are looked for. */
const LOOK_AHEAD_DAYS = 366 * 40

/** The first date on or after `from` the rule can start on, or null for one
 * no month has (31 April): RFC 5545 leaves a start its rule leaves out to
 * each client to read its own way, so the editor never makes one. */
export function firstDate(rule: RepeatRule, from: Date): Date | null {
  // Every start is one of the rule's own but at a place in the month.
  const place = rule.freq === 'monthly' || (rule.freq === 'yearly' && rule.month) ? rule.place : null
  if (!place) return from
  // A fifth weekday in February can be 28 years off.
  for (let ahead = 0; ahead <= LOOK_AHEAD_DAYS; ahead++) {
    const date = addDays(from, ahead)
    if (rule.freq === 'yearly' && date.getMonth() + 1 !== rule.month) continue
    if (atPlace(place, date)) return date
  }
  return null
}

/** The next dates, at most `limit`, of a series starting on `first`, from
 * `after` on. Dates of its own that a saved series skips are not known here. */
export function upcomingDates(rule: RepeatRule, first: Date, limit: number, after = first): Date[] {
  const dates: Date[] = []
  const until = rule.end.kind === 'until' ? rule.end.date.replaceAll('-', '') : ''
  const last = Math.max(dayNumber(after) - dayNumber(first), 0) + LOOK_AHEAD_DAYS
  let seen = 0
  for (let ahead = 0; ahead <= last && dates.length < limit; ahead++) {
    const date = addDays(first, ahead)
    if (until && dateCode(date) > until) break
    if (!fallsOn(rule, first, date)) continue
    if (rule.end.kind === 'count' && ++seen > rule.end.count) break
    if (dayNumber(date) >= dayNumber(after)) dates.push(date)
  }
  return dates
}

/** `YYYYMMDD`, as UNTIL has it. */
function dateCode(date: Date): string {
  return String(date.getFullYear() * 10_000 + (date.getMonth() + 1) * 100 + date.getDate()).padStart(8, '0')
}

/** Whether some months or years have no such date (a 31st, 29 February, a
 * fifth Friday), and so are skipped. */
export function skipsDates(rule: RepeatRule, first: Date): boolean {
  if (rule.freq !== 'monthly' && rule.freq !== 'yearly') return false
  const place = rule.place ?? { kind: 'day' as const, day: first.getDate() }
  if (place.kind === 'weekdays') return place.days.some(({ nth }) => nth === 5)
  if (place.kind !== 'day') return false
  if (rule.freq === 'yearly') return place.day === 29 && (rule.month ?? first.getMonth() + 1) === 2
  return place.day > 28
}

/** A stored repeat moved with its series, from starting on `from` to `to`
 * (local midnights): weekly days move by as many days, a place in the month
 * becomes the new start's, as the core moves an existing series'. One that has
 * not moved is left as it is, even if its rule leaves its start out. */
export function alignRepeat(value: string, from: Date, to: Date): string {
  const rule = isPlainRepeat(value) ? null : parseRepeat(value)
  if (!rule || dayNumber(from) === dayNumber(to)) return value
  const weekday = ruleWeekday(to)
  if (rule.freq === 'weekly' && rule.weekdays.length) {
    const shift = (((Math.round((to.getTime() - from.getTime()) / 86_400_000) % 7) + 7) % 7) as number
    const days = new Set(rule.weekdays.map((day) => ((day + shift) % 7) as RuleWeekday))
    // The weeks move with the days, so an every-other-week rule keeps the
    // same weeks.
    if (rule.interval > 1 && rule.weekdays.length > 1)
      rule.weekStart = (((rule.weekStart ?? 0) + shift) % 7) as RuleWeekday
    days.add(weekday)
    rule.weekdays = [...days].sort((a, b) => a - b)
  }
  if (rule.place) rule.place = movedPlace(rule.place, from, to)
  if (rule.month) rule.month = to.getMonth() + 1
  return formatRepeat(rule)
}

/** A rule to start the custom editor from: the one given, or one repeating
 * as the plain choice does, from the event's first day. */
export function initialRule(value: string, first: Date): RepeatRule {
  const rule = parseRepeat(value) ?? parseRepeat('weekly')!
  if (rule.freq === 'weekly' && !rule.weekdays.length) rule.weekdays = [ruleWeekday(first)]
  if (rule.freq === 'monthly' && !rule.place) rule.place = { kind: 'day', day: first.getDate() }
  return rule
}

/** The rule repeating by another unit, from the event's first day on: a
 * weekly one always has that day, and a place chosen in the month is kept
 * between months and years. */
export function withFreq(rule: RepeatRule, freq: RepeatFreq, first: Date): RepeatRule {
  if (freq === 'weekly') {
    const weekday = ruleWeekday(first)
    const weekdays = rule.weekdays.includes(weekday) ? rule.weekdays : [...rule.weekdays, weekday]
    return { ...rule, freq, weekdays, month: null }
  }
  const ownDay: RepeatPlace = { kind: 'day', day: first.getDate() }
  if (freq === 'monthly') return { ...rule, freq, place: rule.place ?? ownDay, month: null }
  // Every year on the event's own date needs no saying; another day may be
  // one its month does not have, so only the end of the month is kept.
  const { place } = rule
  const kept = place && (place.kind !== 'day' || place.day === -1) ? place : null
  return { ...rule, freq, place: kept, month: freq === 'yearly' && kept ? first.getMonth() + 1 : null }
}

/** The rule with the parts it leaves to the series' first day said: "every
 * month" on the 20th is every month on day 20. */
export function spelledOut(rule: RepeatRule, first: Date): RepeatRule {
  if (rule.freq === 'weekly' && !rule.weekdays.length) return { ...rule, weekdays: [ruleWeekday(first)] }
  if ((rule.freq === 'monthly' || rule.freq === 'yearly') && !rule.place)
    return {
      ...rule,
      place: { kind: 'day', day: first.getDate() },
      month: rule.freq === 'yearly' ? first.getMonth() + 1 : null,
    }
  return rule
}

type Translate = (key: string, values?: Record<string, unknown>) => string

/** Weekday names in `locale`, Monday first. */
export function weekdayNames(locale: string, width: 'narrow' | 'short' | 'long'): string[] {
  const format = new Intl.DateTimeFormat(locale, { weekday: width, timeZone: 'UTC' })
  // 5 January 1970 was a Monday.
  return CODES.map((_, index) => format.format(new Date(Date.UTC(1970, 0, 5 + index))))
}

/** Month names in `locale`, January first. */
export function monthNames(locale: string): string[] {
  const format = new Intl.DateTimeFormat(locale, { month: 'long', timeZone: 'UTC' })
  return Array.from({ length: 12 }, (_, month) => format.format(new Date(Date.UTC(1970, month, 1))))
}

/** The word for which of its weekday in the month: "third", "last". */
export function nthKey(nth: number): string {
  return nth >= 1 && nth <= 5 ? `calendar.repeat.nth${nth}` : 'calendar.repeat.nthLast'
}

const EVERY: Record<RepeatFreq, string> = {
  daily: 'calendar.repeat.everyDays',
  weekly: 'calendar.repeat.everyWeeks',
  monthly: 'calendar.repeat.everyMonths',
  yearly: 'calendar.repeat.everyYears',
}

/** `text` with where in the month: "Every year on the fourth Thursday of
 * November". */
function describePlace(text: string, place: RepeatPlace, month: number | null, t: Translate, locale: string): string {
  if (place.kind === 'day' && place.day !== -1) {
    if (!month) return t('calendar.repeat.summaryOnMonthDay', { rule: text, day: place.day })
    // A leap year, so 29 February is a date in it.
    const date = new Intl.DateTimeFormat(locale, { month: 'long', day: 'numeric', timeZone: 'UTC' }).format(
      new Date(Date.UTC(2028, month - 1, place.day)),
    )
    return t('calendar.repeat.summaryOnDate', { rule: text, date })
  }
  if (place.kind === 'day') text = t('calendar.repeat.summaryLastDay', { rule: text })
  else if (place.kind === 'business')
    text = t(place.nth === 1 ? 'calendar.repeat.summaryFirstBusinessDay' : 'calendar.repeat.summaryLastBusinessDay', {
      rule: text,
    })
  else {
    const names = weekdayNames(locale, 'long')
    const days = sortedPlaces(place.days).map(({ nth, weekday }) =>
      t('calendar.repeat.nthWeekday', { nth: t(nthKey(nth)), weekday: names[weekday] }),
    )
    text = t('calendar.repeat.summaryOnNthWeekdays', {
      rule: text,
      days: new Intl.ListFormat(locale, { type: 'conjunction' }).format(days),
    })
  }
  return month ? t('calendar.repeat.summaryInMonth', { rule: text, month: monthNames(locale)[month - 1] }) : text
}

/** The rule in words: "Every 2 weeks on Mon, Wed, until 30 Jun 2027". */
export function describeRepeat(rule: RepeatRule, t: Translate, locale: string): string {
  let text = t(EVERY[rule.freq], { count: rule.interval })
  if (rule.freq === 'weekly' && rule.weekdays.length) {
    const names = weekdayNames(locale, 'short')
    const days = new Intl.ListFormat(locale, { style: 'short', type: 'unit' }).format(
      [...rule.weekdays].sort((a, b) => a - b).map((day) => names[day]),
    )
    text = t('calendar.repeat.summaryOnDays', { rule: text, days })
  }
  if ((rule.freq === 'monthly' || rule.freq === 'yearly') && rule.place)
    text = describePlace(text, rule.place, rule.freq === 'yearly' ? rule.month : null, t, locale)
  if (rule.end.kind === 'count') text = t('calendar.repeat.summaryCount', { rule: text, count: rule.end.count })
  if (rule.end.kind === 'until' && /^\d{4}-\d{2}-\d{2}$/.test(rule.end.date)) {
    const [year, month, day] = rule.end.date.split('-').map(Number)
    const date = formatDate(new Date(Date.UTC(year, month - 1, day)), { dateStyle: 'medium', timeZone: 'UTC' }, locale)
    text = t('calendar.repeat.summaryUntil', { rule: text, date })
  }
  return text
}
