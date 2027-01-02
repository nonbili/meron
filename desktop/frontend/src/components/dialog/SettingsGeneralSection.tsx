import { useTranslation } from '../../lib/i18n'
import {
  CalendarDays,
  CalendarRange,
  CircleUser,
  Clock,
  Image as ImageIcon,
  Inbox,
  Columns3,
  Lock,
  Globe,
  Bell,
  BellRing,
  RefreshCw,
  Keyboard,
  PanelTop,
  PanelTopClose,
  Contrast,
  AppWindow,
  Rows3,
  BellOff,
  Plus,
  Trash2,
  LogOut,
  MessageCircle,
} from 'lucide-react'
import { useEffect, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { railOffersAllChats } from '../../states/rail'
import { invoke } from '../../lib/bridge'
import { showToast, ui$ } from '../../states/ui'
import {
  settings$,
  appIconSupported$,
  appIconPlatform$,
  clampKanbanColumnWidth,
  KANBAN_COLUMN_MAX_WIDTH,
  KANBAN_COLUMN_MIN_WIDTH,
  setAllChatsSideNavVisible,
  setUnifiedInboxSideNavVisible,
  setCalendarSideNavVisible,
} from '../../states/settings'
import { update$ } from '../../states/update'
import { NumberRow, SettingRow, SettingsGroup, Switch, ToggleRow, SelectRow } from './AccountSettingsRows'
import { supportedI18nLanguages, languageNativeNames, type SupportedI18nLanguage } from '../../lib/i18n'
import { ThemeSettingsSection } from './ThemeSettingsSection'
import { FontSettingsSection } from './FontSettingsSection'
import { ProxySettingsSection } from './ProxySettingsCard'
import { ColorSwatchPicker } from '../field/ColorSwatchPicker'
import { isMac } from '../../lib/shortcuts'
import { FIRST_DAYS_OF_WEEK, type DateFormat, type FirstDayOfWeek, type TimeFormat } from '../../lib/dateLocale'
import { weekdayNames } from '../../lib/repeatRule'
import { offersMonochromeTrayIcon } from '../../lib/monochromeTrayIcon'
import { isWindowsPlatform } from '../../lib/platform'
import { appIconHintKey, parseAppIconColour } from '../../lib/appIconStyle'
import { setIntegratedTitlebar, windowChrome$ } from '../../lib/windowChrome'
import { SettingsBackupRow, SettingsStorageRows, SettingsLogsRow } from './SettingsMaintenanceRows'
import { isServedToWebBrowser } from '../../lib/servedToWebBrowser'
import { browserNotificationsSupported, subscribeWebNotifications } from '../../lib/webNotifications'
import { servedByGateway } from '../../lib/gateway'
import {
  gatewayPushSupported,
  gatewayPushWanted,
  onGatewayPushChange,
  setGatewayPush,
} from '../../lib/gatewayNotifications'
import { isQuietHoursTime, NEW_QUIET_RANGE, type QuietRange } from '../../lib/quietHours'
import { TimeInput } from '../field/TimeInput'
import { SignOutButton, useServedToWebBrowser } from './SignOutButton'

export function SettingsGeneralSection() {
  const { t, i18n } = useTranslation()
  const showRealAvatars = useValue(settings$.showRealAvatars)
  const showThreadAvatars = useValue(settings$.showThreadAvatars)
  const threadPreviewLine = useValue(settings$.threadPreviewLine)
  const showUnreadAccountBadge = useValue(settings$.showUnreadAccountBadge)
  const showUnifiedInbox = useValue(settings$.showUnifiedInboxInSideNav)
  const showAllChats = useValue(settings$.showAllChatsInSideNav)
  const offersAllChats = useValue(railOffersAllChats)
  const showCalendarInSideNav = useValue(settings$.showCalendarInSideNav)
  const calendarEnabled = useValue(settings$.calendarEnabled)
  const kanbanColumnWidth = useValue(settings$.kanbanColumnWidth)
  const kanbanLockScroll = useValue(settings$.kanbanLockScroll)
  const language = useValue(settings$.language)
  const timeFormat = useValue(settings$.timeFormat)
  const dateFormat = useValue(settings$.dateFormat)
  const firstDay = useValue(settings$.firstDayOfWeek)
  // Monday first.
  const weekdays = weekdayNames(i18n.language.replace('_', '-'), 'long')

  return (
    <div className="flex flex-col gap-4">
      <SettingsGroup title={t('settings.pages.appearance')}>
        <ThemeSettingsSection />
        <SelectRow
          icon={<Globe size={15} />}
          title={t('settings.language.label')}
          hint={t('settings.language.hint')}
          value={language || ''}
          options={[
            { value: '', label: t('settings.language.system') },
            ...supportedI18nLanguages.map((lang) => ({
              value: lang,
              label: languageNativeNames[lang],
            })),
          ]}
          onChange={(value) => {
            settings$.language.set(value === '' ? null : (value as SupportedI18nLanguage))
          }}
        />
        <SelectRow
          icon={<Clock size={15} />}
          title={t('settings.timeFormat.label')}
          value={timeFormat}
          options={[
            { value: 'system', label: t('settings.timeFormat.system') },
            { value: '12', label: t('settings.timeFormat.12') },
            { value: '24', label: t('settings.timeFormat.24') },
          ]}
          onChange={(value) => settings$.timeFormat.set(value as TimeFormat)}
        />
        <SelectRow
          icon={<CalendarDays size={15} />}
          title={t('settings.dateFormat.label')}
          value={dateFormat}
          options={[
            { value: 'system', label: t('settings.timeFormat.system') },
            { value: 'mdy', label: 'MM/DD/YYYY' },
            { value: 'dmy', label: 'DD/MM/YYYY' },
            { value: 'ymd', label: 'YYYY-MM-DD' },
          ]}
          onChange={(value) => settings$.dateFormat.set(value as DateFormat)}
        />
        <SelectRow
          icon={<CalendarRange size={15} />}
          title={t('settings.firstDayOfWeek.label')}
          value={firstDay}
          options={FIRST_DAYS_OF_WEEK.map((day) => ({
            value: day,
            label: day === 'system' ? t('settings.timeFormat.system') : weekdays[(Number(day) + 6) % 7],
          }))}
          onChange={(value) => settings$.firstDayOfWeek.set(value as FirstDayOfWeek)}
        />
        <ToggleRow
          icon={<ImageIcon size={15} />}
          title={t('settings.appearance.showSenderImages')}
          hint={t('settings.appearance.showSenderImagesHint')}
          checked={showRealAvatars}
          onChange={() => settings$.showRealAvatars.set(!showRealAvatars)}
        />
        <ToggleRow
          icon={<CircleUser size={15} />}
          title={t('settings.appearance.showThreadAvatars')}
          hint={t('settings.appearance.showThreadAvatarsHint')}
          checked={showThreadAvatars}
          onChange={() => settings$.showThreadAvatars.set(!showThreadAvatars)}
        />
        <ToggleRow
          icon={<Rows3 size={15} />}
          title={t('settings.appearance.threadPreviewLine')}
          hint={t('settings.appearance.threadPreviewLineHint')}
          checked={threadPreviewLine}
          onChange={() => settings$.threadPreviewLine.set(!threadPreviewLine)}
        />
        <AppIconRows />
        <TrayIconRow />
        <TaskbarUnreadBadgeRow />
      </SettingsGroup>

      <SettingsGroup title={t('settings.sections.notifications')} titleOfRow>
        <MacNotificationsRow />
        <BrowserNotificationsRow />
        <GatewayPushRow />
        <QuietHoursRows />
      </SettingsGroup>

      <SettingsGroup title={t('settings.sections.typography')}>
        <FontSettingsSection part="interface" />
      </SettingsGroup>

      <SettingsGroup title={t('settings.sections.sideNav')}>
        <ToggleRow
          icon={<Inbox size={15} />}
          title={t('settings.sideNav.showUnifiedInbox')}
          checked={showUnifiedInbox}
          onChange={() => setUnifiedInboxSideNavVisible(!showUnifiedInbox)}
        />
        {offersAllChats && (
          <ToggleRow
            icon={<MessageCircle size={15} />}
            title={t('settings.sideNav.showAllChats')}
            checked={showAllChats}
            onChange={() => setAllChatsSideNavVisible(!showAllChats)}
          />
        )}
        {calendarEnabled && (
          <ToggleRow
            icon={<CalendarDays size={15} />}
            title={t('settings.sideNav.showCalendar')}
            checked={showCalendarInSideNav}
            onChange={() => setCalendarSideNavVisible(!showCalendarInSideNav)}
          />
        )}
        <ToggleRow
          icon={<Inbox size={15} />}
          title={t('settings.appearance.showUnreadAccountBadge')}
          hint={t('settings.appearance.showUnreadAccountBadgeHint')}
          checked={showUnreadAccountBadge}
          onChange={() => settings$.showUnreadAccountBadge.set(!showUnreadAccountBadge)}
        />
      </SettingsGroup>

      <SettingsGroup title={t('settings.sections.kanban')}>
        <NumberRow
          icon={<Columns3 size={15} />}
          title={t('settings.kanban.columnWidth')}
          value={String(kanbanColumnWidth)}
          min={KANBAN_COLUMN_MIN_WIDTH}
          max={KANBAN_COLUMN_MAX_WIDTH}
          step={10}
          suffix="px"
          onChange={(value) => {
            const width = Number(value)
            if (Number.isFinite(width)) settings$.kanbanColumnWidth.set(clampKanbanColumnWidth(width))
          }}
        />
        <ToggleRow
          icon={<Lock size={15} />}
          title={t('settings.kanban.lockScroll')}
          hint={t('settings.kanban.lockScrollHint')}
          checked={kanbanLockScroll}
          onChange={() => settings$.kanbanLockScroll.set(!kanbanLockScroll)}
        />
      </SettingsGroup>

      <ProxySettingsSection />

      <SettingsGroup title={t('settings.sections.app')}>
        <SettingRow
          title={t('shortcuts.title')}
          hint={t('shortcuts.customizeHint')}
          control={
            <button
              onClick={() => ui$.shortcutsOpen.set(true)}
              className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-primary font-bold text-[0.625rem] cursor-pointer transition-colors"
            >
              <Keyboard size={12} />
              {t('shortcuts.customize')}
            </button>
          }
        />
        <CloseToTrayRow />
        <IntegratedTitlebarRow />
        <AutoUpdateRow />
        <SignOutRow />
      </SettingsGroup>

      <SettingsGroup title={t('settings.sections.data')}>
        <SettingsBackupRow />
        <SettingsStorageRows />
        <SettingsLogsRow />
      </SettingsGroup>
    </div>
  )
}

// Offered where the backend can replace the app's icon: the running app's on
// macOS and Windows, the desktop entry's on Linux. The icon keeps its drawing
// and takes the picked colour.
function AppIconRows() {
  const { t } = useTranslation()
  const supported = useValue(appIconSupported$)
  const platform = useValue(appIconPlatform$)
  const custom = useValue(settings$.appIconCustom)
  const colour = useValue(settings$.appIconColour)

  if (!supported) return null

  return (
    <>
      <ToggleRow
        icon={<AppWindow size={15} />}
        title={t('settings.appearance.appIconCustom')}
        hint={t(appIconHintKey(platform))}
        checked={custom}
        onChange={() => settings$.appIconCustom.set(!custom)}
      />
      {custom && (
        <SettingRow
          title={t('settings.appearance.appIconColour')}
          control={
            // Applied live while the picker is dragged: setAppIcon keeps only
            // the latest colour in flight.
            <ColorSwatchPicker
              value={colour}
              onChange={(color) => settings$.appIconColour.set(parseAppIconColour(color))}
              onPreview={(color) => settings$.appIconColour.set(parseAppIconColour(color))}
              label={t('settings.appearance.appIconColour')}
            />
          }
        />
      )}
    </>
  )
}

// macOS and Linux only: Windows keeps the colour icon.
function TrayIconRow() {
  const { t } = useTranslation()
  const monochromeTrayIcon = useValue(settings$.monochromeTrayIcon)

  if (!offersMonochromeTrayIcon(navigator.userAgent, navigator.platform ?? '')) return null

  return (
    <ToggleRow
      icon={<Contrast size={15} />}
      title={t('settings.appearance.monochromeTrayIcon')}
      hint={t('settings.appearance.monochromeTrayIconHint')}
      checked={monochromeTrayIcon}
      onChange={() => settings$.monochromeTrayIcon.set(!monochromeTrayIcon)}
    />
  )
}

// Windows only: overlays the inbox unread count on the taskbar icon.
function TaskbarUnreadBadgeRow() {
  const { t } = useTranslation()
  const showTaskbarUnreadBadge = useValue(settings$.showTaskbarUnreadBadge)

  if (!isWindowsPlatform(navigator.userAgent, navigator.platform ?? '')) return null

  return (
    <ToggleRow
      icon={<Bell size={15} />}
      title={t('settings.appearance.showTaskbarUnreadBadge')}
      hint={t('settings.appearance.showTaskbarUnreadBadgeHint')}
      checked={showTaskbarUnreadBadge}
      onChange={() => settings$.showTaskbarUnreadBadge.set(!showTaskbarUnreadBadge)}
    />
  )
}

// Daily ranges in which new mail raises no notification, each switched on or
// off on its own. The core reads the setting and marks arrivals inside an
// enabled range quiet. This device only, so not offered in the web version:
// there the server, in its own time zone, would decide for every browser.
function QuietHoursRows() {
  const { t } = useTranslation()
  const ranges = useValue(settings$.quietHours)
  const [web, setWeb] = useState<boolean | null>(null)
  useEffect(() => {
    let live = true
    void isServedToWebBrowser().then((value) => live && setWeb(value))
    return () => {
      live = false
    }
  }, [])
  const update = (next: QuietRange[]) => settings$.quietHours.set(next)
  const patch = (index: number, change: Partial<QuietRange>) =>
    update(settings$.quietHours.peek().map((range, i) => (i === index ? { ...range, ...change } : range)))
  if (web !== false) return null
  return (
    <>
      <SettingRow
        icon={<BellOff size={15} />}
        title={t('settings.quietHours.title')}
        hint={t('settings.quietHours.hint')}
        control={
          <button
            type="button"
            onClick={() => update([...ranges, NEW_QUIET_RANGE])}
            className="flex items-center gap-1 text-xs font-semibold text-accent hover:underline cursor-pointer"
          >
            <Plus size={12} /> {t('settings.quietHours.add')}
          </button>
        }
      />
      {ranges.map((range, index) => (
        <div key={index} className="flex items-center gap-2 px-3.5 py-2">
          <Switch
            checked={range.enabled}
            onChange={() => patch(index, { enabled: !range.enabled })}
            label={t('settings.quietHours.title')}
          />
          <div className={`flex flex-1 items-center justify-end gap-2 ${range.enabled ? '' : 'opacity-50'}`}>
            <QuietHoursTimeInput
              label={t('settings.quietHours.from')}
              value={range.start}
              onChange={(start) => patch(index, { start })}
            />
            <span className="text-xs text-secondary">–</span>
            <QuietHoursTimeInput
              label={t('settings.quietHours.until')}
              value={range.end}
              onChange={(end) => patch(index, { end })}
            />
          </div>
          <button
            type="button"
            onClick={() => update(settings$.quietHours.peek().filter((_, i) => i !== index))}
            className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full hover:bg-active text-secondary transition-colors cursor-pointer"
            aria-label={t('settings.quietHours.remove')}
            title={t('settings.quietHours.remove')}
          >
            <Trash2 size={13} />
          </button>
        </div>
      ))}
    </>
  )
}

function QuietHoursTimeInput({
  label,
  value,
  onChange,
}: {
  label: string
  value: string
  onChange: (value: string) => void
}) {
  // Held while typing: the input reports '' until a time is complete.
  const [draft, setDraft] = useState(value)
  useEffect(() => setDraft(value), [value])
  return (
    <TimeInput
      aria-label={label}
      title={label}
      value={draft}
      onChange={(next) => {
        setDraft(next)
        if (isQuietHoursTime(next) && next !== value) onChange(next)
      }}
      onBlur={() => setDraft(value)}
      className="w-28 font-semibold"
    />
  )
}

type NotificationPermission = 'granted' | 'denied' | 'undetermined' | 'unsupported'

// macOS only: whether the system lets Meron show notifications, which the user
// grants once and changes in System Settings. Re-read when the window regains
// focus, as that is where the user comes back from System Settings.
function MacNotificationsRow() {
  const { t } = useTranslation()
  const [status, setStatus] = useState<NotificationPermission | null>(null)
  const [asking, setAsking] = useState(false)

  useEffect(() => {
    if (!isMac) return
    let live = true
    const refresh = () => {
      invoke<{ status?: NotificationPermission }>('app.notificationPermission', {})
        .then((res) => live && setStatus(res?.status ?? 'unsupported'))
        .catch(() => live && setStatus('unsupported'))
    }
    refresh()
    window.addEventListener('focus', refresh)
    return () => {
      live = false
      window.removeEventListener('focus', refresh)
    }
  }, [])

  if (!isMac || status === null || status === 'unsupported') return null

  // Never asked yet: the button asks (the system prompt), as System Settings
  // has nothing to change until Meron has asked. Once answered it opens there.
  const undetermined = status === 'undetermined'
  const allow = () => {
    setAsking(true)
    invoke<{ status?: NotificationPermission }>('app.requestNotificationPermission', {})
      .then((res) => res?.status && setStatus(res.status))
      .catch(() => {})
      .finally(() => setAsking(false))
  }

  return (
    <SettingRow
      icon={<Bell size={15} />}
      title={t('settings.macNotifications.title')}
      hint={t('settings.macNotifications.hint')}
      control={
        <div className="flex items-center gap-2">
          <span className={status === 'granted' ? 'text-xs text-secondary' : 'text-xs text-rose-500'}>
            {status === 'granted'
              ? t('settings.macNotifications.granted')
              : status === 'denied'
                ? t('settings.macNotifications.denied')
                : t('settings.macNotifications.undetermined')}
          </span>
          <button
            type="button"
            onClick={undetermined ? allow : () => void invoke('app.openNotificationSettings', {}).catch(() => {})}
            disabled={asking}
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-primary font-bold text-[0.625rem] cursor-pointer transition-colors disabled:opacity-50 disabled:cursor-default"
          >
            {undetermined ? t('settings.macNotifications.allow') : t('settings.macNotifications.open')}
          </button>
        </div>
      }
    />
  )
}

// The web version: whether the browser lets this page show notifications,
// asked with a click, as browsers ignore a request no click led to. Once
// blocked, only the browser's site settings can change it.
function BrowserNotificationsRow() {
  const { t } = useTranslation()
  const [status, setStatus] = useState<NotificationPermission | null>(null)

  useEffect(() => {
    let live = true
    // Re-read on focus: the user may come back from the browser's site settings.
    const refresh = () => setStatus(Notification.permission === 'default' ? 'undetermined' : Notification.permission)
    void isServedToWebBrowser().then((web) => {
      if (!live || !web || !browserNotificationsSupported()) return
      refresh()
      window.addEventListener('focus', refresh)
    })
    return () => {
      live = false
      window.removeEventListener('focus', refresh)
    }
  }, [])

  if (status === null) return null

  const allow = () =>
    void Notification.requestPermission().then((answer) => {
      setStatus(answer === 'default' ? 'undetermined' : answer)
      if (answer === 'granted') subscribeWebNotifications()
    })

  return (
    <SettingRow
      icon={<Bell size={15} />}
      title={t('settings.macNotifications.title')}
      hint={t('settings.webNotifications.hint')}
      control={
        <div className="flex items-center gap-2">
          <span className={status === 'granted' ? 'text-xs text-secondary' : 'text-xs text-rose-500'}>
            {status === 'granted'
              ? t('settings.macNotifications.granted')
              : status === 'denied'
                ? t('settings.webNotifications.denied')
                : t('settings.macNotifications.undetermined')}
          </span>
          {status === 'undetermined' && (
            <button
              type="button"
              onClick={allow}
              className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-primary font-bold text-[0.625rem] cursor-pointer transition-colors"
            >
              {t('settings.macNotifications.allow')}
            </button>
          )}
        </div>
      }
    />
  )
}

// The page meron-server serves: whether the server pushes new mail to this
// browser while no page of it is open (lib/gatewayNotifications.ts). Turning
// it on also keeps this browser signed in while it goes unused.
function GatewayPushRow() {
  const { t } = useTranslation()
  const [supported, setSupported] = useState(false)
  const [on, setOn] = useState(false)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!servedByGateway()) return
    let live = true
    void gatewayPushSupported().then((ok) => {
      if (!live) return
      setSupported(ok)
      setOn(gatewayPushWanted())
    })
    const stop = onGatewayPushChange(setOn)
    return () => {
      live = false
      stop()
    }
  }, [])

  if (!supported) return null

  const toggle = () => {
    const next = !on
    setBusy(true)
    setGatewayPush(next)
      .then(() => setOn(next))
      .catch((error) => {
        console.error('gateway push', error)
        showToast(t('settings.gatewayPush.failed'), 'error')
      })
      .finally(() => setBusy(false))
  }

  return (
    <ToggleRow
      icon={<BellRing size={15} />}
      title={t('settings.gatewayPush.title')}
      hint={t('settings.gatewayPush.hint')}
      checked={on}
      disabled={busy}
      onChange={toggle}
    />
  )
}

