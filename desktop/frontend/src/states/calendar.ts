import { observable } from '@legendapp/state'
import { invoke } from '../lib/bridge'
import { weekStartDay } from '../lib/dateLocale'
import { gridRange, monthGrid, weekGrid } from '../lib/calendarGrid'
import { errorMessage } from '../lib/errors'
import { t } from '../lib/i18n'
import type { CalendarItem as CoreCalendarItem, EventDetails, Guest, GuestSender } from '../generated/protocol'
import type { Invite, InviteResponse, Message } from '../types'
import { openThreadTabById } from './compose'
import { compose$ } from './composeState'
import { mail$ } from './mailState'
import { persistedField } from '../lib/sessionPref'
import { isNarrowWindow } from '../lib/useNarrowWindow'
import { settingSaved, settings$ } from './settings'
import { closeTasksPanel, openTasksPanel } from './tasks'
import { chooseAction, showToast, showUndoToast, ui$ } from './ui'

/** `custom` keeps a synced event's own rule, one the other choices cannot
 * say ("every Monday and Wednesday"); the core never sends it back. */
/** How an event repeats: empty for once, a plain choice (`weekly`), an RRULE
 * the custom repeat editor made (see lib/repeatRule.ts), or, from the editor
 * only, `custom` to keep a synced event's rule that none of these can say. */
export type CalendarRepeat = string

/** A CalDAV calendar events can come from, as `caldav.calendars` lists it. */
export type SyncedCalendar = {
  id: string
  name: string
  /** `#rrggbb` its events are drawn in: its own, or a preset the core picks
   *  by its id for one without (meron-core/src/app). */
  color: string
  writable: boolean
  account_id: string
  account_name: string
  account_avatar_url?: string
  account_google?: boolean
  /** Subscribed to by its address: a calendar with no account around it. */
  account_subscription?: boolean
}

/** One occurrence in a calendar range, as `calendar.events` shapes it (see
 * meron-core/src/calendar/events.rs). Times are epoch seconds; an all-day
 * item's are UTC midnights with `end` exclusive. */
export type CalendarItem = {
  /** The event's id (or the task's, for `source: 'task'`). */
  id: string
  /** Unique within one answer: a repeating event has one item per occurrence. */
  key: string
  source: 'event' | 'invite' | 'task'
  title: string
  notes: string
  location: string
  start: number
  end: number
  all_day: boolean
  recurring: boolean
  repeat: CalendarRepeat
  account: string
  thread_id: string
  message_id: string
  /** An invitation's answer: `accepted` or `tentative`. */
  response: string
  /** A task's list. */
  list_id?: string
  /** The event's own alerts, minutes before start; null follows the default
   * and an empty list means none. */
  alerts?: number[] | null
  /** Whether `alerts` count all-day days rather than minutes: the series'
   * kind, which one occurrence of an invitation can differ from. */
  alerts_all_day?: boolean
  /** A repeating event's first date (`YYYY-MM-DD`), in the zone its
   * repeat's dates are counted in; empty for one that does not repeat. */
  series_date?: string
  /** The zone `series_date` is in: an IANA name, `UTC`, or empty for this
   * device's own (a floating series) or for whole days. */
  series_zone?: string
  /** The synced calendar (`SyncedCalendar.id`) it comes from; empty for one
   * on this device. */
  calendar?: string
  /** One date of an invitation's series, filed on its own: it stays on this
   * device. */
  invite_occurrence?: boolean
  /** A repeating event's occurrence: when its rule puts it, before any
   * change made to it alone. What changing or deleting only it names it by. */
  occurrence?: number
  /** This occurrence alone has been moved or resized away from its series. */
  occurrence_changed?: boolean
}

/** Compile-time check that the core's item, as generated, still fits the one
 * the calendar reads: a field changed in the core fails the typecheck here. */
type Fits<T extends true> = T
export type CoreCalendarItemFits = Fits<CoreCalendarItem extends CalendarItem ? true : false>

