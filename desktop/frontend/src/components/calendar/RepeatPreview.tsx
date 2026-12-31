import { useTranslation } from '../../lib/i18n'
import { describeRepeat, skipsDates, spelledOut, upcomingDates, type RepeatRule } from '../../lib/repeatRule'

const PREVIEW_DATES = 4

/** What a repeat comes to: the rule in words, its next dates, and whether
 * some months or years are left out. `first` is the series' first day. */
export function RepeatPreview({ rule, first }: { rule: RepeatRule; first: Date }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.language.replace('_', '-')
  const now = new Date()
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate())
  const dates = upcomingDates(rule, first, PREVIEW_DATES, today > first ? today : first)
  const format = new Intl.DateTimeFormat(locale, { dateStyle: 'medium' })
  return (
    <div role="status" className="flex flex-col gap-1 text-xs text-secondary">
      <span>{describeRepeat(spelledOut(rule, first), t, locale)}</span>
      {dates.length > 0 && (
        <span>{t('calendar.repeat.upcoming', { dates: dates.map((date) => format.format(date)).join(' · ') })}</span>
      )}
      {skipsDates(rule, first) && <span>{t('calendar.repeat.skipsDates')}</span>}
    </div>
  )
}
