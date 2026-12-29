import { AlertCircle, Download, RefreshCw, Sparkles, X } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { useTranslation } from '../../lib/i18n'
import { settings$ } from '../../states/settings'
import { ui$ } from '../../states/ui'
import {
  applyDownloadedUpdate,
  dismissUpdateBanner,
  shouldShowUpdateBanner,
  startUpdateDownload,
  update$,
} from '../../states/update'

// Thin banner announcing a new release. It only appears for a version the user
// hasn't dismissed, and stays from the offer until the update is installed. The
// action is hidden while a download or install runs. Everything else about the
// updater lives in About (UpdateSection) so this stays a single action.
export function UpdateBanner() {
  const { t } = useTranslation()
  const status = useValue(update$.status)
  const dismissed = useValue(settings$.dismissedUpdateVersion)

  if (!shouldShowUpdateBanner(status, dismissed)) return null

  const ready = status.state === 'ready'
  const failed = status.state === 'error'
  const busy = status.state === 'downloading' || status.state === 'installing'
  const percent = status.total > 0 ? Math.min(100, Math.floor((status.downloaded / status.total) * 100)) : 0

  let text = t('updates.available', { version: status.latestVersion })
  if (ready) text = t('updates.ready', { version: status.latestVersion })
  else if (failed) text = t('updates.failed')
  else if (status.state === 'installing') text = t('updates.installing')
  else if (status.state === 'downloading') {
    text = `${t('updates.downloading', { version: status.latestVersion })} ${percent}%`
  }

  let action = t('updates.download')
  if (ready) action = t('updates.restartAndInstall')
  else if (failed) action = t('updates.retry')

  const Icon = failed ? AlertCircle : Sparkles
  const ActionIcon = failed ? RefreshCw : Download

  return (
    <div className="flex shrink-0 items-center justify-center gap-2 border-b border-accent/20 bg-accent/10 px-3 py-1.5 text-xs font-medium text-primary">
      <Icon size={13} className={`shrink-0 ${failed ? 'text-rose-600 dark:text-rose-400' : 'text-accent'}`} />
      <span className="min-w-0 truncate tabular-nums" title={failed ? status.error : undefined}>
        {text}
      </span>
      {!busy && (
        <button
          type="button"
          onClick={() => void (ready ? applyDownloadedUpdate() : startUpdateDownload())}
          className="inline-flex h-6 shrink-0 items-center gap-1 rounded-lg px-2 font-semibold text-accent hover:bg-accent/10"
        >
          <ActionIcon size={12} />
          <span>{action}</span>
        </button>
      )}
      <button
        type="button"
        onClick={() => ui$.aboutOpen.set(true)}
        className="inline-flex h-6 shrink-0 items-center rounded-lg px-2 font-semibold text-secondary hover:bg-hover hover:text-primary"
      >
        {t('updates.details')}
      </button>
      <button
        type="button"
        onClick={dismissUpdateBanner}
        title={t('connectivity.dismiss')}
        aria-label={t('connectivity.dismiss')}
        className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-lg text-secondary hover:bg-hover hover:text-primary"
      >
        <X size={13} />
      </button>
    </div>
  )
}