/** What the event editor sends, and what it was opened on. */
export type EventInput = {
  title: string
  notes: string
  location: string
  start: number
  end: number
  all_day: boolean
  repeat: CalendarRepeat
  /** Editing a repeating event: the start of the occurrence the editor was
   * opened on, so the core moves the series by the change rather than
   * restarting it there. */
  occurrence_start?: number
  /** See [CalendarItem.alerts]. */
  alerts: number[] | null
  /** The synced calendar it goes in; empty for this device. On update, a
   * different calendar moves it there; absent leaves it where it is. */
  calendar?: string
  /** On update, the input as the editor first showed it. Fields left as
   * they were keep what a sync brought in meanwhile. */
  original?: EventInput
  repeat_as_shown?: boolean
  /** Change only the occurrence its rule puts here ([CalendarItem.occurrence]),
   * leaving the rest of the series, its repeat and its calendar as they are. */
  recurrence_id?: number
  /** Everyone it invites; absent leaves an edited event's guests alone. */
  guests?: Guest[]
  /** The mail account to invite them from, when Meron does. */
  send_from?: string
}

/** A new event on `day` (local midnight, epoch ms): at `hour` for an hour
 * when a week slot was clicked, all day from the week's all-day row, else
 * at 09:00. */
export type EventEdit =
  { mode: 'new'; day: number; hour?: number; allDay?: boolean } | { mode: 'edit'; item: CalendarItem }

/** What the calendar's dialog is open on: an event's details, read-only, or
 * its editor. */
export type EventEditor = EventEdit | { mode: 'view'; item: CalendarItem }

/** How many days the panel's agenda lists, from the day picked onwards. */
export const AGENDA_DAYS = 7

export type CalendarViewMode = 'month' | 'week'

export const calendar$ = observable({
  /** Which grid the full calendar shows. */
  view: 'month' as CalendarViewMode,
  /** Any instant in the month on show, epoch milliseconds. */
  month: Date.now(),
  /** The day the panel's agenda starts on, local midnight in epoch milliseconds. */
  day: startOfDay(new Date()).getTime(),
  items: [] as CalendarItem[],
  loading: false,
  editor: null as EventEditor | null,
  /** Synced calendars shown, for colours and the editor's picker. */
  calendars: [] as SyncedCalendar[],
  /** The calendar the last new event went in, offered first for the next. */
  lastCalendar: '',
  /** Calendars left out of the views ([LOCAL_CALENDAR] for this device's
   * events). Only what is drawn: hidden events stay synced and alert. */
  hiddenCalendars: [] as string[],
})

/** How [calendar$.hiddenCalendars] names the events that live on this
 * device: local ones and accepted invitations. */
export const LOCAL_CALENDAR = 'local'

/** The key an item is shown or hidden by. Tasks have none: they follow the
 * Tasks setting, not a calendar. */
export function calendarKey(item: Pick<CalendarItem, 'source' | 'calendar'>): string | null {
  if (item.source === 'task') return null
  return item.calendar || LOCAL_CALENDAR
}

/** `items` without those of hidden calendars. */
export function visibleItems(items: CalendarItem[], hidden: string[]): CalendarItem[] {
  if (hidden.length === 0) return items
  return items.filter((item) => {
    const key = calendarKey(item)
    return key === null || !hidden.includes(key)
  })
}

/** The calendar a new event starts in: the one the last went in while it
 * can still take one and is shown, else this device's while shown, else the
 * first shown calendar that takes events. A calendar left out of the views
 * is not where a new event is expected to land. With this device's calendar
 * off (`localOn`), it is always one that takes events. */
export function defaultEventCalendar(
  last: string,
  calendars: SyncedCalendar[],
  hidden: string[],
  localOn = true,
): string {
  const shown = (id: string) => (localOn || id !== '') && !hidden.includes(id || LOCAL_CALENDAR)
  const writable = calendars.filter((calendar) => calendar.writable)
  if (last && shown(last) && writable.some((calendar) => calendar.id === last)) return last
  if (shown('')) return ''
  return writable.find((calendar) => shown(calendar.id))?.id ?? (localOn ? '' : (writable[0]?.id ?? ''))
}

/** The calendar a new event opens in: the default the user chose
 * (`settings$.defaultCalendar`), shown or not, else as
 * [defaultEventCalendar]. One since removed or made read-only is still
 * named, so the editor can ask for another rather than file elsewhere. */
