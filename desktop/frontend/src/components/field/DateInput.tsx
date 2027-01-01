import { ChevronLeft, ChevronRight } from 'lucide-react'
import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import type { CSSProperties } from 'react'
import { createPortal, flushSync } from 'react-dom'
import { dateValue, monthGrid, parseDateValue, sameDay, sameMonth } from '../../lib/calendarGrid'
import {
  dateLocale,
  formatDate,
  formatNumericDate,
  isLocaleCalendar,
  isolated,
  parseDate,
  weekStartDay,
} from '../../lib/dateLocale'
import { useTranslation } from '../../lib/i18n'
import { clsx } from '../../lib/utils'
import { IconButton } from '../button/IconButton'
import { useDismissOnOutside } from '../menu/useDismissOnOutside'
import { TextInput, type TextInputProps } from './Field'
import { PICKER_POPUP_ATTRIBUTE } from './TimeInput'

const WIDTH = 232
const HEIGHT = 252

export interface DateInputProps extends Omit<TextInputProps, 'type' | 'value' | 'onChange' | 'min' | 'max'> {
  /** "YYYY-MM-DD", or '' for none. */
  value: string
  onChange: (value: string) => void
  /** The earliest date to pick. */
  min?: string
  /** A bare input that takes its look from `className` alone. */
  unstyled?: boolean
  /** Show the picker at once. */
  openOnMount?: boolean
}

/**
 * `<input type="date">`, whose look and picker follow the webview's locale. For
 * another date format or first day of the week this is a text field with a
 * month under it instead. A click opens the month and leaves focus in the field
 * for typing. Alt+Down opens it with focus in the month, where the arrows move
 * and Enter picks.
 */
