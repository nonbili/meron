import { useEffect, useRef, useState } from 'react'
import { Check, Copy, RefreshCw, X } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { copyText } from '../../lib/native'
import { createSyncInvite, formatSyncError, type SyncInvite } from '../../states/sync'
import { showToast } from '../../states/ui'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'
import { Checkbox } from '../field/Checkbox'
import { Dialog } from './Dialog'
import { QrCode } from './QrCode'

function formatCountdown(remainingMs: number): string {
  const totalSec = Math.max(0, Math.ceil(remainingMs / 1000))
  const minutes = Math.floor(totalSec / 60)
  const seconds = totalSec % 60
  return `${minutes}:${String(seconds).padStart(2, '0')}`
}

export function SyncAddDeviceDialog({
  onClose,
  deviceCount,
  webdav,
}: {
  onClose: () => void
  deviceCount: number
  webdav: boolean
}) {
  const { t } = useTranslation()
  const [invite, setInvite] = useState<SyncInvite | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [includePassword, setIncludePassword] = useState(false)
  const [nowMs, setNowMs] = useState(() => Date.now())
  const [initialCount] = useState(deviceCount)
  const requestId = useRef(0)

  const loadInvite = async (include = includePassword) => {
    const id = ++requestId.current
    setInvite(null)
    setLoading(true)
    setError('')
    try {
      const next = await createSyncInvite(include)
      if (id !== requestId.current) return
      setInvite(next)
      setNowMs(Date.now())
    } catch (err) {
      if (id === requestId.current) setError(formatSyncError(err instanceof Error ? err.message : String(err), t))
    } finally {
      if (id === requestId.current) setLoading(false)
    }
  }

  useEffect(() => {
    void loadInvite()
    return () => {
      requestId.current += 1
    }
  }, [])

  useEffect(() => {
    if (!invite) return
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [invite])

  const remainingMs = invite ? Math.max(0, invite.expires_ms - nowMs) : 0
  const expired = !!invite && remainingMs <= 0
  const joined = deviceCount > initialCount

  const copyCode = () => {
    if (!invite) return
    copyText(invite.join_code)
      .then(() => showToast(t('common.copied')))
      .catch(() => {})
  }

  return (
    <Dialog
      onClose={onClose}
      aria-labelledby="sync-add-device-title"
      backdropClassName="z-[110] bg-black/45"
      className="max-w-md rounded-2xl border-border/80 p-5 shadow-xl"
    >
      <div className="mb-4 flex items-center justify-between gap-3">
        <h2 id="sync-add-device-title" className="text-sm font-bold tracking-tight text-primary">
          {t('sync.addDevice.title')}
        </h2>
        <IconButton icon={X} iconSize={15} label={t('buttons.close')} size="sm" onClick={onClose} />
      </div>

      {joined && (
        <div
          role="status"
          className="mb-4 flex items-center gap-2 rounded-xl bg-emerald-500/10 px-3 py-2 text-xs font-semibold text-emerald-600 dark:text-emerald-400"
        >
          <Check size={14} className="shrink-0" />
          <span>{t('sync.addDevice.joinedNotice')}</span>
        </div>
      )}

      {error && (
        <p role="alert" className="mb-4 rounded-xl bg-rose-500/10 px-3.5 py-2 text-xs text-rose-500">
          {error}
        </p>
      )}

      {webdav && (
        <div className="mb-4 space-y-2">
          <label className="flex items-center gap-2 text-xs text-primary">
            <Checkbox
              checked={includePassword}
              disabled={loading}
              onChange={(event) => {
                setIncludePassword(event.target.checked)
                void loadInvite(event.target.checked)
              }}
            />
            {t('sync.webdav.includePassword')}
          </label>
          {includePassword && (
            <p className="text-xs text-amber-700 dark:text-amber-300">{t('sync.webdav.passwordWarning')}</p>
          )}
        </div>
      )}

      {loading && !invite ? (
        <p className="py-8 text-center text-xs text-secondary">{t('common.loading')}</p>
      ) : invite ? (
        <div className="flex flex-col items-center gap-4">
          <p className="text-center text-xs leading-relaxed text-secondary">{t('sync.addDevice.instructions')}</p>

          <div className={expired ? 'opacity-30' : ''}>
            <QrCode value={invite.join_code} label={t('sync.addDevice.qrLabel')} />
          </div>

          <div className="flex items-center gap-2 text-xs font-medium">
            {expired ? (
              <span className="text-rose-500">{t('sync.addDevice.expired')}</span>
            ) : (
              <span className="tabular-nums text-secondary">
                {t('sync.addDevice.expiresIn', { time: formatCountdown(remainingMs) })}
              </span>
            )}
          </div>

          <div className="w-full">
            <label htmlFor="sync-join-code" className="mb-1 block text-[0.6875rem] font-semibold text-secondary">
              {t('sync.addDevice.joinCodeLabel')}
            </label>
            <textarea
              id="sync-join-code"
              readOnly
              rows={3}
              value={invite.join_code}
              onFocus={(event) => event.target.select()}
              className="w-full resize-none rounded-xl border border-border bg-raised p-2.5 font-mono text-[0.6875rem] leading-relaxed text-primary select-text"
            />
          </div>

          <p className="text-center text-[0.6875rem] leading-relaxed text-secondary">
            {t('sync.addDevice.keepOpenHint')}
          </p>

          <div className="flex w-full items-center justify-end gap-2">
            {expired ? (
              <Button variant="primary" leftIcon={RefreshCw} disabled={loading} onClick={() => void loadInvite()}>
                {t('sync.addDevice.regenerate')}
              </Button>
            ) : (
              <Button variant="primary" leftIcon={Copy} onClick={copyCode}>
                {t('sync.addDevice.copyCode')}
              </Button>
            )}
            <Button variant="ghost" onClick={onClose}>
              {t('buttons.close')}
            </Button>
          </div>
        </div>
      ) : (
        <div className="flex justify-end gap-2">
          <Button variant="secondary" leftIcon={RefreshCw} onClick={() => void loadInvite()}>
            {t('sync.addDevice.regenerate')}
          </Button>
          <Button variant="ghost" onClick={onClose}>
            {t('buttons.close')}
          </Button>
        </div>
      )}
    </Dialog>
  )
}