export function newEventCalendar(
  chosen: string,
  last: string,
  calendars: SyncedCalendar[],
  hidden: string[],
  localOn = true,
): string {
  if (chosen === LOCAL_CALENDAR) return ''
  return chosen || defaultEventCalendar(last, calendars, hidden, localOn)
}

/** Whether a new event can go in `id` (empty for this device). */
export function takesNewEvents(id: string, calendars: SyncedCalendar[], localOn: boolean): boolean {
  return id ? calendars.some((calendar) => calendar.id === id && calendar.writable) : localOn
}

/** Whether this device's own calendar is offered: unless switched off, and
 * always while no synced calendar takes events, as the core has it
 * (`local_calendar_off` in meron-core/src/calendar/events.rs). */
export function localCalendarOn(enabled: boolean, calendars: SyncedCalendar[]): boolean {
  return enabled || !calendars.some((calendar) => calendar.writable)
}

/** Switch this device's calendar on or off. The core leaves its events out,
 * so the views are read again once it has the setting. */
export async function setLocalCalendarEnabled(enabled: boolean) {
  settings$.localCalendarEnabled.set(enabled)
  // Off, it has no row in the filter: left unticked there, the invitations
  // only this device keeps would be hidden with no way to show them.
  if (!enabled) {
    calendar$.hiddenCalendars.set(calendar$.hiddenCalendars.peek().filter((key) => key !== LOCAL_CALENDAR))
  }
  await settingSaved('localCalendarEnabled').catch(() => {})
  if (calendarShowing()) void loadCalendar()
}

export function toggleCalendarShown(key: string) {
  const hidden = calendar$.hiddenCalendars.peek()
  calendar$.hiddenCalendars.set(hidden.includes(key) ? hidden.filter((k) => k !== key) : [...hidden, key])
  if (calendarShowing()) void loadCalendar()
}

let loadSeq = 0

function startOfDay(at: Date): Date {
  return new Date(at.getFullYear(), at.getMonth(), at.getDate())
}

/** Whether either calendar is on screen, so a change elsewhere re-reads it. */
function calendarShowing(): boolean {
  return ui$.calendarOpen.peek() || ui$.calendarPanelOpen.peek()
}

// A panel left open is part of how the app was arranged, as with Tasks.
const panelOpenSession = persistedField(ui$.calendarPanelOpen, 'session_calendar_panel', (raw) =>
  typeof raw === 'boolean' ? raw : undefined,
)

// Which calendars are shown is how the user set up their view, kept across
// restarts like the open panel.
const hiddenCalendarsSession = persistedField(calendar$.hiddenCalendars, 'session_calendar_hidden', (raw) =>
  Array.isArray(raw) ? raw.filter((key): key is string => typeof key === 'string') : undefined,
)

// The month or week grid, as the user last left the full calendar.
const viewSession = persistedField(calendar$.view, 'session_calendar_view', (raw) =>
  raw === 'month' || raw === 'week' ? raw : undefined,
)

// The next new event starts in the calendar the last one went in, after a
// restart too.
const lastCalendarSession = persistedField(calendar$.lastCalendar, 'session_calendar_last', (raw) =>
  typeof raw === 'string' ? raw : undefined,
)

/** Prefs keys this module owns; boot requests them in its single prefsGet. */
export const CALENDAR_SESSION_KEYS = [
  panelOpenSession.key,
  hiddenCalendarsSession.key,
  viewSession.key,
  lastCalendarSession.key,
]

export function restoreCalendarSession(prefs: Record<string, unknown>) {
  if (prefs.calendar_enabled === false) return
  hiddenCalendarsSession.restore(prefs)
  viewSession.restore(prefs)
  lastCalendarSession.restore(prefs)
  panelOpenSession.restore(prefs)
  if (ui$.calendarPanelOpen.peek()) openCalendarPanel()
}

/** Show the calendar in the main pane, in place of mail or a board: the rail's
 * calendar item. An open panel stays open, hidden while the full view shows the
 * same days, and is back beside mail or the board once the full view gives way
 * to them. */
