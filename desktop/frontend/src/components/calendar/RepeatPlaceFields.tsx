import { Plus, X } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import {
  NTHS,
  monthNames,
  nthKey,
  ruleWeekday,
  spelledOut,
  weekdayNames,
  weekdayPlace,
  type RepeatPlace,
  type RepeatRule,
  type RuleWeekday,
} from '../../lib/repeatRule'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { SelectInput } from '../field/Field'

type Mode = 'day' | 'weekdays' | 'firstBusiness' | 'lastBusiness'

const MODES: { mode: Mode; key: string }[] = [
  { mode: 'day', key: 'calendar.repeat.dayOfMonth' },
  { mode: 'weekdays', key: 'calendar.repeat.weekdayOfMonth' },
  { mode: 'firstBusiness', key: 'calendar.repeat.firstBusinessDay' },
  { mode: 'lastBusiness', key: 'calendar.repeat.lastBusinessDay' },
]

/** Several nth weekdays are enough for any schedule said in words. */
const MAX_WEEKDAYS = 6

function modeOf(place: RepeatPlace): Mode {
  if (place.kind === 'business') return place.nth === 1 ? 'firstBusiness' : 'lastBusiness'
  return place.kind
}

/** Where in the month a monthly or yearly rule falls, and a yearly one's
 * month: free of the event's own first day, which moves to the first date
 * chosen here. */
export function RepeatPlaceFields({
  rule,
  first,
  order,
  onChange,
}: {
  rule: RepeatRule
  /** The series' first day, which a rule without a place falls on. */
  first: Date
  /** The weekdays, as this locale's week has them. */
  order: RuleWeekday[]
  onChange: (changes: Pick<RepeatRule, 'place' | 'month'>) => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.language.replace('_', '-')
  const names = weekdayNames(locale, 'long')
  const yearly = rule.freq === 'yearly'
  const shown = spelledOut(rule, first)
  const place = shown.place!
  const month = yearly ? shown.month : null
  // 2028 is a leap year, so 29 February is offered.
  const daysIn = (month: number | null) => (month ? new Date(2028, month, 0).getDate() : 31)

  const setPlace = (place: RepeatPlace) => onChange({ place, month })
  const setMonth = (month: number) =>
    onChange({
      month,
      place: place.kind === 'day' ? { kind: 'day', day: Math.min(place.day, daysIn(month)) } : place,
    })
  const setMode = (mode: Mode) => {
    if (mode === 'day') setPlace({ kind: 'day', day: Math.min(first.getDate(), daysIn(month)) })
    else if (mode === 'weekdays')
      setPlace({ kind: 'weekdays', days: [{ nth: weekdayPlace(first).nth, weekday: ruleWeekday(first) }] })
    else setPlace({ kind: 'business', nth: mode === 'firstBusiness' ? 1 : -1 })
  }

  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center gap-2">
        {month && (
          <SelectInput
            wrapperClassName="flex-1"
            aria-label={t('calendar.month')}
            value={String(month)}
            onChange={(event) => setMonth(Number(event.target.value))}
          >
            {monthNames(locale).map((name, index) => (
              <option key={name} value={index + 1}>
                {name}
              </option>
            ))}
          </SelectInput>
        )}
        <SelectInput
          wrapperClassName="flex-1"
          aria-label={t('calendar.repeat.repeatOn')}
          value={modeOf(place)}
          onChange={(event) => setMode(event.target.value as Mode)}
        >
          {MODES.map(({ mode, key }) => (
            <option key={mode} value={mode}>
              {t(key)}
            </option>
          ))}
        </SelectInput>
        {place.kind === 'day' && (
          <SelectInput
            aria-label={t('calendar.repeat.dayOfMonth')}
            value={String(place.day)}
            onChange={(event) => setPlace({ kind: 'day', day: Number(event.target.value) })}
          >
            {Array.from({ length: daysIn(month) }, (_, index) => (
              <option key={index + 1} value={index + 1}>
                {index + 1}
              </option>
            ))}
            <option value={-1}>{t('calendar.repeat.lastDay')}</option>
          </SelectInput>
        )}
      </div>
      {place.kind === 'weekdays' && (
        <>
          {place.days.map((day, index) => {
            const change = (changes: Partial<typeof day>) =>
              setPlace({ ...place, days: place.days.map((d, at) => (at === index ? { ...d, ...changes } : d)) })
            const label = t('calendar.repeat.nthWeekday', { nth: t(nthKey(day.nth)), weekday: names[day.weekday] })
            return (
              <div key={index} role="group" aria-label={label} className="flex items-center gap-2">
                <SelectInput
                  wrapperClassName="flex-1"
                  aria-label={t('calendar.repeat.repeatOn')}
                  value={String(day.nth)}
                  onChange={(event) => change({ nth: Number(event.target.value) })}
                >
                  {NTHS.map((nth) => (
                    <option key={nth} value={nth}>
                      {t(nthKey(nth))}
                    </option>
                  ))}
                </SelectInput>
                <SelectInput
                  wrapperClassName="flex-1"
                  aria-label={t('calendar.repeat.weekdayOfMonth')}
                  value={String(day.weekday)}
                  onChange={(event) => change({ weekday: Number(event.target.value) as RuleWeekday })}
                >
                  {order.map((weekday) => (
                    <option key={weekday} value={weekday}>
                      {names[weekday]}
                    </option>
                  ))}
                </SelectInput>
                {place.days.length > 1 && (
                  <IconButton
                    icon={X}
                    size="sm"
                    label={`${t('buttons.delete')}: ${label}`}
                    onClick={() => setPlace({ ...place, days: place.days.filter((_, at) => at !== index) })}
                  />
                )}
              </div>
            )
          })}
          {place.days.length < MAX_WEEKDAYS && (
            <div>
              <Button
                variant="ghost"
                size="sm"
                leftIcon={Plus}
                onClick={() => {
                  // The same weekday again, at a place not taken yet.
                  const { weekday } = place.days[place.days.length - 1]
                  const taken = place.days.filter((day) => day.weekday === weekday).map((day) => day.nth)
                  const nth = NTHS.find((nth) => !taken.includes(nth)) ?? 1
                  setPlace({ ...place, days: [...place.days, { nth, weekday }] })
                }}
              >
                {t('calendar.repeat.addWeekday')}
              </Button>
            </div>
          )}
        </>
      )}
    </div>
  )
}
