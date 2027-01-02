import { firstDayOfWeek } from './calendarGrid'
import i18n from './i18n'

const language = (tag: string) => tag.split(/[-_]/)[0].toLowerCase()

/** The locale dates and times are written in: the system's while it speaks the
 * app's language, and otherwise the app's language, as the system's region
 * writes it where that is known, though not in its calendar: English has no
 * use for Thailand's years. Either keeps the region's order of day and month. */
export function dateLocale(): string {
  const system = systemLocale ?? new Intl.DateTimeFormat().resolvedOptions().locale
  const app = i18n.language.replace('_', '-')
  if (language(system) === language(app)) return inOwnCalendar(system)
  const region = systemLocale && new Intl.Locale(systemLocale).region
  return region && language(app) === app ? `${app}-${region}-u-ca-gregory` : app
}

/** The locale, without a calendar that is its region's but not its language's:
 * English as set up for Thailand writes 2026, where Thai writes 2569. One asked
 * for by name (`-u-ca-`) stays. */
function inOwnCalendar(locale: string): string {
  if (new Intl.DateTimeFormat(locale).resolvedOptions().calendar === 'gregory') return locale
  const { region, calendar } = new Intl.Locale(locale)
  if (!region || calendar || new Intl.Locale(`und-${region}`).maximize().language === language(locale)) return locale
  return new Intl.Locale(locale, { calendar: 'gregory' }).toString()
}

/** 'system' goes by the desktop's clock where it is known, else the locale's. */
export type TimeFormat = 'system' | '12' | '24'
export const TIME_FORMATS: TimeFormat[] = ['system', '12', '24']

/** The order of a date's numbers; 'system' writes dates the locale's way. */
export type DateFormat = 'system' | 'mdy' | 'dmy' | 'ymd'
export const DATE_FORMATS: DateFormat[] = ['system', 'mdy', 'dmy', 'ymd']

/** 0 Sunday … 6 Saturday; 'system' goes by the desktop's, else the locale's. */
export type FirstDayOfWeek = 'system' | '0' | '1' | '2' | '3' | '4' | '5' | '6'
export const FIRST_DAYS_OF_WEEK: FirstDayOfWeek[] = ['system', '1', '2', '3', '4', '5', '6', '0']

let timeFormat: TimeFormat = 'system'
let dateFormat: DateFormat = 'system'
let firstDay: FirstDayOfWeek = 'system'
let systemHour24: boolean | null = null
let systemLocale: string | null = null
let systemFirstDay: number | null = null

/** What is on screen is written again when this changes. */
const written = () => [usesHour12(), dateFormat, weekStartDay(), dateLocale()].join()

function changeDates(change: () => void) {
  const before = written()
  change()
  if (written() !== before) i18n.refresh()
}

/** These mirror the settings (see states/settings). */
export const setTimeFormat = (format: TimeFormat) => changeDates(() => (timeFormat = format))
export const setDateFormat = (format: DateFormat) => changeDates(() => (dateFormat = format))
export const setFirstDay = (day: FirstDayOfWeek) => changeDates(() => (firstDay = day))

/** The desktop's own choice, or null where the backend can't tell. */
export const setSystemHour24 = (hour24: boolean | null) => changeDates(() => (systemHour24 = hour24))

/** The desktop's region and first day of the week, or null likewise. */
export const setSystemDates = (locale: string | null, day: number | null) =>
  changeDates(() => {
    systemLocale = knownLocale(locale)
    systemFirstDay = day
  })

/** A locale the webview can write dates in, or null. */
function knownLocale(locale: string | null): string | null {
  try {
    return (locale && Intl.DateTimeFormat.supportedLocalesOf(locale)[0]) || null
  } catch {
    return null
  }
}

function usesHour12(): boolean {
  if (timeFormat !== 'system') return timeFormat === '12'
  if (systemHour24 !== null) return !systemHour24
  return localeUsesHour12(systemLocale ?? [])
}

const localeUsesHour12 = (locale: string | string[] = []) =>
  !!new Intl.DateTimeFormat(locale, { hour: 'numeric' }).resolvedOptions().hour12

/** Whether the clock is the locale's own, which is all the webview's own time
 * fields can show. */
