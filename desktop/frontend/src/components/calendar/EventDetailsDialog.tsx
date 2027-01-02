import {
  Bell,
  CalendarDays,
  Check,
  Clock,
  HelpCircle,
  MapPin,
  NotebookText,
  Pencil,
  Repeat,
  User,
  Users,
  X,
  type LucideIcon,
} from 'lucide-react'
import { useEffect, useState, type ReactNode } from 'react'
import { useValue } from '@legendapp/state/react'
import type { Attendee, EventDetails } from '../../generated/protocol'
import { formatDuration, formatEventRange } from '../../lib/date'
import { NO_ALERT, alertLabel } from '../../lib/eventAlerts'
import { dateLocale } from '../../lib/dateLocale'
import { useTranslation } from '../../lib/i18n'
import { describeRepeat, isPlainRepeat, parseRepeat } from '../../lib/repeatRule'
import { calendar$, calendarLabel, calendarOf, loadEventDetails, type CalendarItem } from '../../states/calendar'
import { settings$ } from '../../states/settings'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { Dialog } from '../dialog/Dialog'
import { LinkifiedText } from '../field/LinkifiedText'
import { EventActions } from './EventActions'
import { EventLocation } from './EventLocation'

const ANSWERS: Record<string, { icon: LucideIcon; label: string; className: string }> = {
  accepted: { icon: Check, label: 'invite.replyAccepted', className: 'text-emerald-600 dark:text-emerald-400' },
  tentative: { icon: HelpCircle, label: 'invite.replyTentative', className: 'text-secondary' },
  declined: { icon: X, label: 'invite.replyDeclined', className: 'text-rose-600 dark:text-rose-400' },
}

const OWN_ANSWERS: Record<string, string> = {
  accepted: 'invite.youAccepted',
  tentative: 'invite.youTentative',
  declined: 'invite.youDeclined',
  'needs-action': 'invite.notAnswered',
}

function Row({ icon: Icon, label, children }: { icon: LucideIcon; label: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 items-start gap-2.5">
      <dt className="mt-0.5 shrink-0 text-secondary" title={label}>
        <Icon size={13} aria-hidden />
        <span className="sr-only">{label}</span>
      </dt>
      <dd className="flex min-w-0 flex-1 flex-col gap-0.5">{children}</dd>
    </div>
  )
}

function Participant({ attendee }: { attendee: Attendee }) {
  const { t } = useTranslation()
  const name = attendee.name || attendee.addr
  const answer = ANSWERS[attendee.partstat]
  const Icon = answer?.icon
  const status = answer ? t(answer.label, { name }) : undefined
  return (
    <li className="flex min-w-0 items-center gap-1.5">
      <span className="min-w-0 truncate" title={attendee.addr}>
        {name}
      </span>
      {attendee.optional && <span className="shrink-0 text-secondary">{t('calendar.optional')}</span>}
      {Icon && (
        <span className={`shrink-0 ${answer.className}`} title={status}>
          <Icon size={12} aria-hidden />
          <span className="sr-only">{status}</span>
        </span>
      )}
    </li>
  )
}

/** How an event repeats, in words. */
function repeatText(item: CalendarItem, repeat: string, t: ReturnType<typeof useTranslation>['t']) {
  if (isPlainRepeat(repeat)) return t(`calendar.repeat.${repeat}`)
  const rule = repeat ? parseRepeat(repeat) : null
  if (rule) return describeRepeat(rule, t, dateLocale())
  // A rule that cannot be put in words here.
  if (item.source === 'invite') return t('invite.recurring')
  return t(item.calendar ? 'calendar.repeat.serverRule' : 'calendar.repeat.custom')
}