export function openCalendar() {
  if (isNarrowWindow()) ui$.contactsOpen.set(false)
  ui$.scheduledOpen.set(false)
  ui$.chatsOpen.set(false)
  ui$.calendarOpen.set(true)
  void loadCalendar()
}

export function closeCalendar() {
  ui$.calendarOpen.set(false)
  calendar$.editor.set(null)
}

/** Show the calendar beside mail, in the slot Tasks would otherwise hold. From
 * the full view, collapse back into it. */
export function openCalendarPanel() {
  closeTasksPanel()
  closeCalendar()
  ui$.calendarPanelOpen.set(true)
  void loadCalendar()
}

export function closeCalendarPanel() {
  ui$.calendarPanelOpen.set(false)
  calendar$.editor.set(null)
}

// The two share the right-hand slot: Tasks opened (from its button, or a due
// task pressed in the agenda) takes it over.
ui$.tasksPanelOpen.onChange(({ value }) => {
  if (value && ui$.calendarPanelOpen.peek()) closeCalendarPanel()
})

// The event editor belongs to the calendar it was opened from. However that
// calendar goes — a board or an account opened over the full view, the setting
// switched off — the editor goes with it, rather than lingering unseen and
// keeping mail's shortcuts at bay (AppHotkeys treats an open editor as modal).
ui$.calendarOpen.onChange(({ value }) => {
  if (!value) calendar$.editor.set(null)
})
ui$.calendarPanelOpen.onChange(({ value }) => {
  if (!value) calendar$.editor.set(null)
})

// A composer or reader tab opened while the calendar is showing (the rail's
// compose button, a shortcut, "Open mail") lives in the mail pane the calendar
// replaces, so make way for it.
compose$.activeTab.onChange(({ value }) => {
  if (value && ui$.calendarOpen.peek()) closeCalendar()
})

/** Whether the panel is on screen: open, not under the full view, and on a
 * window wide enough to show it (it hides below 900px, like Tasks). */
export function calendarPanelShowing(panelOpen: boolean, fullOpen: boolean, narrow: boolean): boolean {
  return panelOpen && !fullOpen && !narrow
}

/** What the calendar panel button does: show the panel (collapsing the full
 * view into it), or hide it. A window too narrow for the panel gets the full
 * view instead. */
export function toggleCalendarPanel() {
  if (isNarrowWindow()) {
    if (ui$.calendarOpen.peek()) closeCalendar()
    else openCalendar()
  } else if (calendarPanelShowing(ui$.calendarPanelOpen.peek(), ui$.calendarOpen.peek(), false)) {
    closeCalendarPanel()
  } else {
    openCalendarPanel()
  }
}

/** Reload the dates covered by the month, week and agenda. Discard responses
 * superseded by a newer load so rapid paging shows the latest dates. */
export async function loadCalendar() {
  const seq = ++loadSeq
  const weekStart = weekStartDay()
  const days = monthGrid(new Date(calendar$.month.peek()), weekStart)
  const day = new Date(calendar$.day.peek())
  const agenda = [day, new Date(day.getFullYear(), day.getMonth(), day.getDate() + AGENDA_DAYS - 1)]
  const grid = gridRange(days)
  const agendaRange = gridRange(agenda)
  const week = gridRange(weekGrid(day, weekStart))
  const from = Math.min(grid.from, agendaRange.from, week.from)
  const to = Math.max(grid.to, agendaRange.to, week.to)
  calendar$.loading.set(true)
  void loadSyncedCalendars()
  try {
    const res = await invoke<{ events?: CalendarItem[] }>('calendar.events', {
      from,
      to,
      include_tasks: settings$.tasksEnabled.peek(),
      time_zone: Intl.DateTimeFormat().resolvedOptions().timeZone,
      hidden_calendars: calendar$.hiddenCalendars.peek().map((key) => (key === LOCAL_CALENDAR ? '' : key)),
    })
    if (seq === loadSeq) calendar$.items.set(res?.events ?? [])
  } catch (error) {
    if (seq === loadSeq) showToast(errorMessage(error, t('calendar.loadFailed')), 'error')
  } finally {
    if (seq === loadSeq) calendar$.loading.set(false)
  }
}

