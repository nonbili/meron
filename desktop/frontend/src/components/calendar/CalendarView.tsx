import { clockOptions, dateLocale, formatDate, formatDateRange, weekStartDay } from '../../lib/dateLocale'
import { useValue } from '@legendapp/state/react'
import {
  CalendarDays,
  Check,
  ChevronLeft,
  ChevronRight,
  HelpCircle,
  Minimize2,
  Plus,
  Repeat,
  Settings2,
  X,
} from 'lucide-react'
import { useEffect, useMemo, useRef, useState, type DragEvent, type PointerEvent as ReactPointerEvent } from 'react'
import {
  dateValue,
  droppedEventStart,
  layoutDay,
  monthGrid,
  occursOn,
  resizedEventBounds,
  rowWeekNumber,
  sameDay,
  sameMonth,
  weekGrid,
} from '../../lib/calendarGrid'
import { formatEventRange } from '../../lib/date'
import { isTentative, isUnanswered } from '../../lib/eventResponse'
import { useEscapeKey } from '../../lib/useEscapeKey'
import { settings$ } from '../../states/settings'
import { useTranslation } from '../../lib/i18n'
import { clsx } from '../../lib/utils'
import { withAlpha } from '../../lib/color'
import {
  calendar$,
  calendarOf,
  askOccurrenceScope,
  canRescheduleEvent,
  hasOwnOccurrences,
  rescheduleEvent,
  rescheduleOccurrence,
  visibleItems,
  closeCalendar,
  goToToday,
  openCalendarPanel,
  loadCalendar,
  loadSyncedCalendars,
  openCalendarItem,
  syncCalendarsInBackground,
  selectDay,
  shiftMonth,
  shiftWeek,
  type CalendarItem,
  type CalendarViewMode,
} from '../../states/calendar'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { SelectInput } from '../field/Field'
import { EventDialog } from './EventDialog'
import { CalendarFilter, CalendarList } from './CalendarFilter'
import { confirmAction, openSettingsAt } from '../../states/ui'
import { CalendarFileMenu } from './CalendarFileMenu'
import { CalendarSyncButton } from './CalendarSyncButton'
import { MiniCalendar } from './MiniCalendar'

/** How many items a day cell lists before folding the rest into "+N more". */
const VISIBLE_PER_DAY = 3

