import { useEffect, useRef, useState } from 'react'
import { Archive, BellOff, CalendarCheck, Clock, Code, Eye, Image as ImageIcon, Inbox, Pause, Send } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { onMeronServer } from '../../lib/gateway'
import { useTranslation } from '../../lib/i18n'
import {
  setAccountImages,
  setAccountConversationHtml,
  setAccountUnified,
  setAccountMuted,
  setAccountPaused,
  setAccountSaveSentCopy,
  setAccountInviteCalendar,
  setRSSSyncInterval,
} from '../../states/accounts'
import { calendar$, calendarLabel, loadSyncedCalendars, localCalendarOn } from '../../states/calendar'
import { mail$ } from '../../states/mail'
import { ensureAccountFolders, isNotifiableFolder, setFolderNotify } from '../../states/mailFolders'
import { setRssRetention } from '../../states/feeds'
import { settings$, setAccountSideNavHidden } from '../../states/settings'
import type { Account } from '../../types'
import { TextInput } from '../field/Field'
import { FolderSwitcher } from '../menu/FolderSwitcher'
import { NumberRow, SegmentedRow, SelectRow, SettingRow, SettingsGroup, ToggleRow } from './AccountSettingsRows'

/** The invitation calendar picker's value for "follow the app-wide choice". */
const FOLLOW_DEFAULT = '\u0000default'

function sentCopyDefault(account: Account): boolean {
  const host = account.smtp_host.trim().replace(/\.$/, '').toLowerCase()
  const providerSavesSent =
    account.auth_type === 'gmail_oauth' ||
    account.auth_type === 'outlook_oauth' ||
    [
      'smtp.gmail.com',
      'smtp.googlemail.com',
      'smtp-mail.outlook.com',
      'smtp.office365.com',
      'smtp.live.com',
      'smtp.hotmail.com',
    ].includes(host)
  return !providerSavesSent
}

// Which of a mail account's folders notify about new mail: the inbox always
// does, the rest are opted in one by one. Only the opted-in ones are listed, so
// the group stays short however many folders the account has; the rest are a
// pick away. The same switch as the folder's own menu, gathered in one place.
function FolderNotificationsGroup({ accountId }: { accountId: string }) {
  const { t } = useTranslation()
  const folders = useValue(mail$.foldersByAccount[accountId]) ?? []
  // Folders switched off here keep their row until the panel closes, so a
  // mis-click can be undone where it was made.
  const [kept, setKept] = useState<string[]>([])

  useEffect(() => {
    setKept([])
    void ensureAccountFolders(accountId, { refreshIfBootstrapOnly: true })
  }, [accountId])

  const notifiable = folders.filter(isNotifiableFolder)
  const listed = notifiable.filter((folder) => folder.notify || kept.includes(folder.id))
  const addLabel = t('settings.account.folderNotificationsAdd')

  return (
    <SettingsGroup title={t('settings.account.folderNotifications')}>
      <SettingRow
        title={t('folders.roles.inbox')}
        hint={t('settings.account.folderNotificationsHint')}
        control={
          <span className="text-xs font-normal text-secondary">{t('settings.account.folderNotificationsAlways')}</span>
        }
      />
      {listed.map((folder) => (
        <ToggleRow
          key={folder.id}
          title={folder.name || folder.id}
          checked={!!folder.notify}
          onChange={() => {
            if (folder.notify) setKept((ids) => (ids.includes(folder.id) ? ids : [...ids, folder.id]))
            void setFolderNotify(accountId, folder.id, !folder.notify, folder.name)
          }}
        />
      ))}
      {/* Always offered: the picker loads the folder list and reports on it itself. */}
      <div className="flex min-h-11 items-center px-1.5 py-2">
        <FolderSwitcher
          accountId={accountId}
          folderId=""
          label={addLabel}
          title={addLabel}
          labelClassName="text-xs font-normal text-accent"
          // Offer only what turning on would change: not the inbox and the
          // other folders that can't notify, nor the ones already on.
          takenFolderIds={folders.filter((folder) => !isNotifiableFolder(folder) || folder.notify).map((f) => f.id)}
          onSelect={(folderId) => {
            const folder = folders.find((item) => item.id === folderId)
            void setFolderNotify(accountId, folderId, true, folder?.name)
          }}
        />
      </div>
    </SettingsGroup>
  )
}

