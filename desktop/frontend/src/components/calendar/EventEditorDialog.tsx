import { CalendarDays, Check, Copy, Download, Mail, Trash2, X } from 'lucide-react'
import { useRef, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { dateValue, localInstant, parseDateValue, timeValue, utcDate, utcDateValue } from '../../lib/calendarGrid'
import { invoke } from '../../lib/bridge'
import { errorMessage } from '../../lib/errors'
import { formatEventRange } from '../../lib/date'
import { Dialog } from '../dialog/Dialog'
import { NO_ALERT, alertLabel, alertOptions } from '../../lib/eventAlerts'
import { useTranslation } from '../../lib/i18n'
import { clsx } from '../../lib/utils'
import { copyText, openExternal } from '../../lib/native'
import {
  calendar$,
  calendarLabel,
  calendarOf,
  askOccurrenceScope,
  createEvent,
  defaultEventCalendar,
  hasOwnOccurrences,
  deleteEvent,
  openEventMail,
  updateEvent,
  type CalendarItem,
  type CalendarRepeat,
  type EventEditor,
  type EventInput,
} from '../../states/calendar'
import { showToast } from '../../states/ui'
import { settings$ } from '../../states/settings'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { Checkbox } from '../field/Checkbox'
import { LinkifiedText } from '../field/LinkifiedText'
import { SelectInput, TextInput } from '../field/Field'
import { TimeInput } from '../field/TimeInput'
import { alignRepeat, describeRepeat, isPlainRepeat, parseRepeat } from '../../lib/repeatRule'
import { CustomRepeatDialog } from './CustomRepeatDialog'
import { Form } from '../field/Form'

/** An event's own rule, which none of the editor's choices represents. */
const SERVER_REPEAT = 'custom'
/** The Repeat choice that opens the custom repeat editor. */
const CUSTOMIZE = '\u0000customize'

const REPEATS: { value: CalendarRepeat; label: string }[] = [
  { value: '', label: 'calendar.repeat.none' },
  { value: 'daily', label: 'calendar.repeat.daily' },
  { value: 'weekly', label: 'calendar.repeat.weekly' },
  { value: 'monthly', label: 'calendar.repeat.monthly' },
  { value: 'yearly', label: 'calendar.repeat.yearly' },
]

type Form = {
  title: string
  notes: string
  location: string
  allDay: boolean
  startDate: string
  startTime: string
  endDate: string
  endTime: string
  repeat: CalendarRepeat
  /** 'default' follows the app-wide alert; NO_ALERT turns alerts off. */
  alert: 'default' | number
  /** A second lead, only alongside a first one; NO_ALERT for none. */
  secondAlert: number
  /** The synced calendar it is (or goes) in; empty for this device. */
  calendar: string
}

/** The form's alert fields for an event's stored alerts. */
function alertFields(alerts: number[] | null | undefined): Pick<Form, 'alert' | 'secondAlert'> {
  if (alerts == null) return { alert: 'default', secondAlert: NO_ALERT }
  return { alert: alerts[0] ?? NO_ALERT, secondAlert: alerts[1] ?? NO_ALERT }
}

/** What the core stores for the form's alerts. */
function formAlerts(form: Form): number[] | null {
  if (form.alert === 'default') return null
  if (form.alert === NO_ALERT) return []
  return form.secondAlert === NO_ALERT ? [form.alert] : [form.alert, form.secondAlert]
}

/** The editor's fields for what it was opened on. A new event starts at 09:00
 * for an hour on the chosen day. An all-day item's end is exclusive in the
 * core and inclusive here, where a date input names the last day. */
function initialForm(editor: EventEditor): Form {
  if (editor.mode === 'new') {
    const day = dateValue(new Date(editor.day))
    const calendar = defaultEventCalendar(
      calendar$.lastCalendar.peek(),
      calendar$.calendars.peek(),
      calendar$.hiddenCalendars.peek(),
    )
    const hour = editor.hour ?? 9
    const start = new Date(editor.day)
    start.setHours(hour, 0, 0, 0)
    // An hour from the start as it lands: a slot a DST change skips or
    // repeats is still an hour long.
    const end = new Date(start.getTime() + 3_600_000)
    return {
      title: '',
      notes: '',
      location: '',
      allDay: !!editor.allDay,
      startDate: day,
      startTime: timeValue(start),
      endDate: editor.allDay ? day : dateValue(end),
      endTime: timeValue(end),
      repeat: '',
      ...alertFields(null),
      calendar,
    }
  }
  const { item } = editor
  const start = new Date(item.start * 1000)
  const end = new Date(Math.max(item.end, item.start) * 1000)
  return {
    title: item.title,
    notes: item.notes,
    location: item.location,
    allDay: item.all_day,
    startDate: item.all_day ? utcDateValue(item.start) : dateValue(start),
    startTime: timeValue(start),
    endDate: item.all_day ? utcDateValue(Math.max(item.start, item.end - 86_400)) : dateValue(end),
    endTime: timeValue(end),
    // An event repeating by a rule the choices cannot say.
    repeat: hasCustomRepeat(item) ? SERVER_REPEAT : item.repeat,
    ...alertFields(item.alerts),
    calendar: item.calendar ?? '',
  }
}

/** The form with its start moved, its end keeping the event's length. */
function movedStart(current: Form, startDate: string, startTime: string): Form {
  // All-day bounds are dates: count whole days, never local hours, which
  // a DST change between the two would make 23 or 25.
  if (current.allDay) {
    const days = (utcDate(startDate) - utcDate(current.startDate)) / 86_400
    if (!utcDate(startDate) || !utcDate(current.endDate)) return { ...current, startDate }
    return { ...current, startDate, endDate: utcDateValue(utcDate(current.endDate) + days * 86_400) }
  }
  const before = localInstant(current.startDate, current.startTime)
  const after = localInstant(startDate, startTime)
  if (!before || !after) return { ...current, startDate, startTime }
  const end = new Date((localInstant(current.endDate, current.endTime) + after - before) * 1000)
  return { ...current, startDate, startTime, endDate: dateValue(end), endTime: timeValue(end) }
}

/** An instant's date (`YYYY-MM-DD`) in an IANA zone, or this device's. */
function zoneDate(epochSeconds: number, zone?: string): string {
  let parts: Intl.DateTimeFormatPart[]
  try {
    parts = new Intl.DateTimeFormat('en-US', {
      timeZone: zone,
      year: 'numeric',
      month: '2-digit',
      day: '2-digit',
    }).formatToParts(new Date(epochSeconds * 1000))
  } catch {
    // A zone this webview does not know: this device's.
    return dateValue(new Date(epochSeconds * 1000))
  }
  const part = (type: string) => parts.find((p) => p.type === type)?.value ?? ''
  return `${part('year')}-${part('month')}-${part('day')}`
}

/** Whole days from one `YYYY-MM-DD` to another. */
function daysBetween(from: string, to: string): number {
  return Math.round((utcDate(to) - utcDate(from)) / 86_400)
}

function shiftDate(date: string, days: number): string {
  return utcDateValue(utcDate(date) + days * 86_400)
}

function hasCustomRepeat(item: CalendarItem): boolean {
  return item.source === 'event' && item.recurring && !item.repeat
}

function toInput(form: Form): EventInput {
  if (form.allDay) {
    const start = utcDate(form.startDate)
    return {
      title: form.title,
      notes: form.notes,
      location: form.location,
      all_day: true,
      start,
      end: Math.max(start, utcDate(form.endDate)) + 86_400,
      repeat: form.repeat,
      alerts: formAlerts(form),
      calendar: form.calendar,
    }
  }
  const start = localInstant(form.startDate, form.startTime)
  return {
    title: form.title,
    notes: form.notes,
    location: form.location,
    all_day: false,
    start,
    end: Math.max(start, localInstant(form.endDate, form.endTime)),
    repeat: form.repeat,
    alerts: formAlerts(form),
    calendar: form.calendar,
  }
}

// Apple Calendar's "Alert" and "Second Alert": minutes before a timed event,
// days before an all-day one (at 09:00).
function AlertFields({
  form,
  allDay,
  set,
}: {
  form: Form
  /** The kind the alerts count in. */
  allDay: boolean
  set: <K extends keyof Form>(key: K, value: Form[K]) => void
}) {
  const { t } = useTranslation()
  const defaultMinutes = useValue(settings$.reminderLeadMinutes)
  const defaultDays = useValue(settings$.reminderAllDayDays)
  const label = 'text-[0.6875rem] font-semibold text-secondary'
  const defaultLabel = t('calendar.alert.default', {
    value: alertLabel(allDay ? defaultDays : defaultMinutes, allDay),
  })
  const first = form.alert
  const options = alertOptions(allDay)
  return (
    <div className="grid grid-cols-[auto_1fr] items-center gap-x-2 gap-y-2">
      <span className={label}>{t('calendar.alert.label')}</span>
      <SelectInput
        aria-label={t('calendar.alert.label')}
        value={String(first)}
        onChange={(event) => {
          const value = event.target.value
          set('alert', value === 'default' ? 'default' : Number(value))
        }}
      >
        <option value="default">{defaultLabel}</option>
        <option value={NO_ALERT}>{alertLabel(NO_ALERT)}</option>
        {options.map((lead) => (
          <option key={lead} value={lead}>
            {alertLabel(lead, allDay)}
          </option>
        ))}
      </SelectInput>
      {typeof first === 'number' && first !== NO_ALERT && (
        <>
          <span className={label}>{t('calendar.alert.second')}</span>
          <SelectInput
            aria-label={t('calendar.alert.second')}
            value={String(form.secondAlert)}
            onChange={(event) => set('secondAlert', Number(event.target.value))}
          >
            {[NO_ALERT, ...options.filter((lead) => lead !== first)].map((lead) => (
              <option key={lead} value={lead}>
                {alertLabel(lead, allDay)}
              </option>
            ))}
          </SelectInput>
        </>
      )}
    </div>
  )
}

// An invitation's location is often its meeting link: open it, or copy it.
function InviteLocation({ location }: { location: string }) {
  const { t } = useTranslation()
  const [copied, setCopied] = useState(false)
  if (!/^https?:\/\/\S+$/.test(location.trim())) return <span>{location}</span>
  const url = location.trim()
  const copy = async () => {
    await copyText(url).catch(() => undefined)
    setCopied(true)
    setTimeout(() => setCopied(false), 1500)
  }
  return (
    <span className="flex min-w-0 items-center gap-1">
      <a
        href={url}
        className="min-w-0 truncate text-accent hover:underline"
        title={url}
        onClick={(event) => {
          event.preventDefault()
          openExternal(url)
        }}
      >
        {url}
      </a>
      <IconButton
        icon={copied ? Check : Copy}
        iconSize={12}
        label={copied ? t('common.copied') : t('chat.actions.copyLinkAddress')}
        size="sm"
        onClick={() => void copy()}
      />
    </span>
  )
}

// Notes read with their links clickable, as an invitation's usually carry a
// meeting link; a click elsewhere in them, or Enter, edits them. Empty notes
// start as the textarea.
function NotesField({
  notes,
  className,
  onChange,
}: {
  notes: string
  className: string
  onChange: (notes: string) => void
}) {
  const { t } = useTranslation()
  const [editing, setEditing] = useState(() => !notes.trim())
  const label = t('calendar.fields.notes')

  if (editing) {
    return (
      <textarea
        className={`${className} resize-y placeholder-secondary`}
        placeholder={label}
        aria-label={label}
        value={notes}
        // Mounted with notes only when the read view was clicked.
        autoFocus={!!notes.trim()}
        onChange={(event) => onChange(event.target.value)}
        onBlur={() => setEditing(!notes.trim())}
      />
    )
  }
  return (
    <div
      role="button"
      tabIndex={0}
      aria-label={label}
      className={`${className} max-h-80 cursor-text overflow-y-auto whitespace-pre-wrap break-words`}
      onClick={() => {
        // Selecting text to copy it is not a request to edit.
        if (window.getSelection()?.isCollapsed !== false) setEditing(true)
      }}
      onKeyDown={(event) => {
        // Ctrl+Enter is left to the form, which saves the event.
        if (event.key === 'Enter' && !event.ctrlKey && !event.metaKey && event.target === event.currentTarget) {
          event.preventDefault()
          setEditing(true)
        }
      }}
    >
      <LinkifiedText text={notes} />
    </div>
  )
}

// Create or change an event made here. An accepted invitation opens read-only
// but for its notes and alerts: its time and title are the organizer's to change. Mirrors
// mobile's EventEditorSheet.
export function EventEditorDialog({ editor }: { editor: EventEditor }) {
  const { t, i18n } = useTranslation()
  const [form, setForm] = useState(() => initialForm(editor))
  // What the fields held when the editor opened, so the core can tell an
  // edit from a value a sync has since replaced.
  const [original] = useState(() => toInput(initialForm(editor)))
  const [saving, setSaving] = useState(false)
  const [exporting, setExporting] = useState(false)
  const item = editor.mode === 'edit' ? editor.item : null
  const invite = item?.source === 'invite'
  const calendars = useValue(calendar$.calendars)
  const synced = item ? calendarOf(item, calendars) : undefined
  // A subscription or a calendar shared read-only: shown, not changed.
  const readOnly = !!synced && !synced.writable
  const writableCalendars = calendars.filter((calendar) => calendar.writable)
  const pickedCalendar = calendars.find((calendar) => calendar.id === form.calendar)
  // One date of an invitation's series stays on this device, and so does an
  // invitation added before any answer: answering files it.
  const showPicker =
    (writableCalendars.length > 0 || !!synced) && !item?.invite_occurrence && item?.response !== 'needs-action'
  const picker = (
    <div className="col-span-2 flex min-w-0 items-center gap-2">
      {/* The chosen calendar's colour, as its events show: the
        picker's own options cannot carry one. */}
      <span
        className={clsx('h-2.5 w-2.5 shrink-0 rounded-full', !pickedCalendar && 'bg-accent')}
        style={pickedCalendar ? { backgroundColor: pickedCalendar.color } : undefined}
        aria-hidden
      />
      <SelectInput
        wrapperClassName="min-w-0 flex-1"
        aria-label={t('calendar.fields.calendar')}
        value={form.calendar}
        // Choosing another calendar moves the event there on save.
        disabled={readOnly}
        onChange={(event) => set('calendar', event.target.value)}
      >
        {readOnly && synced ? (
          <option value={synced.id}>{calendarLabel(synced, t('calendar.readOnly'))}</option>
        ) : (
          <>
            {/* A server's own rule cannot be kept on this device; an
              invitation's goes with it, in the organizer's calendar data. */}
            {(invite || !item?.calendar || form.repeat !== SERVER_REPEAT) && (
              <option value="">{t('calendar.onThisDevice')}</option>
            )}
            {writableCalendars.map((calendar) => (
              <option key={calendar.id} value={calendar.id}>
                {calendarLabel(calendar)}
              </option>
            ))}
          </>
        )}
      </SelectInput>
    </div>
  )
  const [customizing, setCustomizing] = useState(false)
  // What a custom repeat's days and end are counted from: the series' first
  // date as it will be saved, in the series' own zone (not the occurrence
  // open, nor this device's date for it), moved as far as the start has been
  // here.
  const [opened] = useState(() => initialForm(editor))
  const seriesDateOf = (form: Form): string => {
    if (!item?.series_date) return form.startDate
    // The series moves by as many days as the open occurrence moves on the
    // calendar of the series' own zone, where an hour's change can cross
    // midnight; a whole day is the date it names.
    const zone = item.series_zone || undefined
    const opens = item.all_day ? opened.startDate : zoneDate(item.start, zone)
    const edited = localInstant(form.startDate, form.startTime)
    const lands = form.allDay ? form.startDate : edited ? zoneDate(edited, zone) : opens
    return shiftDate(item.series_date, daysBetween(opens, lands))
  }
  // The repeat as last chosen and the first day it was chosen for: each move
  // of the start moves that rule, so moving back restores it exactly.
  const anchor = useRef({ repeat: opened.repeat, date: seriesDateOf(opened) })
  /** Change the form, moving a custom repeat with the series' first day. */
  const change = (update: (form: Form) => Form) =>
    setForm((current) => {
      const next = update(current)
      const from = parseDateValue(anchor.current.date)
      const to = parseDateValue(seriesDateOf(next))
      return from && to ? { ...next, repeat: alignRepeat(anchor.current.repeat, from, to) } : next
    })
  /** A repeat chosen here, as of the start shown. */
  const chooseRepeat = (repeat: string) => {
    anchor.current = { repeat, date: seriesDateOf(form) }
    set('repeat', repeat)
  }
  const seriesDate = seriesDateOf(form)
  const locale = i18n.language.replace('_', '-')
  // The plain choices, then the event's own rule and the one being made, and
  // last the way to make one.
  const repeatOptions = REPEATS.map(({ value, label: key }) => ({ value, label: t(key) }))
  if (item && hasCustomRepeat(item))
    repeatOptions.push({
      value: SERVER_REPEAT,
      label: t(item.calendar ? 'calendar.repeat.serverRule' : 'calendar.repeat.custom'),
    })
  // The event's own rule is offered as it opened only while its first day
  // has not moved; moved, the rule shown is it moved along.
  const ownRule = item?.repeat && seriesDate === item.series_date ? item.repeat : ''
  for (const value of new Set([ownRule, form.repeat])) {
    const rule = isPlainRepeat(value) ? null : parseRepeat(value)
    if (rule) repeatOptions.push({ value, label: describeRepeat(rule, t, locale) })
  }
  repeatOptions.push({ value: CUSTOMIZE, label: t('calendar.repeat.customize') })
  const close = () => calendar$.editor.set(null)

  const set = <K extends keyof Form>(key: K, value: Form[K]) => setForm((current) => ({ ...current, [key]: value }))
  // Moving the start moves the end with it, keeping the event's length.
  const moveStart = (startDate: string, startTime: string) =>
    change((current) => movedStart(current, startDate, startTime))
  const canSave = !!parseDateValue(form.startDate) && !saving && !readOnly

  const save = async () => {
    if (!canSave) return
    const input = toInput(form)
    // One date of a series can be changed on its own, so long as its repeat,
    // calendar and alerts, which are the series', are left as they were. The
    // repeat as chosen, that is: a rule realigned to a moved date by itself
    // was not changed.
    const ownOccurrence =
      item &&
      hasOwnOccurrences(item) &&
      anchor.current.repeat === opened.repeat &&
      form.calendar === opened.calendar &&
      form.alert === opened.alert &&
      form.secondAlert === opened.secondAlert
    const scope = ownOccurrence ? await askOccurrenceScope(item, 'change') : 'series'
    if (!scope) return
    setSaving(true)
    const saved = !item
      ? await createEvent(input)
      : scope === 'occurrence'
        ? await updateEvent(item.id, { ...input, recurrence_id: item.occurrence })
        : await updateEvent(item.id, {
            ...input,
            // Counted from where the rule puts this date: one moved on its
            // own moves the series to where it is put now.
            occurrence_start: item.recurring ? (item.occurrence ?? item.start) : undefined,
            original: { ...original, occurrence_start: item.recurring ? (item.occurrence ?? item.start) : undefined },
          })
    setSaving(false)
    if (saved) close()
  }

  const remove = async () => {
    if (!item) return
    const scope = await askOccurrenceScope(item, 'delete')
    if (!scope) return
    close()
    await deleteEvent(item.id, scope === 'occurrence' ? item.occurrence : undefined)
  }

  const exportFile = async (id: string) => {
    setExporting(true)
    try {
      const result = await invoke<{ saved: boolean }>('calendar.exportIcs', { event_id: id })
      if (result.saved) showToast(t('calendar.file.exported', { defaultValue: 'Calendar file saved.' }), 'success')
    } catch (err) {
      showToast(
        errorMessage(err, t('calendar.file.failed', { defaultValue: 'Could not transfer calendar events.' })),
        'error',
      )
    } finally {
      setExporting(false)
    }
  }

  const label = 'text-[0.6875rem] font-semibold text-secondary'

  return (
    <Dialog onClose={close} dismissible={!saving} aria-labelledby="event-editor-title" className="max-w-md p-6">
      <Form
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault()
          void save()
        }}
      >
        <div className="flex items-center gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-2xl bg-accent/10 text-accent">
            <CalendarDays size={17} />
          </div>
          <h2 id="event-editor-title" className="min-w-0 flex-1 truncate text-[0.9375rem] font-bold tracking-tight">
            {item ? (invite ? item.title || t('invite.untitled') : t('calendar.editEvent')) : t('calendar.newEvent')}
          </h2>
          <IconButton icon={X} iconSize={15} label={t('buttons.close')} size="sm" onClick={close} />
        </div>

        {invite && item ? (
          <div className="flex flex-col gap-1 text-xs text-secondary select-text">
            <span>
              {formatEventRange(item.start, item.end, item.all_day)}
              {item.all_day && ` · ${t('invite.allDay')}`}
            </span>
            {item.location && <InviteLocation location={item.location} />}
            {item.response === 'tentative' && <span>{t('invite.youTentative')}</span>}
            {item.response === 'needs-action' && <span>{t('invite.notAnswered')}</span>}
            {showPicker && (
              <div className="mt-2 grid grid-cols-[auto_1fr_auto] items-center gap-x-2">
                <span className={label}>{t('calendar.fields.calendar')}</span>
                {picker}
              </div>
            )}
          </div>
        ) : (
          <>
            <TextInput
              fieldSize="md"
              autoFocus
              placeholder={t('calendar.fields.title')}
              aria-label={t('calendar.fields.title')}
              value={form.title}
              onChange={(event) => set('title', event.target.value)}
            />
            <label className="flex w-fit items-center gap-2 text-xs font-medium">
              <Checkbox
                checked={form.allDay}
                // Leads mean minutes for a timed event and days for an all-day
                // one, so the switch starts the alerts over from the default.
                onChange={(event) =>
                  change((current) => ({ ...current, allDay: event.target.checked, ...alertFields(null) }))
                }
              />
              {t('invite.allDay')}
            </label>
            <div className="grid grid-cols-[auto_1fr_auto] items-center gap-x-2 gap-y-2">
              <span className={label}>{t('calendar.fields.starts')}</span>
              <TextInput
                type="date"
                aria-label={t('calendar.fields.starts')}
                value={form.startDate}
                onChange={(event) => moveStart(event.target.value, form.startTime)}
              />
              {form.allDay ? (
                <span />
              ) : (
                <TimeInput
                  aria-label={t('calendar.fields.startTime')}
                  value={form.startTime}
                  onChange={(value) => moveStart(form.startDate, value)}
                />
              )}
              <span className={label}>{t('calendar.fields.ends')}</span>
              <TextInput
                type="date"
                aria-label={t('calendar.fields.ends')}
                value={form.endDate}
                min={form.startDate}
                onChange={(event) => set('endDate', event.target.value)}
              />
              {form.allDay ? (
                <span />
              ) : (
                <TimeInput
                  aria-label={t('calendar.fields.endTime')}
                  value={form.endTime}
                  onChange={(value) => set('endTime', value)}
                />
              )}
              <span className={label}>{t('calendar.fields.repeat')}</span>
              <SelectInput
                wrapperClassName="col-span-2"
                aria-label={t('calendar.fields.repeat')}
                value={form.repeat}
                onChange={(event) => {
                  if (event.target.value === CUSTOMIZE) setCustomizing(true)
                  else chooseRepeat(event.target.value)
                }}
              >
                {repeatOptions.map(({ value, label: text }) => (
                  <option key={value} value={value}>
                    {text}
                  </option>
                ))}
              </SelectInput>
              {showPicker && (
                <>
                  <span className={label}>{t('calendar.fields.calendar')}</span>
                  {picker}
                </>
              )}
            </div>
            <TextInput
              placeholder={t('calendar.fields.location')}
              aria-label={t('calendar.fields.location')}
              value={form.location}
              onChange={(event) => set('location', event.target.value)}
            />
          </>
        )}

        <AlertFields
          form={form}
          // An invitation's alerts belong to its series, whose kind one
          // occurrence can differ from.
          allDay={invite ? (item.alerts_all_day ?? item.all_day) : form.allDay}
          set={set}
        />

        <NotesField
          notes={form.notes}
          className={`${invite ? 'min-h-48' : 'min-h-20'} rounded-lg border border-border bg-chats px-2.5 py-1.5 text-xs text-primary outline-none transition-colors focus:border-accent select-text`}
          onChange={(notes) => set('notes', notes)}
        />

        <div className="flex items-center gap-2">
          {item && !readOnly && (
            <IconButton
              icon={Trash2}
              label={invite ? t('calendar.removeFromCalendar') : t('buttons.delete')}
              size="md"
              onClick={() => void remove()}
            />
          )}
          {item && (
            <IconButton
              icon={Download}
              label={
                item.recurring
                  ? t('calendar.file.exportSeries', { defaultValue: 'Export series (.ics)' })
                  : t('calendar.file.exportEvent', { defaultValue: 'Export event (.ics)' })
              }
              size="md"
              disabled={exporting || saving}
              onClick={() => void exportFile(item.id)}
            />
          )}
          {item?.thread_id && (
            <Button variant="ghost" size="sm" leftIcon={Mail} onClick={() => void openEventMail(item.thread_id)}>
              {t('calendar.openMail')}
            </Button>
          )}
          <div className="flex-1" />
          <Button variant="secondary" size="sm" onClick={close}>
            {t('buttons.cancel')}
          </Button>
          <Button type="submit" size="sm" disabled={!canSave}>
            {t('buttons.save')}
          </Button>
        </div>
      </Form>
      {customizing && (
        <CustomRepeatDialog
          // A server's rule cannot be opened; the editor starts afresh.
          value={form.repeat === SERVER_REPEAT ? '' : form.repeat}
          startDate={seriesDate}
          onDone={(repeat) => {
            chooseRepeat(repeat)
            setCustomizing(false)
          }}
          onClose={() => setCustomizing(false)}
        />
      )}
    </Dialog>
  )
}