export function DateInput({
  value,
  onChange,
  min,
  unstyled,
  openOnMount,
  className,
  onClick,
  onKeyDown,
  onBlur,
  ...rest
}: DateInputProps) {
  const { t } = useTranslation()
  // What is being typed, until the field is left.
  const [draft, setDraft] = useState<string | null>(null)
  // A format changed meanwhile waits for that.
  const native = isLocaleCalendar() && draft === null
  const typed = draft === null ? value : parseDate(draft)
  const tooEarly = !!typed && !!min && typed < min
  const invalid = tooEarly || (!!draft && !typed)
  const id = useId()
  const input = useRef<HTMLInputElement>(null)
  const popup = useRef<HTMLDivElement>(null)
  const grid = useRef<HTMLDivElement>(null)
  const [position, setPosition] = useState<CSSProperties | null>(null)
  const [focusGrid, setFocusGrid] = useState(false)
  const [active, setActive] = useState(() => new Date())
  const [container, setContainer] = useState<HTMLElement>(() => document.body)
  const isOpen = !!position && !native
  const saved = parseDateValue(value)
  const shown = saved ? formatNumericDate(saved) : ''
  // The day the month shows as picked: the one typed, if it is one.
  const selected = invalid ? saved : parseDateValue(typed)

  const close = () => {
    // Hand focus back from the month rather than dropping it on the body.
    if (popup.current?.contains(document.activeElement)) input.current?.focus({ preventScroll: true })
    setPosition(null)
  }

  useDismissOnOutside(
    isOpen,
    (target) => target instanceof Node && (!!input.current?.contains(target) || !!popup.current?.contains(target)),
    close,
  )

  const open = (withFocus: boolean) => {
    const rect = input.current?.getBoundingClientRect()
    if (!rect) return
    const today = new Date()
    setActive(selected ?? new Date(today.getFullYear(), today.getMonth(), today.getDate()))
    setFocusGrid(withFocus)
    // Inside a modal, so assistive tech that keeps to it still finds the month.
    setContainer(input.current?.closest<HTMLElement>('[data-dialog-surface]') ?? document.body)
    const below = window.innerHeight - rect.bottom - 8
    const fits = below >= HEIGHT || below >= rect.top - 8
    setPosition({
      left: Math.max(8, Math.min(rect.left, window.innerWidth - WIDTH - 8)),
      width: WIDTH,
      ...(fits ? { top: rect.bottom + 4 } : { bottom: window.innerHeight - rect.top + 4 }),
    })
  }

  const commit = () => {
    if (draft === null) return
    // What isn't a date to pick stays to be corrected in a form, which it keeps from
    // being submitted, as does a required field left empty. Elsewhere the field
    // goes back to its value.
    if (invalid || (!draft && rest.required)) {
      if (!input.current?.form) setDraft(null)
      return
    }
    setDraft(null)
    if (typed !== value) onChange(typed)
  }

  // A date kept for being too early is taken once it no longer is.
  useEffect(() => {
    if (draft && !invalid && document.activeElement !== input.current) commit()
  }, [invalid])

  const pick = (day: Date) => {
    const date = dateValue(day)
    if (min && date < min) return
    setDraft(null)
    onChange(date)
    close()
  }

  /** The same day `by` months away, or that month's last. */
  const turn = (by: number) =>
    setActive((day) => {
      const last = new Date(day.getFullYear(), day.getMonth() + by + 1, 0).getDate()
      return new Date(day.getFullYear(), day.getMonth() + by, Math.min(day.getDate(), last))
    })

  useLayoutEffect(() => {
    const earliest = tooEarly && min ? parseDateValue(min) : null
    input.current?.setCustomValidity(
      earliest
        ? t('calendar.dateTooEarly', { date: isolated(formatNumericDate(earliest)) })
        : invalid
          ? t('calendar.dateFormat', { date: isolated(formatNumericDate(new Date())) })
          : '',
    )
  }, [invalid, tooEarly, min, t])

  useEffect(() => {
    if (!openOnMount) return
    if (!native) {
      // After the layout around the field has settled, and the scroll that
      // focusing it may cause, which would close the month again.
      const frame = requestAnimationFrame(() => open(false))
      return () => cancelAnimationFrame(frame)
    }
    try {
      input.current?.showPicker?.()
    } catch {
      // Not every webview opens the picker from script; the field is there either way.
    }
  }, [])

  useLayoutEffect(() => {
    if (isOpen && focusGrid) grid.current?.focus()
  }, [isOpen])

  if (native) {
    const shared = {
      ...rest,
      ref: input,
      type: 'date',
      value,
      min,
      className,
      onClick,
      onKeyDown,
      onBlur,
      onChange: (event: React.ChangeEvent<HTMLInputElement>) => onChange(event.target.value),
    }
    return unstyled ? <input key="date" {...shared} /> : <TextInput key="date" {...shared} />
  }

  const shared = {
    ...rest,
    ref: input,
    type: 'text',
    autoComplete: 'off',
    spellCheck: false,
    value: draft ?? shown,
    className,
    'aria-haspopup': 'grid' as const,
    'aria-expanded': isOpen,
    'aria-controls': isOpen ? `${id}-month` : undefined,
    // Reported once the field is left or Enter is pressed: "1/06/2026" on the
    // way to "11/06/2026" is a date too.
    onChange: (event: React.ChangeEvent<HTMLInputElement>) => setDraft(event.target.value),
    onBlur: (event: React.FocusEvent<HTMLInputElement>) => {
      onBlur?.(event)
      commit()
    },
    onClick: (event: React.MouseEvent<HTMLInputElement>) => {
      onClick?.(event)
      if (!isOpen) open(false)
    },
    onKeyDown: (event: React.KeyboardEvent<HTMLInputElement>) => {
      onKeyDown?.(event)
      if (event.defaultPrevented) return
      // Before Enter submits the form, which reads the date.
      if (event.key === 'Enter' && draft !== null) flushSync(commit)
      if (event.altKey && event.key === 'ArrowDown') {
        event.preventDefault()
        if (isOpen) grid.current?.focus()
        else open(true)
      } else if (isOpen && event.key === 'Enter') {
        // Enter answers the open month, not the form around the field.
        event.preventDefault()
        event.stopPropagation()
        close()
      } else if (isOpen && event.key !== 'Escape') {
        // Typing takes over from the month.
        close()
      }
    },
  }

  const days = monthGrid(active, weekStartDay())
  const weeks = Array.from({ length: 6 }, (_, week) => days.slice(week * 7, week * 7 + 7))
  const intl = (options: Intl.DateTimeFormatOptions) =>
    new Intl.DateTimeFormat(dateLocale(), { ...options, calendar: 'gregory' })
  const weekday = intl({ weekday: 'narrow' })
  const weekdayName = intl({ weekday: 'long' })
  const today = new Date()
  const cellId = (day: Date) => `${id}-${dateValue(day)}`

  return (
    <>
      {unstyled ? (
        <input key="text" {...shared} />
      ) : (
        // The owner only knows what was reported, which is not what is being typed.
        <TextInput key="text" {...shared} invalid={rest.invalid && (draft === null || invalid)} />
      )}
      {position &&
        createPortal(
          <div
            ref={popup}
            {...{ [PICKER_POPUP_ATTRIBUTE]: '' }}
            // A press here must not start dragging the row the field sits in.
            data-no-drag=""
            className="menu-surface fixed z-[60] p-2"
            style={position}
            // Keep focus where it is, so the field's blur handlers don't see a pick as leaving.
            onMouseDown={(event) => event.preventDefault()}
          >
            <div className="flex items-center gap-1">
              <span aria-live="polite" className="min-w-0 flex-1 truncate px-1.5 text-xs font-semibold text-primary">
                {intl({ month: 'long', year: 'numeric' }).format(active)}
              </span>
              <IconButton
                label={t('calendar.previousMonth')}
                icon={ChevronLeft}
                size="sm"
                tabIndex={-1}
                onClick={() => turn(-1)}
              />
              <IconButton
                label={t('calendar.nextMonth')}
                icon={ChevronRight}
                size="sm"
                tabIndex={-1}
                onClick={() => turn(1)}
              />
            </div>
            <div
              ref={grid}
              id={`${id}-month`}
              role="grid"
              tabIndex={-1}
              aria-label={rest['aria-label']}
              aria-activedescendant={cellId(active)}
              className="group mt-1 text-center text-[0.6875rem] tabular-nums outline-none"
              onKeyDown={(event) => {
                // With focus here, bare keys are meant for the month, not the
                // app's single-key shortcuts.
                if (!event.ctrlKey && !event.metaKey && !event.altKey) event.stopPropagation()
                const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -7, ArrowDown: 7 }[event.key]
                if (step) {
                  setActive((day) => new Date(day.getFullYear(), day.getMonth(), day.getDate() + step))
                } else if (event.key === 'PageUp' || event.key === 'PageDown') {
                  turn(event.key === 'PageUp' ? -1 : 1)
                } else if (event.key === 'Enter' || event.key === ' ') {
                  pick(active)
                } else if (event.key === 'Tab') {
                  close()
                } else return
                event.preventDefault()
              }}
            >
              <div role="row" className="grid grid-cols-7 text-[0.65625rem] font-semibold text-secondary">
                {days.slice(0, 7).map((day) => (
                  <span key={day.getDay()} role="columnheader" aria-label={weekdayName.format(day)} className="py-1">
                    {weekday.format(day)}
                  </span>
                ))}
              </div>
              {weeks.map((week) => (
                <div key={week[0].getTime()} role="row" className="grid grid-cols-7">
                  {week.map((day) => {
                    const isSelected = !!selected && sameDay(day, selected)
                    const disabled = !!min && dateValue(day) < min
                    return (
                      <div
                        key={day.getTime()}
                        id={cellId(day)}
                        role="gridcell"
                        aria-label={formatDate(day, { dateStyle: 'full' })}
                        aria-selected={isSelected}
                        aria-disabled={disabled || undefined}
                        aria-current={sameDay(day, today) ? 'date' : undefined}
                        className={clsx(
                          'flex h-7 items-center justify-center rounded-lg',
                          disabled ? 'cursor-not-allowed opacity-40' : 'cursor-pointer',
                          sameDay(day, active) && 'group-focus:ring-1 group-focus:ring-accent',
                          isSelected ? 'bg-accent font-semibold text-accent-label' : !disabled && 'hover:bg-hover',
                          !isSelected &&
                            (sameDay(day, today)
                              ? 'font-semibold text-accent'
                              : sameMonth(day, active)
                                ? 'text-primary'
                                : 'text-secondary/60'),
                        )}
                        onClick={() => pick(day)}
                      >
                        {day.getDate()}
                      </div>
                    )
                  })}
                </div>
              ))}
            </div>
          </div>,
          container,
        )}
    </>
  )
}