// The full calendar shows events, accepted invitations and due tasks.
export function CalendarView() {
  const { t } = useTranslation()
  const month = new Date(useValue(calendar$.month))
  const selected = new Date(useValue(calendar$.day))
  const items = useVisibleItems()
  const weekNumbers = useValue(settings$.calendarWeekNumbers)
  const editor = useValue(calendar$.editor)
  const view = useValue(calendar$.view)
  const drag = useRef<DraggedEvent | null>(null)
  const [dropTarget, setDropTarget] = useState<string | null>(null)
  const [dragged, setDragged] = useState<DraggedEvent | null>(null)
  const pending = useRef(new Set<string>())
  const week = view === 'week'
  const [expandedDay, setExpandedDay] = useState<number | null>(null)

  const weekStart = weekStartDay()
  const days = useMemo(() => monthGrid(month, weekStart), [month.getFullYear(), month.getMonth(), weekStart])
  const today = new Date()
  // System locale, like every other date in the app (see lib/date.ts).
  const weekDays = weekGrid(selected, weekStart)
  const title = new Intl.DateTimeFormat(dateLocale(), { month: 'long', year: 'numeric', calendar: 'gregory' }).format(
    month,
  )
  const weekTitle = formatDateRange(weekDays[0], weekDays[6], {
    month: 'short',
    day: 'numeric',
    year: 'numeric',
    calendar: 'gregory',
  })
  const weekdays = days
    .slice(0, 7)
    .map((day) => new Intl.DateTimeFormat(dateLocale(), { weekday: 'short' }).format(day))

  useCalendarFeed()

  useEscapeKey(() => setExpandedDay(null), expandedDay !== null && !editor)

  const jumpToToday = () => {
    setExpandedDay(null)
    goToToday()
  }

  const endDrag = () => {
    drag.current = null
    setDropTarget(null)
    setDragged(null)
  }

  const startDrag = (event: DragEvent<HTMLButtonElement>, item: CalendarItem, day: Date) => {
    if (pending.current.has(item.id)) {
      event.preventDefault()
      return
    }
    // The hour slot of the week grid the event was taken by, so it moves
    // from there rather than from its first hour.
    const column = event.currentTarget.closest<HTMLElement>('[data-week-day]')
    let hour: number | undefined
    if (column && !item.all_day) {
      const rect = column.getBoundingClientRect()
      if (rect.height > 0) {
        hour = Math.min(23, Math.max(0, Math.floor(((event.clientY - rect.top) / rect.height) * 24)))
      }
    }
    drag.current = { item, day, hour }
    event.dataTransfer.effectAllowed = 'move'
    event.dataTransfer.setData('application/x-meron-calendar-event', item.key)
    // After the drag has begun: changing the source as it starts can cancel it.
    setTimeout(() => setDragged(drag.current))
  }

  const dropProps = (day: Date, hour?: number) => {
    const key = `${day.getTime()}:${hour ?? ''}`
    const accepts = () => drag.current && (!week || drag.current.item.all_day === (hour === undefined))
    return {
      onDragOver: (event: DragEvent) => {
        if (!accepts()) return
        event.preventDefault()
        event.dataTransfer.dropEffect = 'move'
        setDropTarget(key)
      },
      onDragLeave: (event: DragEvent) => {
        if (event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget)) return
        setDropTarget((current) => (current === key ? null : current))
      },
      onDrop: async (event: DragEvent) => {
        if (!accepts() || !drag.current) return
        event.preventDefault()
        const { item, day: from, hour: grabbed } = drag.current
        endDrag()
        await reschedule(item, droppedEventStart(item, from, day, hour, grabbed), 'move')
      },
    }
  }

  /** Give `item` new bounds, the way the user asked: by dragging it whole
   * (`move`) or by one of its edges (`resize`). `end` defaults to keeping the
   * event as long as it was. */
  const reschedule = async (item: CalendarItem, start: number, action: 'move' | 'resize', end?: number) => {
    const length = item.end - item.start
    const nextEnd = end ?? start + length
    if ((start === item.start && nextEnd === item.end) || pending.current.has(item.id)) return
    pending.current.add(item.id)
    try {
      // A date already moved on its own is dragged as itself: moving the
      // series from it would leave it behind.
      if (hasOwnOccurrences(item) && (item.occurrence_changed ?? item.start !== item.occurrence)) {
        await rescheduleOccurrence(item, start, nextEnd)
        return
      }
      if (hasOwnOccurrences(item)) {
        const scope = await askOccurrenceScope(item, action === 'move' ? 'move' : 'change')
        if (scope === 'occurrence') await rescheduleOccurrence(item, start, nextEnd)
        else if (scope === 'series') await rescheduleEvent(item, start, nextEnd)
        return
      }
      if (
        item.recurring &&
        !(await confirmAction(
          action === 'move'
            ? {
                title: t('calendar.moveSeries', { defaultValue: 'Move recurring series' }),
                message: t('calendar.moveSeriesConfirm', {
                  defaultValue: 'Move every occurrence in this recurring series?',
                }),
                confirmLabel: t('buttons.move', { defaultValue: 'Move' }),
              }
            : {
                title: t('calendar.resizeSeries'),
                message: t('calendar.resizeSeriesConfirm'),
                confirmLabel: t('buttons.save'),
              },
        ))
      )
        return
      await rescheduleEvent(item, start, nextEnd)
    } finally {
      pending.current.delete(item.id)
    }
  }

  const renderChip = (item: CalendarItem, day: Date, block = false) => (
    <CalendarChip
      key={item.key}
      item={item}
      block={block}
      onDragStart={(event) => startDrag(event, item, day)}
      onDragEnd={endDrag}
    />
  )
  const changeView = (next: CalendarViewMode) => {
    setExpandedDay(null)
    endDrag()
    calendar$.view.set(next)
  }

  return (
    <section className="flex min-w-0 flex-1 flex-col bg-chats [--calendar-sidebar-width:calc(var(--spacing)*56)]">
      <header className="flex h-12 shrink-0 items-center gap-2 border-b border-border/50 bg-header/70 px-4 min-[1100px]:ps-0">
        <div className="flex min-w-0 items-center gap-2 min-[1100px]:gap-0">
          <div className="flex min-w-0 items-center gap-2 min-[1100px]:w-(--calendar-sidebar-width) min-[1100px]:shrink-0 min-[1100px]:px-4">
            <CalendarDays size={17} className="shrink-0 text-accent" />
            <h1 className="min-w-0 truncate text-sm font-semibold text-primary">{week ? weekTitle : title}</h1>
          </div>
          <Button variant="secondary" size="sm" onClick={jumpToToday}>
            {t('calendar.today')}
          </Button>
        </div>
        <div className="flex-1" />
        <div className={clsx('flex shrink-0 items-center gap-1', !week && 'min-[1100px]:hidden')}>
          <IconButton
            label={week ? t('calendar.previousWeek', { defaultValue: 'Previous week' }) : t('calendar.previousMonth')}
            icon={ChevronLeft}
            size="sm"
            onClick={() => (week ? shiftWeek(-1) : shiftMonth(-1))}
          />
          <IconButton
            label={week ? t('calendar.nextWeek', { defaultValue: 'Next week' }) : t('calendar.nextMonth')}
            icon={ChevronRight}
            size="sm"
            onClick={() => (week ? shiftWeek(1) : shiftMonth(1))}
          />
        </div>
        <SelectInput
          aria-label={t('calendar.view', { defaultValue: 'Calendar view' })}
          wrapperClassName="shrink-0"
          value={view}
          onChange={(event) => changeView(event.target.value === 'week' ? 'week' : 'month')}
        >
          <option value="month">{t('calendar.month')}</option>
          <option value="week">{t('calendar.week', { defaultValue: 'Week' })}</option>
        </SelectInput>
        <CalendarSyncButton />
        <CalendarFileMenu />
        {/* The pane beside the month lists the calendars on a wide window. */}
        <CalendarFilter className="min-[1100px]:hidden" />
        <Button
          size="sm"
          leftIcon={Plus}
          onClick={() => calendar$.editor.set({ mode: 'new', day: selected.getTime() })}
        >
          {t('calendar.newEvent')}
        </Button>
        {/* Back to the panel it was expanded from; there is no panel on a
            narrow window, where the button would only close the calendar. */}
        <IconButton
          label={t('calendar.openInSidePanel')}
          icon={Minimize2}
          size="sm"
          className="max-[900px]:hidden"
          onClick={openCalendarPanel}
        />
        <IconButton label={t('buttons.close')} icon={X} size="sm" onClick={closeCalendar} />
      </header>

      <div className="flex min-h-0 flex-1">
        <aside className="hidden w-(--calendar-sidebar-width) shrink-0 flex-col gap-3 overflow-y-auto border-r border-border/50 p-3 min-[1100px]:flex">
          <MiniCalendar
            month={month}
            days={days}
            selected={selected}
            items={items}
            onNavigate={() => setExpandedDay(null)}
          />
          <div className="flex flex-col gap-1 border-t border-border/50 pt-3">
            <h2 className="px-2 text-[0.6875rem] font-semibold text-secondary">{t('calendar.calendars')}</h2>
            <CalendarList />
            <button
              type="button"
              className="mt-1 flex items-center gap-1.5 rounded-lg px-2 py-1.5 text-left text-xs text-secondary cursor-pointer hover:bg-hover hover:text-primary"
              onClick={() => openSettingsAt('calendars', '')}
            >
              <Settings2 size={13} className="shrink-0" />
              {t('calendar.manageCalendars')}
            </button>
          </div>
        </aside>
        {week ? (
          <CalendarWeekGrid
            days={weekDays}
            today={today}
            items={items}
            renderChip={renderChip}
            dropProps={dropProps}
            dropTarget={dropTarget}
            dragged={dragged}
            weekNumbers={weekNumbers}
            onResize={(item, start, end) => reschedule(item, start, 'resize', end)}
          />
        ) : (
          <div className="flex min-w-0 flex-1 flex-col">
            <div
              className={clsx(
                'grid shrink-0 border-b border-border/50 text-[0.6875rem] font-semibold text-secondary',
                weekNumbers ? MONTH_COLUMNS_NUMBERED : 'grid-cols-7',
              )}
            >
              {weekNumbers && <div />}
              {weekdays.map((weekday, index) => (
                <div key={index} className="px-2 py-1.5 text-right">
                  {weekday}
                </div>
              ))}
            </div>

            <div
              className={clsx('grid min-h-0 flex-1 grid-rows-6', weekNumbers ? MONTH_COLUMNS_NUMBERED : 'grid-cols-7')}
            >
              {days.flatMap((day, index) => {
                const row =
                  index % 7 === 0 && weekNumbers
                    ? [<WeekNumberCell key={`w${index}`} row={days.slice(index, index + 7)} />]
                    : []
                const dayItems = items.filter((item) => occursOn(item, day))
                const expanded = expandedDay === day.getTime()
                const shown = expanded ? dayItems : dayItems.slice(0, VISIBLE_PER_DAY)
                const hidden = dayItems.length - shown.length
                const isToday = sameDay(day, today)
                const isSelected = sameDay(day, selected)
                return [
                  ...row,
                  <div
                    key={day.getTime()}
                    {...dropProps(day)}
                    title={formatDate(day, { dateStyle: 'full', calendar: 'gregory' })}
                    className={clsx(
                      'relative flex min-h-0 min-w-0 flex-col gap-0.5 border-b border-r border-border/40 p-1 cursor-pointer hover:bg-hover/40',
                      !sameMonth(day, month) && 'bg-black/[0.02] dark:bg-white/[0.02]',
                      dropTarget === `${day.getTime()}:` && 'ring-2 ring-inset ring-accent',
                    )}
                    onClick={() => {
                      setExpandedDay(null)
                      selectDay(day)
                      calendar$.editor.set({ mode: 'new', day: day.getTime() })
                    }}
                  >
                    <span
                      className={clsx(
                        'ml-auto flex h-5 min-w-5 items-center justify-center rounded-full px-1 text-[0.6875rem] font-semibold',
                        isToday
                          ? 'bg-accent text-accent-label'
                          : sameMonth(day, month)
                            ? 'text-primary'
                            : 'text-secondary/60',
                        isSelected && !isToday && 'min-[1100px]:bg-accent/15 min-[1100px]:text-accent',
                      )}
                      aria-current={isToday ? 'date' : undefined}
                    >
                      {day.getDate()}
                    </span>
                    <div
                      className={clsx(
                        'flex min-h-0 flex-col gap-0.5',
                        expanded &&
                          'absolute inset-x-0 top-0 z-10 max-h-72 overflow-y-auto rounded-lg border border-border bg-chats p-1 pt-7 shadow-xl',
                      )}
                    >
                      {shown.map((item) => renderChip(item, day))}
                      {hidden > 0 && (
                        <button
                          type="button"
                          className="truncate rounded px-1 text-left text-[0.65625rem] font-semibold text-secondary hover:bg-hover hover:text-primary cursor-pointer"
                          onClick={(event) => {
                            event.stopPropagation()
                            setExpandedDay(day.getTime())
                          }}
                        >
                          {t('common.moreCount', { count: hidden })}
                        </button>
                      )}
                    </div>
                  </div>,
                ]
              })}
            </div>
          </div>
        )}
      </div>

      {editor && <EventDialog editor={editor} />}
    </section>
  )
}

