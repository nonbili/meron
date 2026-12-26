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

/** Hours and minutes on the system's clock, 12 or 24 hours, whatever language
 * they are written in. */
export function clockOptions(): Intl.DateTimeFormatOptions {
  const { hour12 } = new Intl.DateTimeFormat([], { hour: 'numeric' }).resolvedOptions()
  return hour12
    ? { hour: 'numeric', minute: '2-digit', hour12 }
    : { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }
}