/** Re-read which synced calendars there are. Quiet on failure: the
 * calendar still shows without their colours. */
export async function loadSyncedCalendars() {
  try {
    const res = await invoke<{ calendars?: SyncedCalendar[] }>('caldav.calendars')
    calendar$.calendars.set(res?.calendars ?? [])
  } catch (error) {
    console.warn('caldav.calendars failed', error)
  }
}

/** Ask the core to sync calendar accounts now, without waiting: changes
 * arrive as `calendar.changed`. Only when there is something to sync, and
 * not accounts set to sync only when asked: opening the calendar is not
 * asking. */
export function syncCalendarsInBackground() {
  if (calendar$.calendars.peek().length === 0) {
    // The list may not be loaded yet; the core does nothing without accounts.
    void loadSyncedCalendars().then(() => {
      if (calendar$.calendars.peek().length > 0) void invoke('caldav.sync', { automatic: true }).catch(() => {})
    })
    return
  }
  void invoke('caldav.sync', { automatic: true }).catch(() => {})
}

/** A calendar as a picker names it: with its account, since two accounts
 * can each have a "Personal". */
export function calendarLabel(calendar: SyncedCalendar, note = ''): string {
  // A primary calendar already goes by its account's name.
  const name =
    calendar.account_name && calendar.name !== calendar.account_name
      ? `${calendar.name} (${calendar.account_name})`
      : calendar.name
  return note ? `${name} · ${note}` : name
}

/** The synced calendar an item comes from, if any. */
export function calendarOf(item: Pick<CalendarItem, 'calendar'>, calendars: SyncedCalendar[]) {
  return item.calendar ? calendars.find((calendar) => calendar.id === item.calendar) : undefined
}

/** Page the month. The panel's agenda follows: to today in the current month,
 * to the first otherwise. */
export function shiftMonth(delta: number) {
  const month = new Date(calendar$.month.peek())
  const next = new Date(month.getFullYear(), month.getMonth() + delta, 1)
  const today = new Date()
  const current = next.getFullYear() === today.getFullYear() && next.getMonth() === today.getMonth()
  calendar$.month.set(next.getTime())
  calendar$.day.set(startOfDay(current ? today : next).getTime())
  void loadCalendar()
}

export function shiftWeek(delta: number) {
  const day = new Date(calendar$.day.peek())
  day.setDate(day.getDate() + delta * 7)
  selectDay(day)
}

export function goToToday() {
  calendar$.month.set(Date.now())
  calendar$.day.set(startOfDay(new Date()).getTime())
  void loadCalendar()
}

/** Select a date in the full calendar and start the panel's agenda there,
 * paging the month if the date is outside the current month. */
export function selectDay(day: Date) {
  calendar$.day.set(startOfDay(day).getTime())
  const month = new Date(calendar$.month.peek())
  if (day.getFullYear() !== month.getFullYear() || day.getMonth() !== month.getMonth()) {
    calendar$.month.set(new Date(day.getFullYear(), day.getMonth(), 1).getTime())
  }
  void loadCalendar()
}

/** Who an event is between, and its repeat: what a range leaves out. Null
 * when it could not be read, or is gone: the details still show the rest. */
export async function loadEventDetails(item: CalendarItem): Promise<EventDetails | null> {
  try {
    const details = await invoke<EventDetails>('calendar.get', { event_id: item.id, occurrence: item.occurrence })
    return details?.event ? details : null
  } catch (error) {
    console.warn('calendar.get failed', error)
    return null
  }
}

/** Who would invite the guests of an event in `calendar`; null when nobody
 * can yet (no mail account, or a calendar never synced). */
export async function loadGuestSender(
  eventId: string,
  calendar: string,
  sendFrom: string,
): Promise<GuestSender | null> {
  try {
    return await invoke<GuestSender>('calendar.guestSender', { event_id: eventId, calendar, send_from: sendFrom })
  } catch (error) {
    console.warn('calendar.guestSender failed', error)
    return null
  }
}

export async function createEvent(input: EventInput): Promise<boolean> {
  try {
    await invoke('calendar.create', input)
    calendar$.lastCalendar.set(input.calendar ?? '')
  } catch (error) {
    showToast(errorMessage(error, t('calendar.saveFailed')), 'error')
    return false
  }
  await loadCalendar()
  return true
}