export const isLocaleClock = () => usesHour12() === localeUsesHour12()

/** The first day of the week: 0 Sunday … 6 Saturday. */
export function weekStartDay(): number {
  if (firstDay !== 'system') return Number(firstDay)
  return systemFirstDay ?? firstDayOfWeek(systemLocale ?? undefined)
}

const NUMERIC_DATE = { year: 'numeric', month: '2-digit', day: '2-digit', calendar: 'gregory' } as const

/** The order a locale, the webview's by default, writes a date's numbers in. */
function numberOrder(locale?: string): string {
  return new Intl.DateTimeFormat(locale, NUMERIC_DATE)
    .formatToParts(new Date(2000, 0, 1))
    .filter(({ type }) => type === 'year' || type === 'month' || type === 'day')
    .map(({ type }) => type[0])
    .join('')
}

/** Whether dates and weeks are the locale's own, which is all the webview's
 * own date fields can show. */
export const isLocaleCalendar = () =>
  dateFormat === 'system' && numberOrder(dateLocale()) === numberOrder() && weekStartDay() === firstDayOfWeek()

/** A date in the chosen order of numbers, without the year on request. */
function numbers(format: Exclude<DateFormat, 'system'>, date: Date, year: boolean, utc: boolean): string {
  const pad = (value: number, length = 2) => `${value}`.padStart(length, '0')
  const y = pad(utc ? date.getUTCFullYear() : date.getFullYear(), 4)
  const m = pad((utc ? date.getUTCMonth() : date.getMonth()) + 1)
  const d = pad(utc ? date.getUTCDate() : date.getDate())
  const parts = { mdy: [m, d, y], dmy: [d, m, y], ymd: [y, m, d] }[format]
  return parts.filter((part) => year || part !== y).join(format === 'ymd' ? '-' : '/')
}

/** `date` as Intl writes `options`, but with its day, month and year in the
 * format chosen in Settings, if one is. `dateStyle` is not to be mixed with a
 * time. */
export function formatDate(date: Date, options: Intl.DateTimeFormatOptions, locale = dateLocale()): string {
  const { dateStyle, year, month, day, weekday, hour, timeZone } = options
  if (dateFormat === 'system' || !(dateStyle || (month && day)))
    return new Intl.DateTimeFormat(locale, options).format(date)
  const named = dateStyle === 'full' ? 'long' : weekday
  return [
    named && new Intl.DateTimeFormat(locale, { weekday: named, timeZone }).format(date),
    isolated(numbers(dateFormat, date, !!(dateStyle || year), timeZone === 'UTC'), locale),
    hour && new Intl.DateTimeFormat(locale, timeOf(options)).format(date),
  ]
    .filter(Boolean)
    .join(', ')
}

/** After Arabic letters, numbers joined with hyphens are laid out from the
 * right, day first. This keeps them in order. */
export const isolated = (numeric: string, locale = dateLocale()) =>
  language(locale) === 'ar' && numeric.includes('-') ? `\u2066${numeric}\u2069` : numeric

function timeOf({ hour, minute, second, hour12, hourCycle, timeZone }: Intl.DateTimeFormatOptions) {
  return { hour, minute, second, hour12, hourCycle, timeZone }
}

/** From one date to another, written as [formatDate] does. */
export function formatDateRange(from: Date, to: Date, options: Intl.DateTimeFormatOptions): string {
  if (from.getTime() === to.getTime()) return formatDate(from, options)
  if (dateFormat === 'system') {
    const format = new Intl.DateTimeFormat(dateLocale(), options)
    return format.formatRange ? format.formatRange(from, to) : `${format.format(from)} – ${format.format(to)}`
  }
  const sameDay = options.hour && from.toDateString() === to.toDateString()
  const end = sameDay ? new Intl.DateTimeFormat(dateLocale(), timeOf(options)).format(to) : formatDate(to, options)
  return `${formatDate(from, options)} – ${end}`
}

/** A day all in numbers, as a date field shows it. */
export function formatNumericDate(date: Date): string {
  return dateFormat === 'system'
    ? new Intl.DateTimeFormat(dateLocale(), NUMERIC_DATE).format(date)
    : numbers(dateFormat, date, true, false)
}

