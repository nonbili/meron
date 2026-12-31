import i18n from './i18n'

const language = (tag: string) => tag.split(/[-_]/)[0].toLowerCase()

/** The locale dates and times are written in: the system's while it speaks the
 * app's language, which keeps its region's order of day and month, and the
 * app's language otherwise. */
export function dateLocale(): string {
  const system = new Intl.DateTimeFormat().resolvedOptions().locale
  const app = i18n.language.replace('_', '-')
  return language(system) === language(app) ? system : app
}

/** 'system' goes by the desktop's clock where it is known, else the locale's. */
export type TimeFormat = 'system' | '12' | '24'
export const TIME_FORMATS: TimeFormat[] = ['system', '12', '24']

let timeFormat: TimeFormat = 'system'
let systemHour24: boolean | null = null

function changeClock(change: () => void) {
  const before = usesHour12()
  change()
  if (usesHour12() !== before) i18n.refresh()
}

/** Mirrors the setting (see states/settings). */
export const setTimeFormat = (format: TimeFormat) => changeClock(() => (timeFormat = format))

/** The desktop's own choice, or null where the backend can't tell. */
export const setSystemHour24 = (hour24: boolean | null) => changeClock(() => (systemHour24 = hour24))

function usesHour12(): boolean {
  if (timeFormat !== 'system') return timeFormat === '12'
  if (systemHour24 !== null) return !systemHour24
  return localeUsesHour12()
}

const localeUsesHour12 = () => !!new Intl.DateTimeFormat([], { hour: 'numeric' }).resolvedOptions().hour12

/** Whether the clock is the locale's own, which is all the webview's own time
 * fields can show. */
export const isLocaleClock = () => usesHour12() === localeUsesHour12()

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
  return date.toLocaleString(dateLocale(), {
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
    ...clockOptions(),
    second: '2-digit',
  })
}