export async function updateEvent(eventId: string, input: EventInput): Promise<boolean> {
  try {
    await invoke('calendar.update', { event_id: eventId, ...input })
  } catch (error) {
    showToast(errorMessage(error, t('calendar.saveFailed')), 'error')
    return false
  }
  await loadCalendar()
  return true
}

export function canRescheduleEvent(item: CalendarItem, calendars: SyncedCalendar[]): boolean {
  return item.source === 'event' && (!item.calendar || calendarOf(item, calendars)?.writable === true)
}

/** Whether one occurrence of `item` can be changed or deleted on its own: a
 * repeating event made by the user (an invitation's dates are its
 * organizer's). */
export function hasOwnOccurrences(item: CalendarItem): boolean {
  return item.source === 'event' && item.recurring && item.occurrence !== undefined
}

/** For a repeating event, ask whether a change is to this occurrence alone
 * or the whole series; null when the user backs out. Anything else is the
 * whole event. */
export async function askOccurrenceScope(
  item: CalendarItem,
  action: 'change' | 'move' | 'delete',
): Promise<'occurrence' | 'series' | null> {
  if (!hasOwnOccurrences(item)) return 'series'
  const choice = await chooseAction({
    title: t('calendar.scope.title'),
    message:
      action === 'delete'
        ? t('calendar.scope.delete')
        : action === 'move'
          ? t('calendar.scope.move')
          : t('calendar.scope.change'),
    confirmLabel: t('calendar.scope.this'),
    alternateLabel: t('calendar.scope.all'),
    cancelLabel: t('buttons.cancel'),
  })
  return choice === 'confirm' ? 'occurrence' : choice === 'alternate' ? 'series' : null
}

/** Give one occurrence of a repeating event its own times (see
 * [askOccurrenceScope]); `end` defaults to keeping its length. */
export async function rescheduleOccurrence(item: CalendarItem, start: number, end = start + (item.end - item.start)) {
  if ((start === item.start && end === item.end) || item.occurrence === undefined) return
  await updateEvent(item.id, {
    title: item.title,
    notes: item.notes,
    location: item.location,
    start,
    end,
    all_day: item.all_day,
    repeat: item.repeat,
    alerts: item.alerts ?? null,
    recurrence_id: item.occurrence,
  })
}

/** Move an event, or with `end` also change its length (a series: every
 * occurrence alike). */
export async function rescheduleEvent(item: CalendarItem, start: number, end = start + (item.end - item.start)) {
  if ((start === item.start && end === item.end) || !canRescheduleEvent(item, calendar$.calendars.peek())) return
  const original: EventInput = {
    title: item.title,
    notes: item.notes,
    location: item.location,
    start: item.start,
    end: item.end,
    all_day: item.all_day,
    repeat: item.repeat,
    alerts: item.alerts ?? null,
    occurrence_start: item.recurring ? (item.occurrence ?? item.start) : undefined,
  }
  await updateEvent(item.id, {
    ...original,
    start,
    end,
    original,
    repeat_as_shown: false,
  })
}

/** Delete an event, with an Undo that hands the core back what it removed:
 * an event on this device is otherwise gone for good, and a synced one is
 * deleted on its server at the next sync. */
export async function deleteEvent(eventId: string, recurrenceId?: number) {
  let restore: unknown = null
  try {
    const res = await invoke<{ restore?: unknown }>('calendar.delete', {
      event_id: eventId,
      ...(recurrenceId === undefined ? {} : { recurrence_id: recurrenceId }),
    })
    restore = res?.restore ?? null
  } catch (error) {
    showToast(errorMessage(error, t('calendar.saveFailed')), 'error')
    return
  }
  if (recurrenceId === undefined) clearInviteEvent(eventId)
  await loadCalendar()
  if (!restore) return
  showUndoToast(t('calendar.eventDeleted'), () => {
    void invoke('calendar.restore', { restore })
      .then(() => loadCalendar())
      .catch((error) => showToast(errorMessage(error, t('calendar.saveFailed')), 'error'))
  })
}

