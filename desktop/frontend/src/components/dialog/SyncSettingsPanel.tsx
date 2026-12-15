import { useEffect, useMemo, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import {
  AlertTriangle,
  ArrowLeft,
  FolderOpen,
  Laptop,
  Link2,
  Plus,
  RefreshCw,
  Smartphone,
  Trash2,
  X,
} from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { accounts$ } from '../../states/accounts'
import {
  defaultSyncDeviceName,
  disableSync,
  dismissJoinSummary,
  enabledCategoryLabels,
  enableSync,
  formatSyncError,
  formatSyncRelativeTime,
  isSyncableAccount,
  joinSync,
  loadSyncState,
  pickSyncFolder,
  removeSyncDevice,
  saveSyncChoices,
  sync$,
  syncChoiceWarnings,
  syncNaturalAccountId,
  syncNow,
  syncJoinLocation,
  setSyncWebDavProxy,
  updateSyncWebDavPassword,
  type SyncChoices,
  type SyncDevice,
  type SyncTransport,
  type WebDavProxy,
} from '../../states/sync'
import { confirmAction, showToast } from '../../states/ui'
import { AccountAvatar } from '../avatar/AccountAvatar'
import { Button } from '../button/Button'
import { Checkbox } from '../field/Checkbox'
import { TextInput } from '../field/Field'
import { accountLabel } from '../threads/ThreadMoveCopyItems'
import { SegmentedRow, SelectRow, SettingRow, SettingsGroup, Switch, ToggleRow } from './AccountSettingsRows'
import { SyncAddDeviceDialog } from './SyncAddDeviceDialog'
import { Form } from '../field/Form'

type SyncAccountOption = {
  naturalId: string
  label: string
  avatarId: string
  avatarUrl?: string
  remoteDevices: string[]
}

export function SyncSettingsPanel() {
  const { t } = useTranslation()
  const status = useValue(sync$.status)
  const devices = useValue(sync$.devices)
  const choices = useValue(sync$.choices)
  const forwardingDevice = useValue(sync$.forwardingDevice)
  const accountsDirectory = useValue(sync$.accountsDirectory)
  const loaded = useValue(sync$.loaded)
  const joinSummary = useValue(sync$.joinSummary)
  const accounts = useValue(accounts$)

  const [deviceName, setDeviceName] = useState('')
  const [folderPath, setFolderPath] = useState('')
  const [transport, setTransport] = useState<SyncTransport>('folder')
  const [url, setUrl] = useState('')
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [proxy, setProxy] = useState<WebDavProxy>('global')
  const [newPassword, setNewPassword] = useState('')
  const [joinOpen, setJoinOpen] = useState(false)
  const [joinCode, setJoinCode] = useState('')
  const [addDeviceOpen, setAddDeviceOpen] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [nowMs, setNowMs] = useState(() => Date.now())
  const inviteLocation = useMemo(() => syncJoinLocation(joinCode.trim()), [joinCode])
  const joinIncludesPassword = joinOpen && inviteLocation?.type === 'webdav' && inviteLocation.includesPassword
  const webdavReady = !!(url.trim() && username.trim() && (password || joinIncludesPassword))
  const webdavTarget = { webdav: { url: url.trim(), username: username.trim(), password, proxy } }
  const proxyOptions: { value: WebDavProxy; label: string }[] = [
    { value: 'global', label: t('settings.network.modeGlobal') },
    { value: 'direct', label: t('settings.network.modeDirect') },
  ]

  useEffect(() => {
    void loadSyncState().catch((err) => setError(formatSyncError(String(err), t)))
    void defaultSyncDeviceName().then((name) => {
      setDeviceName((current) => current || name)
    })
  }, [])

  useEffect(() => {
    if (status.folder_path) setFolderPath(status.folder_path)
  }, [status.folder_path])

  useEffect(() => {
    const timer = window.setInterval(() => setNowMs(Date.now()), 30_000)
    return () => window.clearInterval(timer)
  }, [])

  const thisDevice = devices.find((device) => device.this_device)
  const activeDevices = useMemo(() => devices.filter((device) => !device.pending), [devices])

  const syncableAccounts = useMemo(() => accounts.filter(isSyncableAccount), [accounts])

  const accountOptions = useMemo<SyncAccountOption[]>(() => {
    const localByNatural = new Map<string, SyncAccountOption>()
    for (const account of syncableAccounts) {
      const naturalId = syncNaturalAccountId(account)
      localByNatural.set(naturalId, {
        naturalId,
        label: accountLabel(account),
        avatarId: account.id,
        avatarUrl: account.avatar_url,
        remoteDevices: [],
      })
    }

    const remoteByNatural = new Map<string, SyncAccountOption>()
    for (const entry of accountsDirectory) {
      const naturalId = entry.engine === 'rss' ? entry.id : entry.email.trim().toLowerCase() || entry.id
      if (localByNatural.has(naturalId)) continue
      const existing = remoteByNatural.get(naturalId)
      const deviceLabel = entry.device_name || entry.device_id
      if (existing) {
        if (deviceLabel && !existing.remoteDevices.includes(deviceLabel)) {
          existing.remoteDevices.push(deviceLabel)
        }
      } else {
        remoteByNatural.set(naturalId, {
          naturalId,
          label: entry.email || entry.id,
          avatarId: naturalId,
          avatarUrl: entry.avatar_url || undefined,
          remoteDevices: deviceLabel ? [deviceLabel] : [],
        })
      }
    }

    return [...localByNatural.values(), ...remoteByNatural.values()]
  }, [syncableAccounts, accountsDirectory])

  const warnings = useMemo(
    () => (status.enabled ? syncChoiceWarnings(devices, choices, t) : []),
    [status.enabled, devices, choices, t],
  )

  const run = async (action: () => Promise<void>) => {
    if (busy) return
    setBusy(true)
    setError('')
    try {
      await action()
    } catch (err) {
      setError(formatSyncError(err instanceof Error ? err.message : String(err), t))
    } finally {
      setBusy(false)
    }
  }

  const chooseFolder = async (): Promise<string | null> => {
    try {
      const picked = await pickSyncFolder(t('sync.folder.pickTitle'), folderPath)
      if (picked) {
        setFolderPath(picked)
        setError('')
      }
      return picked
    } catch (err) {
      setError(formatSyncError(err instanceof Error ? err.message : String(err), t))
      return null
    }
  }

  const toggleSync = async () => {
    if (status.enabled) {
      const confirmed = await confirmAction({
        title: t('sync.disable.title'),
        message: t('sync.disable.message'),
        confirmLabel: t('sync.disable.confirm'),
        cancelLabel: t('buttons.cancel'),
        tone: 'danger',
      })
      if (!confirmed) return
      await run(async () => {
        await disableSync()
        setNewPassword('')
      })
      return
    }

    if (transport === 'webdav' && !webdavReady) return
    let targetFolder = folderPath.trim()
    if (transport === 'folder' && !targetFolder) {
      const picked = await chooseFolder()
      if (!picked) return
      targetFolder = picked
    }
    const name = deviceName.trim() || (await defaultSyncDeviceName())
    setDeviceName(name)
    await run(async () => {
      await enableSync(transport === 'webdav' ? webdavTarget : { folder_path: targetFolder }, name)
      setPassword('')
    })
  }

  const submitJoin = async () => {
    const code = joinCode.trim()
    const targetFolder = folderPath.trim()
    const name = deviceName.trim() || (await defaultSyncDeviceName())
    if (!code || (transport === 'webdav' ? !webdavReady : !targetFolder)) return
    await run(async () => {
      await joinSync(transport === 'webdav' ? webdavTarget : { folder_path: targetFolder }, name, code)
      setPassword('')
      setJoinOpen(false)
      setJoinCode('')
    })
  }

  const updateChoices = async (next: SyncChoices, nextForwarding?: string | null) => {
    await run(async () => {
      await saveSyncChoices(next, nextForwarding)
    })
  }

  const togglePasswords = async () => {
    const nextValue = !choices.passwords
    if (nextValue) {
      const confirmed = await confirmAction({
        title: t('sync.confirmPasswords.title'),
        message: t('sync.confirmPasswords.message'),
        confirmLabel: t('sync.confirmPasswords.confirm'),
        cancelLabel: t('buttons.cancel'),
        tone: 'danger',
      })
      if (!confirmed) return
    }
    await updateChoices({ ...choices, passwords: nextValue })
  }

  const togglePgpOwn = async () => {
    const nextValue = !choices.pgp_own
    if (nextValue) {
      const confirmed = await confirmAction({
        title: t('sync.confirmPgpOwn.title'),
        message: t('sync.confirmPgpOwn.message'),
        confirmLabel: t('sync.confirmPgpOwn.confirm'),
        cancelLabel: t('buttons.cancel'),
        tone: 'danger',
      })
      if (!confirmed) return
    }
    await updateChoices({ ...choices, pgp_own: nextValue })
  }

  const removeDevice = async (device: SyncDevice) => {
    const name = device.name || device.device_id
    const confirmed = await confirmAction({
      title: t('sync.removeDevice.title', { name }),
      message: t('sync.removeDevice.message', { name }),
      confirmLabel: t('sync.removeDevice.confirm'),
      cancelLabel: t('buttons.cancel'),
      tone: 'danger',
    })
    if (!confirmed) return
    await run(async () => {
      await removeSyncDevice(device.device_id)
      showToast(t('sync.removeDevice.done', { name }))
    })
  }

  const statusLine = () => {
    if (status.removed) return t('sync.status.removed')
    if (status.last_error) return formatSyncError(status.last_error, t, status.error_kind)
    if (status.waiting_for_confirmation) {
      return status.waiting_for
        ? t('sync.status.waitingFor', { device: status.waiting_for })
        : t('sync.status.waitingForConfirmation')
    }
    if (status.last_sync_ms) {
      return t('sync.status.syncedAt', { time: formatSyncRelativeTime(status.last_sync_ms, nowMs, t) })
    }
    return t('sync.status.notSyncedYet')
  }

  const changeJoinCode = (code: string) => {
    setJoinCode(code)
    const location = syncJoinLocation(code.trim())
    if (location) setTransport(location.type)
    if (location?.type === 'webdav') {
      setUrl(location.url)
      setUsername(location.username)
      setPassword('')
    }
  }

  const transportFields = (joining: boolean) => (
    <>
      <SegmentedRow
        title={t('sync.storage')}
        value={transport}
        options={[
          { value: 'folder', label: t('mcp.folder') },
          { value: 'webdav', label: 'WebDAV' },
        ]}
        onChange={(value) => {
          setTransport(value)
          setError('')
        }}
      />
      {transport === 'folder' ? (
        <SettingRow
          title={t('sync.folder.label')}
          hint={t(joining ? 'sync.folder.joinHint' : 'sync.folder.hint')}
          control={
            <div className="flex items-center gap-2">
              {folderPath && (
                <span className="max-w-44 truncate font-mono text-[0.6875rem] text-secondary" title={folderPath}>
                  {folderPath}
                </span>
              )}
              <Button type="button" variant="secondary" leftIcon={FolderOpen} onClick={() => void chooseFolder()}>
                {t('sync.folder.choose')}
              </Button>
            </div>
          }
        />
      ) : (
        <>
          <SettingRow
            title={t('sync.webdav.url')}
            control={
              <TextInput
                type="url"
                aria-label={t('sync.webdav.url')}
                value={url}
                readOnly={joinIncludesPassword}
                onChange={(event) => setUrl(event.target.value)}
                className="w-52"
              />
            }
          />
          <SettingRow
            title={t('accounts.fields.username')}
            control={
              <TextInput
                aria-label={t('accounts.fields.username')}
                value={username}
                readOnly={joinIncludesPassword}
                onChange={(event) => setUsername(event.target.value)}
                className="w-52"
              />
            }
          />
          {!joinIncludesPassword && (
            <SettingRow
              title={t('accounts.fields.password')}
              control={
                <TextInput
                  type="password"
                  aria-label={t('accounts.fields.password')}
                  value={password}
                  onChange={(event) => setPassword(event.target.value)}
                  className="w-52"
                />
              }
            />
          )}
          <SegmentedRow
            title={t('settings.network.proxy')}
            hint={t('sync.webdav.proxyHint')}
            value={proxy}
            options={proxyOptions}
            onChange={setProxy}
          />
        </>
      )}
    </>
  )

  if (!loaded) {
    return <p className="text-xs text-secondary">{t('common.loading')}</p>
  }

  if (joinOpen && !status.enabled) {
    return (
      <Form
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault()
          void submitJoin()
        }}
      >
        <div className="flex items-center gap-2">
          <button
            type="button"
            aria-label={t('buttons.back')}
            title={t('buttons.back')}
            onClick={() => {
              setJoinOpen(false)
              setError('')
            }}
            className="flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-lg text-secondary transition-colors hover:bg-active hover:text-primary"
          >
            <ArrowLeft size={16} />
          </button>
          <h2 className="truncate text-base font-bold leading-tight tracking-tight">{t('sync.join.title')}</h2>
        </div>

        {error && (
          <p role="alert" className="rounded-xl bg-rose-500/10 px-3.5 py-2 text-xs text-rose-500">
            {error}
          </p>
        )}

        <SettingsGroup title={t('sync.join.codeGroup')}>
          <div className="flex flex-col gap-2 px-3.5 py-3">
            <p className="text-xs text-secondary">{t('sync.join.codeHint')}</p>
            <textarea
              required
              autoFocus
              rows={3}
              aria-label={t('sync.join.codeLabel')}
              placeholder={t('sync.join.codePlaceholder')}
              value={joinCode}
              onChange={(event) => changeJoinCode(event.target.value)}
              className="w-full resize-none rounded-xl border border-border bg-chats p-2.5 font-mono text-[0.6875rem] leading-relaxed text-primary"
            />
          </div>
        </SettingsGroup>

        <SettingsGroup title={t('sync.setup.thisDevice')}>
          <SettingRow
            title={t('sync.deviceName')}
            control={
              <TextInput
                required
                maxLength={256}
                aria-label={t('sync.deviceName')}
                value={deviceName}
                onChange={(event) => setDeviceName(event.target.value)}
                className="w-52 font-semibold"
              />
            }
          />
          {transportFields(true)}
        </SettingsGroup>

        <div className="flex items-center justify-end gap-2">
          <Button
            type="button"
            variant="ghost"
            onClick={() => {
              setJoinOpen(false)
              setError('')
            }}
          >
            {t('buttons.cancel')}
          </Button>
          <Button
            type="submit"
            variant="primary"
            disabled={
              busy ||
              !joinCode.trim() ||
              !deviceName.trim() ||
              (transport === 'webdav' ? !webdavReady : !folderPath.trim())
            }
          >
            {t('sync.join.action')}
          </Button>
        </div>
      </Form>
    )
  }

  return (
    <div className="flex flex-col gap-4">
      {error && (
        <p role="alert" className="rounded-xl bg-rose-500/10 px-3.5 py-2 text-xs text-rose-500">
          {error}
        </p>
      )}

      {joinSummary && (
        <div className="flex items-start gap-3 rounded-2xl border border-accent/25 bg-accent/10 px-4 py-3 text-xs text-primary">
          <div className="min-w-0 flex-1">
            <p className="font-semibold">{t('sync.joinSummary.title')}</p>
            {joinSummary.accounts > 0 && (
              <p className="mt-0.5 text-secondary">
                {t('sync.joinSummary.accountsMerged', { count: joinSummary.accounts })}
              </p>
            )}
            {joinSummary.feedsRefetched.length > 0 && (
              <p className="mt-0.5 text-secondary">
                {t('sync.joinSummary.feedsRefetched', { count: joinSummary.feedsRefetched.length })}
              </p>
            )}
          </div>
          <button
            type="button"
            aria-label={t('buttons.close')}
            onClick={dismissJoinSummary}
            className="flex h-6 w-6 shrink-0 cursor-pointer items-center justify-center rounded-lg text-secondary hover:bg-active hover:text-primary"
          >
            <X size={13} />
          </button>
        </div>
      )}

      <SettingsGroup title={t('sync.title')}>
        <ToggleRow
          title={t('sync.enable')}
          hint={t('sync.description')}
          checked={status.enabled}
          disabled={busy || (!status.enabled && transport === 'webdav' && !webdavReady)}
          onChange={() => void toggleSync()}
        />

        {status.enabled ? (
          <>
            <SettingRow
              title={t('sync.deviceName')}
              control={
                <span className="text-xs font-semibold text-primary">
                  {thisDevice?.name || deviceName || status.device_id || '—'}
                </span>
              }
            />
            {status.transport_kind === 'webdav' ? (
              <>
                <SettingRow
                  title={t('sync.webdav.url')}
                  control={
                    <span className="max-w-72 truncate text-xs" title={status.webdav_url ?? ''}>
                      {status.webdav_url}
                    </span>
                  }
                />
                <SettingRow
                  title={t('accounts.fields.username')}
                  control={<span className="max-w-72 truncate text-xs">{status.webdav_username}</span>}
                />
                <SettingRow
                  title={t('sync.webdav.updatePassword')}
                  control={
                    <Form
                      className="flex items-center gap-2"
                      onSubmit={(event) => {
                        event.preventDefault()
                        if (newPassword)
                          void run(async () => {
                            await updateSyncWebDavPassword(newPassword)
                            setNewPassword('')
                          })
                      }}
                    >
                      <TextInput
                        type="password"
                        aria-label={t('sync.webdav.updatePassword')}
                        value={newPassword}
                        onChange={(event) => setNewPassword(event.target.value)}
                        className="w-44"
                      />
                      <Button type="submit" size="sm" variant="secondary" disabled={busy || !newPassword}>
                        {t('buttons.save')}
                      </Button>
                    </Form>
                  }
                />
                <SegmentedRow
                  title={t('settings.network.proxy')}
                  hint={t('sync.webdav.proxyHint')}
                  value={status.webdav_proxy ?? 'global'}
                  options={proxyOptions}
                  disabled={busy}
                  onChange={(next) => void run(() => setSyncWebDavProxy(next))}
                />
              </>
            ) : (
              <SettingRow
                title={t('sync.folder.label')}
                control={
                  <span
                    className="max-w-72 truncate font-mono text-[0.6875rem] text-secondary select-text"
                    title={status.folder_path || ''}
                  >
                    {status.folder_path || '—'}
                  </span>
                }
              />
            )}
            <SettingRow
              title={t('sync.status.label')}
              control={
                <div className="flex items-center gap-2.5">
                  <span
                    className={`text-xs font-medium ${
                      status.removed || status.last_error
                        ? 'text-rose-500'
                        : status.waiting_for_confirmation
                          ? 'text-amber-600 dark:text-amber-400'
                          : 'text-secondary'
                    }`}
                  >
                    {statusLine()}
                  </span>
                  <Button
                    variant="secondary"
                    size="sm"
                    leftIcon={RefreshCw}
                    disabled={busy || status.removed}
                    onClick={() =>
                      void run(async () => {
                        await syncNow()
                      })
                    }
                  >
                    {t('sync.syncNow')}
                  </Button>
                </div>
              }
            />
          </>
        ) : (
          <>
            <SettingRow
              title={t('sync.deviceName')}
              control={
                <TextInput
                  maxLength={256}
                  aria-label={t('sync.deviceName')}
                  value={deviceName}
                  onChange={(event) => setDeviceName(event.target.value)}
                  className="w-52 font-semibold"
                />
              }
            />
            {transportFields(false)}
            <div className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5">
              <p className="text-[0.6875rem] text-secondary">{t('sync.setup.hint')}</p>
              <div className="flex items-center gap-2">
                <Button
                  variant="secondary"
                  leftIcon={Link2}
                  disabled={busy}
                  onClick={() => {
                    setError('')
                    setJoinOpen(true)
                  }}
                >
                  {t('sync.join.button')}
                </Button>
              </div>
            </div>
          </>
        )}
      </SettingsGroup>

      {status.enabled && (
        <>
          <SettingsGroup title={t('sync.devicesTitle', { count: devices.length })}>
            {devices.length === 0 ? (
              <p className="px-3.5 py-3 text-xs text-secondary">{t('sync.noDevices')}</p>
            ) : (
              devices.map((device) => {
                const categories = enabledCategoryLabels(device.this_device ? choices : device.choices, t)
                const PlatformIcon = device.platform === 'mobile' ? Smartphone : Laptop
                const platformLabel =
                  device.platform === 'mobile'
                    ? t('sync.platform.mobile')
                    : device.platform === 'desktop'
                      ? t('sync.platform.desktop')
                      : ''
                return (
                  <div key={device.device_id} className="flex items-start gap-3 px-3.5 py-2.5">
                    <span className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-active text-secondary">
                      <PlatformIcon size={14} />
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="truncate text-xs font-semibold text-primary">
                          {device.name || device.device_id}
                        </span>
                        {platformLabel && (
                          <span className="rounded-md bg-active px-1.5 py-0.5 text-[0.625rem] font-semibold text-secondary">
                            {platformLabel}
                          </span>
                        )}
                        {device.this_device && (
                          <span className="rounded-md bg-accent/15 px-1.5 py-0.5 text-[0.625rem] font-semibold text-accent">
                            {t('sync.thisDevice')}
                          </span>
                        )}
                        {device.pending && (
                          <span className="rounded-md bg-amber-500/15 px-1.5 py-0.5 text-[0.625rem] font-semibold text-amber-600 dark:text-amber-400">
                            {t('sync.waitingForConfirmation')}
                          </span>
                        )}
                      </div>
                      <p className="mt-0.5 text-[0.6875rem] text-secondary">
                        {device.last_sync_ms
                          ? t('sync.deviceLastSync', { time: formatSyncRelativeTime(device.last_sync_ms, nowMs, t) })
                          : t('sync.status.notSyncedYet')}
                      </p>
                      {categories.length > 0 && (
                        <p className="mt-1 text-[0.6875rem] leading-snug text-secondary">{categories.join(' · ')}</p>
                      )}
                    </div>
                    <Button
                      variant="ghost"
                      size="sm"
                      leftIcon={Trash2}
                      disabled={busy || status.removed}
                      onClick={() => void removeDevice(device)}
                    >
                      {t('sync.removeDevice.action')}
                    </Button>
                  </div>
                )
              })
            )}
            <div className="px-3.5 py-2">
              <button
                type="button"
                disabled={busy || status.removed || status.waiting_for_confirmation}
                onClick={() => setAddDeviceOpen(true)}
                className="flex cursor-pointer items-center gap-1 text-xs font-semibold text-accent hover:underline disabled:cursor-default disabled:opacity-50"
              >
                <Plus size={12} /> {t('sync.addDevice.button')}
              </button>
            </div>
          </SettingsGroup>

          {warnings.length > 0 && (
            <div
              role="status"
              className="flex items-start gap-2.5 rounded-2xl border border-amber-500/25 bg-amber-500/10 px-3.5 py-2.5 text-xs text-amber-700 dark:text-amber-300"
            >
              <AlertTriangle size={14} className="mt-0.5 shrink-0" />
              <ul className="flex flex-col gap-1">
                {warnings.map((warning) => (
                  <li key={warning}>{warning}</li>
                ))}
              </ul>
            </div>
          )}

          <SettingsGroup title={t('sync.whatToSync')}>
            <ToggleRow
              title={t('sync.categories.mailAccounts')}
              hint={t('sync.categories.mailAccountsHint')}
              checked={choices.mail_accounts}
              onChange={() => void updateChoices({ ...choices, mail_accounts: !choices.mail_accounts })}
            />
            <SubToggleRow
              title={t('sync.categories.accountPrefs')}
              hint={t('sync.categories.accountPrefsHint')}
              checked={choices.account_prefs}
              disabled={!choices.mail_accounts && !choices.rss}
              onChange={() => void updateChoices({ ...choices, account_prefs: !choices.account_prefs })}
            />
            <SubToggleRow
              title={t('sync.categories.passwords')}
              hint={t('sync.categories.passwordsHint')}
              checked={choices.passwords}
              disabled={!choices.mail_accounts && !choices.dav_accounts && !choices.settings}
              onChange={() => void togglePasswords()}
            />
            <ToggleRow
              title={t('sync.categories.davAccounts')}
              hint={t('sync.categories.davAccountsHint')}
              checked={choices.dav_accounts}
              onChange={() => void updateChoices({ ...choices, dav_accounts: !choices.dav_accounts })}
            />
            <ToggleRow
              title={t('sync.categories.appSettings')}
              hint={t('sync.categories.appSettingsHint')}
              checked={choices.settings}
              onChange={() => void updateChoices({ ...choices, settings: !choices.settings })}
            />
            <SubToggleRow
              title={t('sync.categories.appearance')}
              hint={t('sync.categories.appearanceHint')}
              checked={choices.appearance}
              disabled={!choices.settings}
              onChange={() => void updateChoices({ ...choices, appearance: !choices.appearance })}
            />
            <ToggleRow
              title={t('sync.categories.rules')}
              hint={t('sync.categories.rulesHint')}
              checked={choices.rules}
              onChange={() => void updateChoices({ ...choices, rules: !choices.rules })}
            />
            <ToggleRow
              title={t('sync.categories.rss')}
              hint={t('sync.categories.rssHint')}
              checked={choices.rss}
              onChange={() => void updateChoices({ ...choices, rss: !choices.rss })}
            />
            <ToggleRow
              title={t('sync.categories.tasks')}
              hint={t('sync.categories.tasksHint')}
              checked={choices.tasks}
              onChange={() => void updateChoices({ ...choices, tasks: !choices.tasks })}
            />
            <ToggleRow
              title={t('sync.categories.localEvents')}
              hint={t('sync.categories.localEventsHint')}
              checked={choices.events}
              onChange={() => void updateChoices({ ...choices, events: !choices.events })}
            />
            <ToggleRow
              title={t('sync.categories.openpgp')}
              hint={t('sync.categories.openpgpHint')}
              checked={choices.openpgp}
              onChange={() => void updateChoices({ ...choices, openpgp: !choices.openpgp })}
            />
            <SubToggleRow
              title={t('sync.categories.pgpOwnKeys')}
              hint={t('sync.categories.pgpOwnKeysHint')}
              checked={choices.pgp_own}
              disabled={!choices.openpgp}
              onChange={() => void togglePgpOwn()}
            />
          </SettingsGroup>

          <SettingsGroup title={t('sync.accounts.title')}>
            <SegmentedRow
              title={t('sync.accounts.scope')}
              value={choices.scope.all ? 'all' : 'selected'}
              options={[
                { value: 'all', label: t('kanban.allAccounts') },
                { value: 'selected', label: t('rules.selectedAccounts') },
              ]}
              onChange={(value) => {
                if (value === 'all') {
                  void updateChoices({ ...choices, scope: { ...choices.scope, all: true } })
                } else {
                  const selected =
                    choices.scope.accounts.length > 0
                      ? choices.scope.accounts
                      : syncableAccounts.map(syncNaturalAccountId)
                  void updateChoices({ ...choices, scope: { all: false, accounts: selected } })
                }
              }}
            />
            {!choices.scope.all && (
              <>
                <div className="flex flex-col gap-2 px-3.5 py-2.5">
                  {accountOptions.length === 0 ? (
                    <p className="text-xs text-secondary">{t('sync.accounts.empty')}</p>
                  ) : (
                    accountOptions.map((option) => {
                      const checked = choices.scope.accounts.includes(option.naturalId)
                      return (
                        <label
                          key={option.naturalId}
                          className="flex cursor-pointer items-center gap-2 text-xs text-primary select-none"
                        >
                          <Checkbox
                            checked={checked}
                            onChange={(event) => {
                              const nextAccounts = event.target.checked
                                ? [...new Set([...choices.scope.accounts, option.naturalId])]
                                : choices.scope.accounts.filter((id) => id !== option.naturalId)
                              void updateChoices({
                                ...choices,
                                scope: { all: false, accounts: nextAccounts },
                              })
                            }}
                          />
                          <AccountAvatar
                            accountId={option.avatarId}
                            name={option.label}
                            src={option.avatarUrl}
                            size={18}
                            className="shrink-0"
                          />
                          <span className="min-w-0 flex-1 truncate">{option.label}</span>
                          {option.remoteDevices.length > 0 && (
                            <span className="shrink-0 text-[0.6875rem] text-secondary">
                              {t('sync.accounts.onDevice', { device: option.remoteDevices.join(', ') })}
                            </span>
                          )}
                        </label>
                      )
                    })
                  )}
                </div>
                <div className="flex items-center justify-between gap-3 px-3.5 py-2">
                  <p className="text-[0.6875rem] text-secondary">{t('sync.accounts.newAccountsHint')}</p>
                  <button
                    type="button"
                    onClick={() =>
                      void updateChoices({
                        ...choices,
                        scope: { all: false, accounts: accountOptions.map((option) => option.naturalId) },
                      })
                    }
                    className="shrink-0 cursor-pointer text-xs font-semibold text-accent hover:underline"
                  >
                    {t('sync.accounts.selectAll')}
                  </button>
                </div>
              </>
            )}
          </SettingsGroup>

          {activeDevices.length > 0 && (
            <SettingsGroup title={t('sync.forwarding.title')}>
              <SelectRow
                title={t('sync.forwarding.device')}
                hint={t('sync.forwarding.hint')}
                value={forwardingDevice ?? ''}
                options={[
                  ...(!forwardingDevice ? [{ value: '', label: t('sync.forwarding.none') }] : []),
                  ...activeDevices.map((device) => ({
                    value: device.device_id,
                    label: device.this_device
                      ? `${device.name || device.device_id} (${t('sync.thisDevice')})`
                      : device.name || device.device_id,
                  })),
                ]}
                onChange={(value) => {
                  if (!value) return
                  void updateChoices(choices, value)
                }}
              />
            </SettingsGroup>
          )}
        </>
      )}

      {addDeviceOpen && (
        <SyncAddDeviceDialog
          deviceCount={devices.length}
          webdav={status.transport_kind === 'webdav'}
          onClose={() => {
            setAddDeviceOpen(false)
            void loadSyncState().catch(() => {})
          }}
        />
      )}
    </div>
  )
}

function SubToggleRow({
  title,
  hint,
  checked,
  disabled,
  onChange,
}: {
  title: string
  hint?: string
  checked: boolean
  disabled?: boolean
  onChange: () => void
}) {
  return (
    <div className={`pl-5 ${disabled ? 'pointer-events-none opacity-45' : ''}`}>
      <SettingRow
        title={title}
        hint={hint}
        control={<Switch checked={!disabled && checked} onChange={onChange} label={title} />}
      />
    </div>
  )
}