// An event to read, nothing in it a field: what pressing one in the calendar
// opens. Edit, where it can be changed, opens the editor in its place.
export function EventDetailsDialog({ item }: { item: CalendarItem }) {
  const { t } = useTranslation()
  const [details, setDetails] = useState<EventDetails | null>(null)
  const calendars = useValue(calendar$.calendars)
  const defaultMinutes = useValue(settings$.reminderLeadMinutes)
  const defaultDays = useValue(settings$.reminderAllDayDays)
  const calendar = calendarOf(item, calendars)
  const readOnly = !!calendar && !calendar.writable

  useEffect(() => {
    let current = true
    setDetails(null)
    void loadEventDetails(item).then((loaded) => {
      if (current) setDetails(loaded)
    })
    return () => {
      current = false
    }
  }, [item])

  const alertsAllDay = item.alerts_all_day ?? item.all_day
  const alerts =
    item.alerts == null
      ? [t('calendar.alert.default', { value: alertLabel(alertsAllDay ? defaultDays : defaultMinutes, alertsAllDay) })]
      : (item.alerts.length ? item.alerts : [NO_ALERT]).map((lead) => alertLabel(lead, alertsAllDay))
  const length = [item.all_day && t('invite.allDay'), formatDuration(item.start, item.end, item.all_day)]
    .filter(Boolean)
    .join(' · ')
  const organizer = details?.organizer
  const attendees = details?.attendees ?? []
  const ownAnswer = OWN_ANSWERS[details?.event?.response || item.response]
  const close = () => calendar$.editor.set(null)

  return (
    <Dialog
      onClose={close}
      aria-labelledby="event-details-title"
      className="flex max-h-[85vh] max-w-md flex-col gap-4 p-6"
    >
      <div className="flex items-start gap-3">
        <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-2xl bg-accent/10 text-accent">
          <CalendarDays size={17} />
        </div>
        <h2
          id="event-details-title"
          className="min-w-0 flex-1 self-center break-words text-[0.9375rem] font-bold tracking-tight select-text"
        >
          {item.title || t('invite.untitled')}
        </h2>
        <IconButton icon={X} iconSize={15} label={t('buttons.close')} size="sm" onClick={close} />
      </div>

      <dl className="flex min-h-0 flex-col gap-3 overflow-y-auto text-xs text-primary select-text">
        <Row icon={Clock} label={t('calendar.fields.starts')}>
          <span>{formatEventRange(item.start, item.end, item.all_day)}</span>
          {length && <span className="text-secondary">{length}</span>}
        </Row>
        {item.recurring && (
          <Row icon={Repeat} label={t('calendar.fields.repeat')}>
            {repeatText(item, item.repeat || details?.event?.repeat || '', t)}
          </Row>
        )}
        {item.location && (
          <Row icon={MapPin} label={t('calendar.fields.location')}>
            <EventLocation location={item.location} />
          </Row>
        )}
        <Row icon={CalendarDays} label={t('calendar.fields.calendar')}>
          <span className="flex min-w-0 items-center gap-1.5">
            <span
              className={`h-2.5 w-2.5 shrink-0 rounded-full ${calendar ? '' : 'bg-accent'}`}
              style={calendar ? { backgroundColor: calendar.color } : undefined}
              aria-hidden
            />
            <span className="min-w-0 break-words">
              {calendar
                ? calendarLabel(calendar, readOnly ? t('calendar.readOnly') : '')
                : !item.calendar && t('calendar.onThisDevice')}
            </span>
          </span>
        </Row>
        {organizer && (
          <Row icon={User} label={t('invite.organizer', { name: '' }).trim()}>
            <span className="break-words" title={organizer.addr}>
              {t('invite.organizer', { name: organizer.name || organizer.addr })}
            </span>
          </Row>
        )}
        {(attendees.length > 0 || ownAnswer) && (
          <Row icon={Users} label={t('calendar.participants')}>
            {ownAnswer && <span className="text-secondary">{t(ownAnswer)}</span>}
            {attendees.length > 0 && (
              <ul className="flex max-h-40 flex-col gap-0.5 overflow-y-auto" aria-label={t('calendar.participants')}>
                {attendees.map((attendee, index) => (
                  <Participant key={`${attendee.addr}:${index}`} attendee={attendee} />
                ))}
              </ul>
            )}
          </Row>
        )}
        <Row icon={Bell} label={t('calendar.alert.label')}>
          {alerts.map((alert, index) => (
            <span key={index}>{alert}</span>
          ))}
        </Row>
        {item.notes.trim() && (
          <Row icon={NotebookText} label={t('calendar.fields.notes')}>
            <div className="whitespace-pre-wrap break-words">
              <LinkifiedText text={item.notes} />
            </div>
          </Row>
        )}
      </dl>

      <div className="flex items-center gap-2">
        <EventActions item={item} readOnly={readOnly} />
        <div className="flex-1" />
        {!readOnly && (
          <Button size="sm" leftIcon={Pencil} onClick={() => calendar$.editor.set({ mode: 'edit', item })}>
            {t('buttons.edit')}
          </Button>
        )}
      </div>
    </Dialog>
  )
}
