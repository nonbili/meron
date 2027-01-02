import { useId, useMemo, useState } from 'react'
import { dateValue, parseDateValue } from '../../lib/calendarGrid'
import { formatDate, isLocaleCalendar, weekStartDay } from '../../lib/dateLocale'
import { useTranslation } from '../../lib/i18n'
import {
  MAX_COUNT,
  MAX_INTERVAL,
  firstDate,
  formatRepeat,
  initialRule,
  parseRepeat,
  ruleWeekday,
  weekdayNames,
  withFreq,
  type RepeatEnd,
  type RepeatFreq,
  type RepeatRule,
  type RuleWeekday,
} from '../../lib/repeatRule'
import { clsx } from '../../lib/utils'
import { Button } from '../button/Button'
import { DateInput } from '../field/DateInput'
import { SelectInput, TextInput } from '../field/Field'
import { Dialog } from '../dialog/Dialog'
import { Form } from '../field/Form'
import { RepeatPlaceFields } from './RepeatPlaceFields'
import { RepeatPreview } from './RepeatPreview'

const UNITS: { freq: RepeatFreq; key: string }[] = [
  { freq: 'daily', key: 'calendar.repeat.unitDays' },
  { freq: 'weekly', key: 'calendar.repeat.unitWeeks' },
  { freq: 'monthly', key: 'calendar.repeat.unitMonths' },
  { freq: 'yearly', key: 'calendar.repeat.unitYears' },
]

/** Every N days, weeks, months or years: on which weekdays, on which day of
 * the month, and until when. Done hands back the rule as the core keeps it
 * (a plain choice when it says no more), and the first day it falls on:
 * `startDate`, the event's own (`YYYY-MM-DD`), or the next that the rule has. */