/** The week grid's hours column fits the longest label (10:00 p.m.) on a line. */
const WEEK_COLUMNS = 'grid grid-cols-[4.25rem_repeat(7,minmax(0,1fr))]'
/** The month grid with a narrow leading column for week numbers. */
const MONTH_COLUMNS_NUMBERED = 'grid-cols-[1.75rem_repeat(7,minmax(0,1fr))]'

/** A month row's ISO week number, in the column before its days. */
function WeekNumberCell({ row }: { row: Date[] }) {
  const { t } = useTranslation()
  const week = rowWeekNumber(row)
  return (
    <div
      className="border-b border-r border-border/40 pt-1.5 text-center text-[0.625rem] font-semibold tabular-nums text-secondary/70"
      title={t('calendar.weekNumberTitle', { number: week })}
    >
      {week}
    </div>
  )
}
const HOURS = Array.from({ length: 24 }, (_, hour) => hour)
/** An hour row's height in rem (h-9), which timed events are drawn against. */
const HOUR_REM = 2.25

/** An event being dragged, the day it was taken from, and in the week grid
 * the hour slot it was taken by. */
type DraggedEvent = { item: CalendarItem; day: Date; hour?: number }

function CalendarWeekGrid({
  days,
  today,
  items,
  renderChip,
  dropProps,
  dropTarget,
  dragged,
  weekNumbers,
  onResize,
}: {
  days: Date[]
  today: Date
  items: CalendarItem[]
  renderChip: (item: CalendarItem, day: Date, block?: boolean) => React.ReactNode
  dropProps: (day: Date, hour?: number) => React.HTMLAttributes<HTMLDivElement>
  dropTarget: string | null
  /** The event being dragged, and the day it was taken from: the events let
   * the hour slots under them take the drop, and where it would land is drawn
   * at its full length. */
  dragged: DraggedEvent | null
  /** Label the week with its ISO week number. */
  weekNumbers: boolean
  /** An event's edge was dragged to new bounds; resolves once saved (or not). */
  onResize: (item: CalendarItem, start: number, end: number) => Promise<void>
}) {
  const { t } = useTranslation()
  const calendars = useValue(calendar$.calendars)
  // The bounds an event is drawn at while its edge is dragged, and until
  // what was dropped is saved, so it does not spring back meanwhile.
  const [resize, setResize] = useState<{ key: string; start: number; end: number } | null>(null)
  const resizing = useRef(false)
  const heading = useRef<HTMLDivElement>(null)
  const morning = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const row = morning.current
    const scroller = row?.closest<HTMLElement>('[data-week-scroller]')
    if (row && scroller) scroller.scrollTop = row.offsetTop - (heading.current?.offsetHeight ?? 0)
  }, [])

  const drawn = resize
    ? items.map((item) => (item.key === resize.key ? { ...item, start: resize.start, end: resize.end } : item))
    : items
  const columns = days.map((day) => ({ day, items: drawn.filter((item) => occursOn(item, day)) }))
  // Where a timed event dragged over an hour slot would land, as long as it is.
  const landing = (() => {
    if (!dragged || dragged.item.all_day || !dropTarget) return null
    const [time, hour] = dropTarget.split(':')
    if (!hour) return null
    const start = droppedEventStart(dragged.item, dragged.day, new Date(Number(time)), Number(hour), dragged.hour)
    return { ...dragged.item, start, end: start + Math.max(0, dragged.item.end - dragged.item.start) }
  })()

  const beginResize = (
    event: ReactPointerEvent<HTMLDivElement>,
    item: CalendarItem,
    day: Date,
    edge: 'start' | 'end',
  ) => {
    if (event.button !== 0 || resizing.current) return
    const column = event.currentTarget.closest<HTMLElement>('[data-week-day]')
    if (!column) return
    event.preventDefault()
    event.stopPropagation()
    // The day's column holds the capture: the handle itself can go while the
    // preview redraws (an overnight event's second day, resized to midnight).
    column.setPointerCapture(event.pointerId)
    resizing.current = true
    const original = items.find((candidate) => candidate.key === item.key) ?? item
    // The edge moves as far as the pointer does from where it took hold,
    // from the event's real time: a short event is drawn taller than it is.
    // Measured within the column, so scrolling the grid meanwhile counts.
    const startY = event.clientY - column.getBoundingClientRect().top
    // In clock minutes, as the grid draws them (a DST day still has 24 rows).
    const edgeAt = new Date((edge === 'start' ? original.start : Math.max(original.end, original.start)) * 1000)
    const edgeMinute = sameDay(edgeAt, day) ? edgeAt.getHours() * 60 + edgeAt.getMinutes() : edgeAt < day ? 0 : 24 * 60
    let bounds = { start: original.start, end: original.end }
    const move = (moved: PointerEvent) => {
      if (moved.pointerId !== event.pointerId) return
      // Read each time: the grid may have scrolled under the pointer.
      const rect = column.getBoundingClientRect()
      const minute = edgeMinute + ((moved.clientY - rect.top - startY) / rect.height) * 24 * 60
      bounds = resizedEventBounds(original, day, edge, minute)
      setResize({ key: original.key, ...bounds })
    }
    let done = false
    const finish = async (ended: PointerEvent) => {
      if (done || ended.pointerId !== event.pointerId) return
      done = true
      column.removeEventListener('pointermove', move)
      column.removeEventListener('pointerup', finish)
      column.removeEventListener('pointercancel', finish)
      column.removeEventListener('lostpointercapture', finish)
      if (column.hasPointerCapture(event.pointerId)) column.releasePointerCapture(event.pointerId)
      resizing.current = false
      const changed = bounds.start !== original.start || bounds.end !== original.end
      if (ended.type === 'pointerup' && changed) {
        try {
          await onResize(original, bounds.start, bounds.end)
        } finally {
          setResize((current) => (current?.key === original.key ? null : current))
        }
      } else {
        setResize((current) => (current?.key === original.key ? null : current))
      }
    }
    column.addEventListener('pointermove', move)
    column.addEventListener('pointerup', finish)
    column.addEventListener('pointercancel', finish)
    column.addEventListener('lostpointercapture', finish)
  }
  const dateLabel = new Intl.DateTimeFormat(dateLocale(), { weekday: 'short', day: 'numeric' })
  const timeLabel = new Intl.DateTimeFormat(dateLocale(), clockOptions())
  const dropRing = (day: Date) => dropTarget === `${day.getTime()}:` && 'ring-2 ring-inset ring-accent'
  // Clicking an empty slot starts a new event there, as a month day does.
  const create = (day: Date, hour?: number) => {
    selectDay(day)
    calendar$.editor.set(
      hour === undefined
        ? { mode: 'new', day: day.getTime(), allDay: true }
        : { mode: 'new', day: day.getTime(), hour },
    )
  }

  return (
    <div data-week-scroller className="relative min-h-0 min-w-0 flex-1 overflow-auto">
      <div ref={heading} className="sticky top-0 z-30 bg-chats">
        <div className={WEEK_COLUMNS}>
          <div
            className="border-b border-border/40 px-1 py-1.5 text-center text-[0.6875rem] font-semibold tabular-nums text-secondary"
            title={weekNumbers ? t('calendar.weekNumberTitle', { number: rowWeekNumber(days) }) : undefined}
          >
            {weekNumbers && t('calendar.weekNumber', { number: rowWeekNumber(days) })}
          </div>
          {days.map((day) => (
            <div
              key={day.getTime()}
              className={clsx(
                'border-b border-r border-border/40 px-1 py-1.5 text-center text-xs font-semibold',
                sameDay(day, today) && 'text-accent',
              )}
              aria-current={sameDay(day, today) ? 'date' : undefined}
            >
              {dateLabel.format(day)}
            </div>
          ))}
        </div>
        <div className={WEEK_COLUMNS}>
          <div className="border-b border-border/40 px-1 py-1.5 text-center text-[0.6875rem] text-secondary">
            {t('invite.allDay')}
          </div>
          {columns.map(({ day, items }) => (
            <div
              key={day.getTime()}
              className={clsx(
                'flex max-h-24 min-h-7 min-w-0 cursor-pointer flex-col gap-0.5 overflow-y-auto border-b border-r border-border/40 p-1 hover:bg-hover/40',
                dropRing(day),
              )}
              title={`${dateLabel.format(day)} ${t('invite.allDay')}`}
              onClick={() => create(day)}
              {...dropProps(day)}
            >
              {items.filter((item) => item.all_day).map((item) => renderChip(item, day))}
            </div>
          ))}
        </div>
      </div>
      <div className={WEEK_COLUMNS}>
        <div>
          {HOURS.map((hour) => (
            <div
              key={hour}
              ref={hour === 8 ? morning : undefined}
              className="h-9 whitespace-nowrap border-b border-border/40 px-1 py-1 text-center text-[0.6875rem] tabular-nums text-secondary"
            >
              {timeLabel.format(new Date(2000, 0, 1, hour))}
            </div>
          ))}
        </div>
        {columns.map(({ day, items }) => (
          <div
            key={day.getTime()}
            data-week-day={dateValue(day)}
            className="relative min-w-0 border-r border-border/40"
          >
            {HOURS.map((hour) => (
              <div
                key={hour}
                className="h-9 cursor-pointer border-b border-border/40 hover:bg-hover/40"
                // Not while dragging: the tooltip would cover the landing.
                title={dragged ? undefined : `${dateLabel.format(day)} ${timeLabel.format(new Date(2000, 0, 1, hour))}`}
                onClick={() => create(day, hour)}
                {...dropProps(day, hour)}
              />
            ))}
            {layoutDay(items, day).map(({ item, top, bottom, column, columns }) => {
              const resizable = canRescheduleEvent(item, calendars)
              const nextDay = new Date(day.getFullYear(), day.getMonth(), day.getDate() + 1).getTime() / 1000
              // Only an edge that falls on this day can be dragged here.
              const handles = resizable
                ? ([
                    sameDay(new Date(item.start * 1000), day) && 'start',
                    item.end >= item.start && item.end <= nextDay && 'end',
                  ].filter(Boolean) as ('start' | 'end')[])
                : []
              const active = resize?.key === item.key
              return (
                <div
                  key={item.key}
                  className={clsx('absolute flex p-px', active ? 'z-20' : 'z-10', dragged && 'pointer-events-none')}
                  style={{
                    top: `${(top / 60) * HOUR_REM}rem`,
                    height: `${((bottom - top) / 60) * HOUR_REM}rem`,
                    left: `${(column / columns) * 100}%`,
                    width: `${100 / columns}%`,
                  }}
                >
                  {renderChip(item, day, true)}
                  {handles.map((edge) => (
                    <div
                      key={edge}
                      role="separator"
                      aria-orientation="horizontal"
                      aria-label={edge === 'start' ? t('calendar.resizeStart') : t('calendar.resizeEnd')}
                      className={clsx(
                        'absolute inset-x-1 h-1.5 cursor-ns-resize touch-none rounded-full',
                        edge === 'start' ? 'top-0' : 'bottom-0',
                        active && 'bg-accent/60',
                      )}
                      onPointerDown={(event) => beginResize(event, item, day, edge)}
                      onClick={(event) => event.stopPropagation()}
                    />
                  ))}
                </div>
              )
            })}
            {landing &&
              layoutDay([landing], day).map(({ top, bottom }) => (
                <div
                  key="landing"
                  aria-hidden
                  className="pointer-events-none absolute inset-x-0 z-20 overflow-hidden rounded bg-accent/10 px-1.5 py-0.5 text-[0.6875rem] tabular-nums text-accent ring-2 ring-inset ring-accent"
                  style={{ top: `${(top / 60) * HOUR_REM}rem`, height: `${((bottom - top) / 60) * HOUR_REM}rem` }}
                >
                  {sameDay(new Date(landing.start * 1000), day) &&
                    `${timeLabel.format(new Date(landing.start * 1000))} – ${timeLabel.format(new Date(landing.end * 1000))}`}
                </div>
              ))}
          </div>
        ))}
      </div>
    </div>
  )
}

