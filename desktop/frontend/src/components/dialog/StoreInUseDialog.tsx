import { AppWindow } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import { Dialog } from './Dialog'
import { Button } from '../button/Button'
import { invoke } from '../../lib/bridge'
import { useTranslation } from '../../lib/i18n'
import { storeInUse$ } from '../../states/storeInUse'

// Shown while another Meron app has the mail open. Nothing to decide: Meron
// carries on by itself as soon as that app closes, or quits from here.
export function StoreInUseDialog() {
  const { t } = useTranslation()
  const inUse = useValue(storeInUse$)
  if (!inUse) return null
  const app = inUse.app

  // A calm notice rather than an error: centered, with one plain way out.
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
        <Button variant="secondary" className="mt-6 min-w-28" onClick={() => void invoke('app.exit').catch(() => {})}>
          {t('store.inUse.quit')}
        </Button>
      </div>
    </Dialog>
  )
}