// The web version: signing out on this browser.
function SignOutRow() {
  const { t } = useTranslation()
  if (!useServedToWebBrowser()) return null
  return (
    <SettingRow
      icon={<LogOut size={15} />}
      title={t('settings.signOut.title')}
      hint={t('settings.signOut.hint')}
      control={
        <SignOutButton className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl bg-hover hover:bg-active text-primary font-bold text-[0.625rem] cursor-pointer transition-colors" />
      }
    />
  )
}

// macOS has its own split between closing a window and quitting (⌘Q), so the
// close button's behaviour is only a choice elsewhere.
function CloseToTrayRow() {
  const { t } = useTranslation()
  const closeToTray = useValue(settings$.closeToTray)

  if (isMac) return null

  return (
    <ToggleRow
      icon={<PanelTopClose size={15} />}
      title={t('settings.window.closeToTray')}
      hint={t('settings.window.closeToTrayHint', { quit: t('tray.quitMeron') })}
      checked={closeToTray}
      onChange={() => settings$.closeToTray.set(!closeToTray)}
    />
  )
}

// Linux and Windows. The choice lives in Go (window.json), since it is
// needed before the window exists. Windows and Linux desktops with native
// server-side decorations apply it on restart, so the switch shows the saved choice.
function IntegratedTitlebarRow() {
  const { t } = useTranslation()
  const supported = useValue(windowChrome$.supported)
  const wanted = useValue(windowChrome$.wanted)

  if (!supported) return null

  return (
    <ToggleRow
      icon={<PanelTop size={15} />}
      title={t('settings.window.integratedTitlebar')}
      hint={t('settings.window.integratedTitlebarHint')}
      checked={wanted}
      onChange={() =>
        void setIntegratedTitlebar(!wanted)
          .then(() => {
            if (windowChrome$.wanted.peek() !== windowChrome$.integrated.peek()) {
              showToast(t('settings.window.restartToApply'), 'success', 4000)
            }
          })
          .catch(() => {})
      }
    />
  )
}

// Only meaningful where the app can actually replace itself; store-managed and
// dev builds get no toggle at all rather than one that does nothing.
function AutoUpdateRow() {
  const { t } = useTranslation()
  const status = useValue(update$.status)
  const autoUpdateCheck = useValue(settings$.autoUpdateCheck)

  if (!status.supported) return null

  return (
    <ToggleRow
      icon={<RefreshCw size={15} />}
      title={t('settings.updates.autoCheck')}
      hint={t('settings.updates.autoCheckHint')}
      checked={autoUpdateCheck}
      onChange={() => settings$.autoUpdateCheck.set(!autoUpdateCheck)}
    />
  )
}