/** Keep the loaded items current while a calendar is on screen. */
export function useCalendarFeed() {
  const tasksEnabled = useValue(settings$.tasksEnabled)

  useEffect(() => {
    void loadCalendar()
    // Opening the calendar is a good moment to catch up with its servers;
    // what comes in arrives as calendar.changed.
    syncCalendarsInBackground()
    // Another surface changed the calendar (an invitation answered, the other
    // window, a sync): re-read rather than replay the change.
    const eventsOn = (window as any).runtime?.EventsOn
    // Tasks too: a due task done, moved or deleted in the panel beside it.
    const offs =
      typeof eventsOn === 'function'
        ? [
            ...['calendar.changed', 'tasks.changed'].map((name) => eventsOn(name, () => void loadCalendar())),
            // An account added or a calendar renamed or recoloured.
            eventsOn('caldav.changed', () => void loadSyncedCalendars()),
          ]
        : []
    return () => {
      for (const off of offs) if (typeof off === 'function') off()
    }
  }, [])

  // Due tasks come and go with the Tasks setting, and the dates shown move with
  // the first day of the week; the first load is above.
  const weekStart = weekStartDay()
  const loaded = useRef({ tasksEnabled, weekStart })
  useEffect(() => {
    if (loaded.current.tasksEnabled === tasksEnabled && loaded.current.weekStart === weekStart) return
    loaded.current = { tasksEnabled, weekStart }
    void loadCalendar()
  }, [tasksEnabled, weekStart])
}

