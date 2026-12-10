import { useEffect, useState } from 'react'
import { AppWindow, Loader2 } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { Dialog } from './Dialog'
import { Button } from '../button/Button'
import { invoke } from '../../lib/bridge'
import { useTranslation } from '../../lib/i18n'
import { storeInUse$ } from '../../states/storeInUse'

// Shown while another Meron app has the accounts open. Meron carries on by
// itself as soon as that app quits; quitting it from here saves looking for
// it, which may be running in the background with no window.
export function StoreInUseDialog() {
  const { t } = useTranslation()
  const inUse = useValue(storeInUse$)
  const [asking, setAsking] = useState(false)
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    setAsking(false)
    setFailed(false)
  }, [inUse])
  if (!inUse) return null
  const app = inUse.app

  // Stays busy on success: the other app quits, and `ready` closes this.
  const quitOther = async () => {
    setAsking(true)
    setFailed(false)
    try {
      await invoke('store.askOtherToQuit')
    } catch {
      setFailed(true)
      setAsking(false)
    }
  }

  // A calm notice rather than an error: centered, with a way forward.
  return (
    <Dialog
      onClose={() => {}}
      dismissible={false}
      closeOnBackdrop={false}
      backdropClassName="z-[130] bg-black/45 dark:bg-black/45 backdrop-blur-none"
      role="alertdialog"
      aria-labelledby="store-in-use-title"
      aria-describedby="store-in-use-message"
      className="max-w-sm rounded-2xl px-6 py-7"
    >
      <div className="flex flex-col items-center text-center">
        <div className="flex h-12 w-12 items-center justify-center rounded-2xl bg-sky-50 text-sky-600 dark:bg-sky-950/30 dark:text-sky-400">
          <AppWindow size={24} />
        </div>
        <h2 id="store-in-use-title" className="mt-4 text-base font-bold text-primary">
          {app ? t('store.inUse.title', { app }) : t('store.inUse.titleUnnamed')}
        </h2>
        <p id="store-in-use-message" className="mt-1.5 text-sm leading-relaxed text-secondary">
          {app ? t('store.inUse.message', { app }) : t('store.inUse.messageUnnamed')}
        </p>
        {failed && (
          <p role="alert" className="mt-3 text-sm text-rose-600 dark:text-rose-400">
            {t('store.inUse.quitOtherFailed')}
          </p>
        )}
        <div className="mt-6 flex flex-wrap justify-center gap-2">
          <Button variant="secondary" disabled={asking} onClick={() => void invoke('app.exit').catch(() => {})}>
            {t('buttons.cancel')}
          </Button>
          <Button autoFocus variant="primary" disabled={asking} onClick={() => void quitOther()}>
            {asking && <Loader2 size={14} className="animate-spin" />}
            {app ? t('store.inUse.quitOther', { app }) : t('store.inUse.quitOtherUnnamed')}
          </Button>
        </div>
      </div>
    </Dialog>
  )
}
