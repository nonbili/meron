import { useTranslation } from '../../lib/i18n'
import {
  CalendarDays,
  CalendarCheck,
  CalendarHeart,
  HardDrive,
  CalendarPlus,
  SquareCheckBig,
  Bell,
  Hash,
} from 'lucide-react'
import { useEffect } from 'react'
import { useValue } from '@legendapp/state/react'
import {
  LOCAL_CALENDAR,
  calendar$,
  calendarLabel,
  loadSyncedCalendars,
  localCalendarOn,
  setLocalCalendarEnabled,
  takesNewEvents,
} from '../../states/calendar'
import { settings$, setCalendarEnabled, setTasksEnabled } from '../../states/settings'
import { SettingsGroup, ToggleRow, SelectRow } from './AccountSettingsRows'
import { CalendarAccountsPanel } from './CalendarAccountsPanel'
import { ALERT_MINUTES, ALL_DAY_ALERT_DAYS, NO_ALERT, alertLabel } from '../../lib/eventAlerts'

// Calendar and Tasks: whether they are on, their defaults, and the accounts
// they sync with (CalDAV calendars and task lists, Google Tasks).
export function SettingsCalendarsTasksSection() {
  const { t } = useTranslation()
  const tasksEnabled = useValue(settings$.tasksEnabled)
  const calendarEnabled = useValue(settings$.calendarEnabled)
  const weekNumbers = useValue(settings$.calendarWeekNumbers)
  const reminderLeadMinutes = useValue(settings$.reminderLeadMinutes)
  const reminderAllDayDays = useValue(settings$.reminderAllDayDays)
  const defaultCalendar = useValue(settings$.defaultCalendar)
  const inviteCalendar = useValue(settings$.inviteCalendar)
  const autoAddInvites = useValue(settings$.autoAddInvites)
  const localCalendarEnabled = useValue(settings$.localCalendarEnabled)
  const writableCalendars = useValue(calendar$.calendars).filter((calendar) => calendar.writable)
  const localOn = localCalendarOn(localCalendarEnabled, writableCalendars)
  const defaultGone =
    !!defaultCalendar &&
    !takesNewEvents(defaultCalendar === LOCAL_CALENDAR ? '' : defaultCalendar, writableCalendars, localOn)

  useEffect(() => {
    if (calendarEnabled) void loadSyncedCalendars()
  }, [calendarEnabled])

  return (
    <div className="flex flex-col gap-4">
      <SettingsGroup title={t('settings.sections.general')}>
        <ToggleRow
          icon={<CalendarDays size={15} />}
          title={t('settings.calendar.enable')}
          hint={t('settings.calendar.enableHint')}
          checked={calendarEnabled}
          onChange={() => setCalendarEnabled(!calendarEnabled)}
        />
        <ToggleRow
          icon={<SquareCheckBig size={15} />}
          title={t('settings.tasks.enable')}
          hint={t('settings.tasks.enableHint')}
          checked={tasksEnabled}
          onChange={() => setTasksEnabled(!tasksEnabled)}
        />
        {calendarEnabled && (
          <ToggleRow
            icon={<Hash size={15} />}
            title={t('settings.calendar.weekNumbers')}
            hint={t('settings.calendar.weekNumbersHint')}
            checked={weekNumbers}
            onChange={() => settings$.calendarWeekNumbers.set(!weekNumbers)}
          />
        )}
        {calendarEnabled && (
          <SelectRow
            icon={<Bell size={15} />}
            title={t('settings.calendar.reminderLead')}
            hint={t('settings.calendar.reminderLeadHint')}
            value={String(reminderLeadMinutes)}
            options={[NO_ALERT, ...ALERT_MINUTES].map((minutes) => ({
              value: String(minutes),
              label: alertLabel(minutes),
            }))}
            onChange={(value) => settings$.reminderLeadMinutes.set(Number(value))}
          />
        )}
        {calendarEnabled && (
          <SelectRow
            icon={<Bell size={15} />}
            title={t('settings.calendar.allDayAlert')}
            hint={t('settings.calendar.allDayAlertHint')}
            value={String(reminderAllDayDays)}
            options={[NO_ALERT, ...ALL_DAY_ALERT_DAYS].map((days) => ({
              value: String(days),
              label: alertLabel(days, true),
            }))}
            onChange={(value) => settings$.reminderAllDayDays.set(Number(value))}
          />
        )}
        {/* Only with a synced calendar for new events to go in instead. */}
        {calendarEnabled && writableCalendars.length > 0 && (
          <ToggleRow
            icon={<HardDrive size={15} />}
            title={t('settings.calendar.local')}
            hint={t('settings.calendar.localHint')}
            checked={localCalendarEnabled}
            onChange={() => void setLocalCalendarEnabled(!localCalendarEnabled)}
          />
        )}
        {calendarEnabled && (writableCalendars.length > 0 || defaultGone) && (
          <SelectRow
            icon={<CalendarHeart size={15} />}
            title={t('settings.calendar.defaultCalendar')}
            hint={t(defaultGone ? 'settings.calendar.defaultCalendarGone' : 'settings.calendar.defaultCalendarHint')}
            value={defaultCalendar}
            options={[
              // One since removed or made read-only is not replaced unasked.
              ...(defaultGone ? [{ value: defaultCalendar, label: t('calendar.chooseCalendar') }] : []),
              { value: '', label: t('settings.calendar.lastUsedCalendar') },
              ...(localOn ? [{ value: LOCAL_CALENDAR, label: t('calendar.onThisDevice') }] : []),
              ...writableCalendars.map((calendar) => ({ value: calendar.id, label: calendarLabel(calendar) })),
            ]}
            onChange={(value) => settings$.defaultCalendar.set(value)}
          />
        )}
        {calendarEnabled && (
          <ToggleRow
            icon={<CalendarPlus size={15} />}
            title={t('settings.calendar.autoAddInvites')}
            hint={t('settings.calendar.autoAddInvitesHint')}
            checked={autoAddInvites}
            onChange={() => settings$.autoAddInvites.set(!autoAddInvites)}
          />
        )}
        {calendarEnabled && writableCalendars.length > 0 && (
          <SelectRow
            icon={<CalendarCheck size={15} />}
            title={t('settings.calendar.inviteCalendar')}
            hint={t('settings.calendar.inviteCalendarHint')}
            // A calendar since removed or made read-only reads as this device,
            // as the core then files there; with this device's calendar off,
            // as the first that takes events.
            value={
              writableCalendars.some((calendar) => calendar.id === inviteCalendar)
                ? inviteCalendar
                : localOn
                  ? ''
                  : writableCalendars[0].id
            }
            options={[
              ...(localOn ? [{ value: '', label: t('calendar.onThisDevice') }] : []),
              ...writableCalendars.map((calendar) => ({ value: calendar.id, label: calendarLabel(calendar) })),
            ]}
            onChange={(value) => settings$.inviteCalendar.set(value)}
          />
        )}
      </SettingsGroup>

      {(calendarEnabled || tasksEnabled) && (
        <section data-setting-title={t('settings.calendars.accounts')} className="mt-2">
          <h3 className="mb-2 px-1 text-[0.75rem] font-semibold text-secondary">{t('settings.calendars.accounts')}</h3>
          <CalendarAccountsPanel />
        </section>
      )}
    </div>
  )
}