/** The "YYYY-MM-DD" of a typed date, its numbers in the order dates are shown
 * in or year first, or '' while it isn't one. */
export function parseDate(text: string): string {
  const typed = plain(text).match(/\d+/g) ?? []
  if (typed.length !== 3) return ''
  const order = typed[0].length === 4 ? 'ymd' : dateFormat === 'system' ? numberOrder(dateLocale()) : dateFormat
  const [year, month, day] = ['y', 'm', 'd'].map((part) => typed[order.indexOf(part)])
  if (!(year.length === 4 || year.length === 2) || month.length > 2 || day.length > 2) return ''
  // Two digits are the year nearest to now, up to 20 years ahead.
  const century = 2000 + Number(year) > new Date().getFullYear() + 20 ? 1900 : 2000
  const full = year.length === 2 ? century + Number(year) : Number(year)
  const date = new Date(full, Number(month) - 1, Number(day))
  // A 30 February, or a 13th month.
  if (full < 1000 || date.getMonth() !== Number(month) - 1 || date.getDate() !== Number(day)) return ''
  return `${full}-${month.padStart(2, '0')}-${day.padStart(2, '0')}`
}

/** Text as it is compared: plain digits and spaces, no case, dots or marks for
 * the writing direction. */
const plain = (text: string) =>
  text
    .normalize('NFKC')
    .replace(/[٠-٩]/g, (d) => `${d.charCodeAt(0) - 0x660}`)
    .replace(/[\u200e\u200f\u061c]/g, '')
    .toLowerCase()

/** The "HH:mm" of a time typed on either clock ("14:05", "1405", "2:05 pm",
 * "2 PM", "14 h 05"), or '' while it isn't one. */
export function parseTime(text: string, locale = dateLocale()): string {
  const typed = plain(text)
  const time = typed.match(/(\d{1,2})\s*[:.h時时시]\s*(\d{2})(?!\d)|(\d{2})(\d{2})(?!\d)|(\d{1,2})(?!\d)/)
  if (!time) return ''
  const letters = (part: string) => part.replace(/[\s.]/g, '')
  const rest = letters(typed.replace(time[0], ' '))
  // Some languages end a 24-hour time with a word of its own, as Thai's "14:05 น.",
  // which not every engine's locale data has.
  const parts24 = new Intl.DateTimeFormat(locale, {
    hour: '2-digit',
    minute: '2-digit',
    hourCycle: 'h23',
  }).formatToParts(new Date(2000, 0, 1))
  const last = parts24[parts24.length - 1]
  const ends24 = [last.type === 'literal' ? letters(plain(last.value)) : '', language(locale) === 'th' ? 'น' : '']
  const half = ends24.includes(rest) ? '' : rest
  const names = (hour: number) => {
    const parts = new Intl.DateTimeFormat(locale, { hour: 'numeric', hour12: true }).formatToParts(
      new Date(2000, 0, 1, hour),
    )
    return letters(plain(parts.find((part) => part.type === 'dayPeriod')?.value ?? ''))
  }
  const morning = ['am', 'a', names(9)].includes(half)
  const afternoon = ['pm', 'p', names(21)].includes(half)
  let hour = Number(time[1] ?? time[3] ?? time[5])
  const minutes = time[2] ?? time[4]
  if (half) {
    // Japanese starts its half days at 0.
    if (morning === afternoon || hour > 12) return ''
    hour = (hour % 12) + (afternoon ? 12 : 0)
  } else if (!minutes) {
    // A bare number may be the start of any time.
    return ''
  }
  if (hour > 23 || Number(minutes ?? 0) > 59) return ''
  return `${`${hour}`.padStart(2, '0')}:${minutes ?? '00'}`
}

/** Hours and minutes on the 12 or 24-hour clock in use, whatever language they
 * are written in. */
export function clockOptions(): Intl.DateTimeFormatOptions {
  return usesHour12()
    ? { hour: 'numeric', minute: '2-digit', hour12: true }
    : { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }
}

/** A date and time to the second, all in numbers. */
export function formatDateTime(date: Date): string {
  return formatDate(date, {
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
    ...clockOptions(),
    second: '2-digit',
  })
}