/** The colour a synced calendar's events are drawn in; none (the accent)
 * for this device's. */
export function useCalendarColor(item: CalendarItem): string | undefined {
  const calendars = useValue(calendar$.calendars)
  const calendar = calendarOf(item, calendars)
  return calendar?.color
}

/** The loaded items of the calendars shown. */
export function useVisibleItems(): CalendarItem[] {
  const items = useValue(calendar$.items)
  const hidden = useValue(calendar$.hiddenCalendars)
  return useMemo(() => visibleItems(items, hidden), [items, hidden])
}

function CalendarChip({
  item,
  block = false,
  onDragStart,
  onDragEnd,
}: {
  item: CalendarItem
  /** Drawn as a box filling its span of a week column, rather than a line. */
  block?: boolean
  onDragStart: (event: DragEvent<HTMLButtonElement>) => void
  onDragEnd: () => void
}) {
  const { t } = useTranslation()
  const color = useCalendarColor(item)
  const clock = (at: number) => new Date(at * 1000).toLocaleTimeString(dateLocale(), clockOptions())
  const time = item.all_day ? '' : clock(item.start)
  const task = item.source === 'task'
  const calendars = useValue(calendar$.calendars)
  const draggable = canRescheduleEvent(item, calendars)
  const title = item.title || t('invite.untitled')
  const tentative = isTentative(item.response)
  const unanswered = isUnanswered(item.response)
  const maybe = tentative ? t('invite.youTentative') : undefined
  const tooltip = task
    ? title
    : [title, formatEventRange(item.start, item.end, item.all_day), maybe].filter(Boolean).join(' · ')
  const filled = !task && !tentative && !unanswered
  const stripe = `color-mix(in srgb, ${color || 'var(--color-accent)'} 16%, transparent)`
  const style = task
    ? undefined
    : {
        borderColor: color,
        backgroundColor: color && filled && (block || item.all_day) ? withAlpha(color, 0.18) : undefined,
        backgroundImage: tentative
          ? `repeating-linear-gradient(135deg, transparent 0 4px, ${stripe} 4px 7px)`
          : undefined,
      }
  const maybeIcon = tentative && <HelpCircle size={11} className="shrink-0" aria-hidden />
  const common = {
    type: 'button' as const,
    draggable,
    onDragStart: draggable ? onDragStart : undefined,
    onDragEnd,
    title: tooltip,
    'aria-label': maybe ? tooltip : undefined,
    style,
    onClick: (event: React.MouseEvent) => {
      event.stopPropagation()
      openCalendarItem(item)
    },
  }
  if (block)
    return (
      <button
        {...common}
        className={clsx(
          'flex min-h-0 min-w-0 flex-1 flex-col items-start overflow-hidden rounded border-l-[3px] px-1 py-px text-left text-[0.6875rem] leading-4 cursor-pointer',
          task
            ? 'border-emerald-500 bg-emerald-500/15 text-emerald-700 hover:bg-emerald-500/25 dark:text-emerald-400'
            : 'border-accent text-primary hover:bg-accent/25',
          filled && 'bg-accent/15',
          draggable && 'active:cursor-grabbing',
          (tentative || unanswered) && 'border-y border-r',
          unanswered && 'border-dashed',
        )}
      >
        <span className="flex w-full min-w-0 items-center gap-1 font-medium">
          {task && <Check size={11} className="shrink-0" />}
          {maybeIcon}
          <span className="truncate">{title}</span>
          {item.recurring && <Repeat size={10} className="shrink-0 text-secondary" />}
        </span>
        {!task && (
          <span className="truncate text-secondary tabular-nums">
            {time}
            {item.end > item.start && ` – ${clock(item.end)}`}
          </span>
        )}
      </button>
    )
  return (
    <button
      {...common}
      className={clsx(
        'flex min-w-0 items-center gap-1 rounded px-1 py-px text-left text-[0.6875rem] leading-4 cursor-pointer',
        task
          ? 'text-emerald-700 hover:bg-emerald-500/15 dark:text-emerald-400'
          : item.all_day
            ? 'font-medium text-primary hover:bg-accent/25'
            : 'text-primary hover:bg-hover',
        filled && item.all_day && 'bg-accent/15',
        draggable && 'active:cursor-grabbing',
        tentative && 'border border-accent',
        unanswered && 'border border-dashed border-accent/60',
      )}
    >
      {task ? (
        <Check size={11} className="shrink-0" />
      ) : (
        !item.all_day &&
        !tentative && (
          <span
            className="h-1.5 w-1.5 shrink-0 rounded-full bg-accent"
            style={color ? { backgroundColor: color } : undefined}
          />
        )
      )}
      {time && <span className="shrink-0 text-secondary tabular-nums">{time}</span>}
      {maybeIcon}
      <span className="truncate">{title}</span>
      {item.recurring && <Repeat size={10} className="shrink-0 text-secondary" />}
    </button>
  )
}
