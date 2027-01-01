import { dateLocale, formatDate } from '../../lib/dateLocale'
import { useTranslation } from '../../lib/i18n'
import { describeRepeat, skipsDates, spelledOut, upcomingDates, type RepeatRule } from '../../lib/repeatRule'

const PREVIEW_DATES = 4

/** What a repeat comes to: the rule in words, its next dates, and whether
 * some months or years are left out. `first` is the series' first day. */
export function RepeatPreview({ rule, first }: { rule: RepeatRule; first: Date }) {
  const { t } = useTranslation()
  const now = new Date()
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate())
  const dates = upcomingDates(rule, first, PREVIEW_DATES, today > first ? today : first)
  return (
    <div role="status" className="flex flex-col gap-1 text-xs text-secondary">
      <span>{describeRepeat(spelledOut(rule, first), t, dateLocale())}</span>
      {dates.length > 0 && (
        <span>
          {t('calendar.repeat.upcoming', {
            dates: dates.map((date) => formatDate(date, { dateStyle: 'medium' })).join(' · '),
          })}
        </span>
      )}
      {skipsDates(rule, first) && <span>{t('calendar.repeat.skipsDates')}</span>}
    </div>
  )
}