// The grouped toggle sections of the account panel: visibility,
// notifications/sync (incl. the RSS interval), and content rendering.
// `isLocal`: local folders, which have no inbox to merge, nothing to check or
// notify about, and nothing to send.
export function AccountTogglesSection({
  account,
  isRSS,
  isLocal = false,
}: {
  account: Account
  isRSS: boolean
  isLocal?: boolean
}) {
  const { t } = useTranslation()
  const hiddenSideNavAccounts = useValue(settings$.hiddenSideNavAccounts)
  const [rssIntervalVal, setRssIntervalVal] = useState('60')

  useEffect(() => {
    setRssIntervalVal(String(account.rss_sync_interval_minutes ?? 60))
  }, [account.id, account.rss_sync_interval_minutes])

  // Blank keeps all. Saved when editing ends, not per keystroke: lowering the
  // limit removes articles, and typing "50" passes through "5".
  const savedRetention = account.rss_retention_limit ? String(account.rss_retention_limit) : ''
  const [rssRetentionVal, setRssRetentionVal] = useState(savedRetention)
  useEffect(() => setRssRetentionVal(savedRetention), [account.id, savedRetention])
  // The panel stays mounted from one account to the next, and the confirm can
  // outlast that: only the account it was asked for takes its answer.
  const accountIdRef = useRef(account.id)
  accountIdRef.current = account.id
  const commitRSSRetention = async () => {
    const id = account.id
    const limit = Number(rssRetentionVal || 0)
    const typed = limit ? String(limit) : ''
    if (typed === savedRetention) {
      setRssRetentionVal(savedRetention)
      return
    }
    const saved = await setRssRetention(id, limit)
    if (accountIdRef.current === id) setRssRetentionVal(saved ? typed : savedRetention)
  }

  const inUnified = account.included_in_unified !== false
  const inSideNav = !hiddenSideNavAccounts.includes(account.id)
  const muted = account.muted ?? false
  const paused = account.paused ?? false
  const loadImages = account.load_remote_images ?? isRSS
  const conversationHtml = account.conversation_html ?? true
  const saveSentCopy = account.save_sent_copy ?? sentCopyDefault(account)
  const calendarEnabled = useValue(settings$.calendarEnabled)
  const appInviteCalendar = useValue(settings$.inviteCalendar)
  const writableCalendars = useValue(calendar$.calendars).filter((calendar) => calendar.writable)
  const localOn = localCalendarOn(useValue(settings$.localCalendarEnabled), writableCalendars)
  const takesInvites = !isRSS && !isLocal && calendarEnabled
  useEffect(() => {
    if (takesInvites) void loadSyncedCalendars()
  }, [takesInvites])
  const calendarName = (id: string) => {
    const calendar = writableCalendars.find((c) => c.id === id) ?? (localOn ? undefined : writableCalendars[0])
    return calendar ? calendarLabel(calendar) : t('calendar.onThisDevice')
  }
  // One since removed, made read-only or switched off follows the app-wide choice, as the
  // core then does.
  const ownInviteCalendar = account.invite_calendar
  const inviteCalendarValue =
    (ownInviteCalendar === '' && localOn) || writableCalendars.some((c) => c.id === ownInviteCalendar)
      ? (ownInviteCalendar as string)
      : FOLLOW_DEFAULT

  const updateRSSInterval = (value: string) => {
    setRssIntervalVal(value)
    if (!value.trim()) return
    const minutes = Number(value)
    if (!Number.isFinite(minutes)) return
    void setRSSSyncInterval(account.id, minutes)
  }

  return (
    <>
      <SettingsGroup title={t('settings.account.visibility')}>
        {!isLocal && (
          <ToggleRow
            icon={<Inbox size={15} />}
            title={t('settings.account.showInUnifiedInbox')}
            hint={t('settings.account.showInUnifiedInboxHint')}
            checked={inUnified}
            onChange={() => setAccountUnified(account.id, !inUnified)}
          />
        )}
        <ToggleRow
          icon={<Eye size={15} />}
          title={t('settings.account.showInSideNav')}
          hint={t('settings.account.showInSideNavHint')}
          checked={inSideNav}
          onChange={() => setAccountSideNavHidden(account.id, inSideNav)}
        />
      </SettingsGroup>

      {!isLocal && (
        <SettingsGroup title={t('settings.account.notificationsSync')}>
          <ToggleRow
            icon={<BellOff size={15} />}
            title={t('settings.account.muteNotifications')}
            hint={t('settings.account.muteNotificationsHint')}
            checked={muted}
            onChange={() => setAccountMuted(account.id, !muted)}
          />
          {/* A Meron server keeps which accounts are paused itself. */}
          {!onMeronServer() && (
            <ToggleRow
              icon={<Pause size={15} />}
              title={t('settings.account.pauseAccount')}
              hint={t('settings.account.pauseAccountHint')}
              checked={paused}
              onChange={() => setAccountPaused(account.id, !paused)}
            />
          )}
          {isRSS && (
            <NumberRow
              icon={<Clock size={15} />}
              title={t('settings.account.syncInterval')}
              value={rssIntervalVal}
              min={5}
              max={1440}
              step={5}
              suffix="min"
              onChange={updateRSSInterval}
            />
          )}
        </SettingsGroup>
      )}

      {isRSS && (
        <SettingsGroup title={t('feeds.settings.articles')}>
          <SettingRow
            icon={<Archive size={15} />}
            title={t('settings.account.rssRetention')}
            hint={t('settings.account.rssRetentionHint')}
            control={
              <TextInput
                inputMode="numeric"
                aria-label={t('settings.account.rssRetention')}
                placeholder={t('feeds.settings.all')}
                className="w-20 text-right font-semibold"
                value={rssRetentionVal}
                onChange={(event) => {
                  const value = event.target.value
                  if (/^\d*$/.test(value) && Number(value) <= 4294967295) setRssRetentionVal(value)
                }}
                onBlur={() => void commitRSSRetention()}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') event.currentTarget.blur()
                }}
              />
            }
          />
        </SettingsGroup>
      )}

      {!isRSS && !isLocal && <FolderNotificationsGroup accountId={account.id} />}

      <SettingsGroup title={t('settings.account.content')}>
        <ToggleRow
          icon={<ImageIcon size={15} />}
          title={t('settings.account.loadRemoteImages')}
          hint={t('settings.account.loadRemoteImagesHint')}
          checked={loadImages}
          onChange={() => setAccountImages(account.id, !loadImages)}
        />
        <SegmentedRow
          icon={<Code size={15} />}
          title={t('settings.account.conversationView')}
          value={conversationHtml ? 'html' : 'plain'}
          options={[
            { value: 'plain', label: t('settings.account.conversationPlain') },
            { value: 'html', label: 'HTML' },
          ]}
          onChange={(mode) => setAccountConversationHtml(account.id, mode === 'html')}
        />
        {!isRSS && !isLocal && (
          <ToggleRow
            icon={<Send size={15} />}
            title={t('settings.account.saveSentCopies')}
            hint={t('settings.account.saveSentCopiesHint')}
            checked={saveSentCopy}
            onChange={() => setAccountSaveSentCopy(account.id, !saveSentCopy)}
          />
        )}
        {takesInvites && writableCalendars.length > 0 && (
          <SelectRow
            icon={<CalendarCheck size={15} />}
            title={t('settings.calendar.inviteCalendar')}
            hint={t('settings.account.inviteCalendarHint')}
            value={inviteCalendarValue}
            options={[
              {
                value: FOLLOW_DEFAULT,
                label: t('calendar.alert.default', { value: calendarName(appInviteCalendar) }),
              },
              ...(localOn ? [{ value: '', label: t('calendar.onThisDevice') }] : []),
              ...writableCalendars.map((calendar) => ({ value: calendar.id, label: calendarLabel(calendar) })),
            ]}
            onChange={(value) => void setAccountInviteCalendar(account.id, value === FOLLOW_DEFAULT ? null : value)}
          />
        )}
      </SettingsGroup>
    </>
  )
}