export function CustomRepeatDialog({
  value,
  startDate,
  onDone,
  onClose,
}: {
  value: string
  startDate: string
  onDone: (repeat: string, startDate: string) => void
  onClose: () => void
}) {
  const { t, i18n } = useTranslation()
  const id = useId()
  const locale = i18n.language.replace('_', '-')
  const first = useMemo(() => parseDateValue(startDate) ?? new Date(), [startDate])
  const startWeekday = ruleWeekday(first)
  // The series' first day is always one of a weekly rule's: RFC 5545 leaves a
  // start the rule does not match to each client to read its own way.
  // The week the picker shows, Monday 0: an every-other-week rule made here
  // skips the weeks as they are shown. A rule that already has days keeps
  // its own week start.
  const weekStart = ((weekStartDay() + 6) % 7) as RuleWeekday
  const [rule, setRule] = useState(() => {
    const own = parseRepeat(value)
    const rule = initialRule(value, first)
    if (!own?.weekdays.length) rule.weekStart = weekStart
    if (rule.freq === 'weekly' && !rule.weekdays.includes(startWeekday)) rule.weekdays.push(startWeekday)
    return rule
  })
  // What the number fields hold while being typed, which may be empty.
  const [intervalText, setIntervalText] = useState(String(rule.interval))
  const [countText, setCountText] = useState(rule.end.kind === 'count' ? String(rule.end.count) : '10')
  const [untilText, setUntilText] = useState(rule.end.kind === 'until' ? rule.end.date : startDate)

  const update = (changes: Partial<RepeatRule>) => setRule((current) => ({ ...current, ...changes }))
  const setFreq = (freq: RepeatFreq) => setRule((current) => withFreq(current, freq, first))

  const order = Array.from({ length: 7 }, (_, index) => ((weekStart + index) % 7) as RuleWeekday)
  const narrow = weekdayNames(locale, 'narrow')
  const long = weekdayNames(locale, 'long')

  const interval = Number(intervalText)
  const count = Number(countText)
  const intervalValid = Number.isInteger(interval) && interval >= 1 && interval <= MAX_INTERVAL
  const end: RepeatEnd =
    rule.end.kind === 'count'
      ? { kind: 'count', count }
      : rule.end.kind === 'until'
        ? { kind: 'until', date: untilText }
        : rule.end
  // The day the series starts on for the rule to have it, if any month does.
  const start = firstDate(rule, first)
  const starts = start ? dateValue(start) : startDate
  const endValid =
    end.kind === 'never' ||
    (end.kind === 'count' && Number.isInteger(count) && count >= 1 && count <= MAX_COUNT) ||
    (end.kind === 'until' && !!parseDateValue(end.date) && end.date >= starts)
  const ruleValid = !!start && intervalValid && (rule.freq !== 'weekly' || rule.weekdays.length > 0)
  const valid = ruleValid && endValid
  // A date field typed into as text holds back the form itself: what is typed
  // may be valid before it is reported.
  const endHeldBack = rule.end.kind === 'until' && !isLocaleCalendar()
  // While a field is being typed into, the summary shows what is valid of it.
  const result: RepeatRule = {
    ...rule,
    interval: intervalValid ? interval : 1,
    end: endValid ? end : { kind: 'never' },
  }

  const label = 'text-[0.6875rem] font-semibold text-secondary'
  const endOption = (kind: RepeatEnd['kind'], text: string) => (
    <label className="flex cursor-pointer items-center gap-2 text-xs text-primary">
      <input
        type="radio"
        name={`${id}-end`}
        className="accent-accent"
        checked={rule.end.kind === kind}
        onChange={() =>
          update({
            end:
              kind === 'count'
                ? { kind, count: Number(countText) || 1 }
                : kind === 'until'
                  ? { kind, date: untilText }
                  : { kind: 'never' },
          })
        }
      />
      {text}
    </label>
  )

  return (
    <Dialog onClose={onClose} aria-labelledby={`${id}-title`} className="max-w-sm p-6">
      <Form
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault()
          // React carries a submit up through the portal to the event
          // editor's own form, which would save the event.
          event.stopPropagation()
          if (valid) onDone(formatRepeat(result), starts)
        }}
      >
        <h2 id={`${id}-title`} className="text-base font-bold">
          {t('calendar.repeat.customTitle')}
        </h2>

        <div className="flex flex-col gap-1.5">
          <span className={label}>{t('calendar.repeat.repeatEvery')}</span>
          <div className="flex items-center gap-2">
            <TextInput
              type="number"
              inputMode="numeric"
              min={1}
              max={MAX_INTERVAL}
              className="w-20"
              invalid={!intervalValid}
              aria-label={t('calendar.repeat.repeatEvery')}
              value={intervalText}
              onChange={(event) => setIntervalText(event.target.value)}
            />
            <SelectInput
              wrapperClassName="flex-1"
              aria-label={t('calendar.fields.repeat')}
              value={rule.freq}
              onChange={(event) => setFreq(event.target.value as RepeatFreq)}
            >
              {UNITS.map(({ freq, key }) => (
                <option key={freq} value={freq}>
                  {t(key, { count: intervalValid ? interval : 1 })}
                </option>
              ))}
            </SelectInput>
          </div>
        </div>

        {rule.freq === 'weekly' && (
          <div className="flex flex-col gap-1.5">
            <span id={`${id}-days`} className={label}>
              {t('calendar.repeat.repeatOn')}
            </span>
            <div role="group" aria-labelledby={`${id}-days`} className="flex gap-1.5">
              {order.map((day) => {
                const on = rule.weekdays.includes(day)
                const locked = day === startWeekday
                return (
                  <button
                    key={day}
                    type="button"
                    aria-pressed={on}
                    disabled={locked}
                    aria-label={long[day]}
                    title={long[day]}
                    onClick={() =>
                      update({ weekdays: on ? rule.weekdays.filter((d) => d !== day) : [...rule.weekdays, day] })
                    }
                    className={clsx(
                      'flex size-8 cursor-pointer items-center justify-center rounded-full text-xs font-semibold transition-colors disabled:cursor-default',
                      on ? 'bg-accent text-accent-label' : 'bg-active text-secondary hover:text-primary',
                    )}
                  >
                    {narrow[day]}
                  </button>
                )
              })}
            </div>
          </div>
        )}

        {(rule.freq === 'monthly' || rule.freq === 'yearly') && (
          <RepeatPlaceFields rule={rule} first={first} order={order} onChange={update} />
        )}

        <fieldset className="flex flex-col gap-2">
          <legend className={clsx(label, 'mb-1.5')}>{t('calendar.fields.ends')}</legend>
          {endOption('never', t('calendar.repeat.endNever'))}
          <div className="flex items-center gap-3">
            <span className="w-16 shrink-0">{endOption('until', t('calendar.repeat.endOn'))}</span>
            <DateInput
              className="flex-1"
              min={starts}
              required={rule.end.kind === 'until'}
              disabled={rule.end.kind !== 'until'}
              invalid={rule.end.kind === 'until' && !endValid}
              aria-label={t('calendar.repeat.endOn')}
              value={untilText}
              onChange={setUntilText}
            />
          </div>
          <div className="flex items-center gap-3">
            <span className="w-16 shrink-0">{endOption('count', t('calendar.repeat.endAfter'))}</span>
            <TextInput
              type="number"
              inputMode="numeric"
              min={1}
              max={MAX_COUNT}
              className="w-20"
              disabled={rule.end.kind !== 'count'}
              invalid={rule.end.kind === 'count' && !endValid}
              aria-label={t('calendar.repeat.endAfter')}
              value={countText}
              onChange={(event) => setCountText(event.target.value)}
            />
            <span className="text-xs text-secondary">
              {t('calendar.repeat.occurrences', { count: Number(countText) || 1 })}
            </span>
          </div>
        </fieldset>

        {start && <RepeatPreview rule={result} first={start} />}
        {start && starts !== startDate && (
          <p className="text-xs font-medium text-primary">
            {t('calendar.repeat.startsOn', {
              date: formatDate(start, { dateStyle: 'full' }),
            })}
          </p>
        )}

        <div className="flex justify-end gap-2">
          <Button variant="secondary" onClick={onClose}>
            {t('buttons.cancel')}
          </Button>
          <Button type="submit" disabled={!ruleValid || (!endValid && !endHeldBack)}>
            {t('buttons.done')}
          </Button>
        </div>
      </Form>
    </Dialog>
  )
}