/** What pressing an item in the grid does: show an event's or invitation's
 * details (its editor and its mail are a button away), or a task in its list. */
export function openCalendarItem(item: CalendarItem) {
  if (item.source === 'task') {
    void openTasksPanel(item.list_id ?? '')
    return
  }
  calendar$.editor.set({ mode: 'view', item })
}

export async function openEventMail(threadId: string) {
  if (!threadId) return
  // The conversation opens in the mail pane, which the full calendar replaces;
  // without a tab of its own it would not otherwise make way. The panel sits
  // beside it and stays.
  closeCalendar()
  await openThreadTabById(threadId, t('tasks.mailNotFound'))
}

/** Show `changes` on every loaded copy of the invitation — the original, an
 * update to it, the same message in another folder — and only of the same
 * occurrence: an answer about one date is not one about the series. */
function updateInvite(message: Message, changes: Partial<Invite>) {
  const invite = message.invite
  if (!invite) return
  mail$.messages.set(
    mail$.messages
      .get()
      .map((loaded) =>
        loaded.account_id === message.account_id &&
        loaded.invite?.uid === invite.uid &&
        loaded.invite.recurrence_id === invite.recurrence_id
          ? { ...loaded, invite: { ...loaded.invite, ...changes } }
          : loaded,
      ),
  )
}

/** A loaded invitation whose event was just taken out of the calendar no
 * longer offers to take it out. */
function clearInviteEvent(eventId: string) {
  mail$.messages.set(
    mail$.messages
      .get()
      .map((message) =>
        message.invite?.event_id === eventId ? { ...message, invite: { ...message.invite, event_id: '' } } : message,
      ),
  )
}

/** Take a cancelled invitation out of the calendar: the occurrence it names,
 * or the whole event when the series is cancelled. Nothing is sent. */
export async function removeInviteFromCalendar(message: Message) {
  const invite = message.invite
  const eventId = invite?.event_id
  if (!invite || !eventId) return
  try {
    await invoke('invite.removeFromCalendar', { message: message.id })
  } catch (error) {
    showToast(errorMessage(error, t('calendar.saveFailed')), 'error')
    return
  }
  if (invite.recurrence_id === 0) {
    clearInviteEvent(eventId)
  } else {
    // Only this occurrence went: other cancelled dates of the series can
    // still be taken out.
    updateInvite(message, { event_id: '' })
  }
  if (calendarShowing()) void loadCalendar()
}

/** Put an answered invitation back in the calendar — after its event was
 * deleted — with the answer already given and nothing sent. */
export async function addInviteToCalendar(message: Message) {
  const invite = message.invite
  if (!invite) return
  let eventId = ''
  try {
    const res = await invoke<{ event_id?: string }>('invite.addToCalendar', {
      message: message.id,
      thread_id: message.thread_id,
    })
    eventId = res?.event_id ?? ''
  } catch (error) {
    showToast(errorMessage(error, t('calendar.saveFailed')), 'error')
    return
  }
  updateInvite(message, { event_id: eventId })
  if (calendarShowing()) void loadCalendar()
}

/** Answer an invitation: the core sends the organizer an iMIP reply, records
 * the answer and files the event in the calendar. The card shows it straight
 * away and goes back if the send fails. */
export async function respondToInvite(message: Message, response: InviteResponse) {
  const invite = message.invite
  if (!invite) return
  const previous = invite.response
  updateInvite(message, { response })
  try {
    const res = await invoke<{ event_id?: string }>('invite.respond', {
      message: message.id,
      thread_id: message.thread_id,
      response,
    })
    // Filed in the calendar now, or (declined) taken out of it. A declined
    // series takes its event out from under every message that pointed at it;
    // a declined occurrence leaves the series, and the other dates, in place.
    const eventId = res?.event_id ?? ''
    if (!eventId && invite.event_id && invite.recurrence_id === 0) clearInviteEvent(invite.event_id)
    updateInvite(message, { event_id: eventId })
  } catch (error) {
    updateInvite(message, { response: previous })
    showToast(errorMessage(error, t('invite.respondFailed')), 'error')
    return
  }
  if (calendarShowing()) void loadCalendar()
}
