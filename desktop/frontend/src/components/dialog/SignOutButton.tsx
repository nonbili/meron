import { useEffect, useState } from 'react'
import { useTranslation } from '../../lib/i18n'
import { isServedToWebBrowser } from '../../lib/servedToWebBrowser'
import { signOutEverywhere } from '../../lib/webSignOut'
import { confirmAction, showToast } from '../../states/ui'

/** Whether the page is the web version; false until known. */
export function useServedToWebBrowser() {
  const [web, setWeb] = useState(false)
  useEffect(() => {
    let live = true
    void isServedToWebBrowser().then((value) => live && setWeb(value))
    return () => {
      live = false
    }
  }, [])
  return web
}

// The web version's sign-out (web_sign_in.go). Nothing in the desktop app.
export function SignOutButton({ className }: { className: string }) {
  const { t } = useTranslation()
  const web = useServedToWebBrowser()
  const [leaving, setLeaving] = useState(false)
  if (!web) return null
  const signOut = async () => {
    setLeaving(true)
    const result = await signOutEverywhere(() =>
      confirmAction({
        title: t('settings.signOut.title'),
        message: t('settings.signOut.unsavedDrafts'),
        confirmLabel: t('settings.signOut.button'),
        cancelLabel: t('buttons.cancel'),
        tone: 'danger',
      }),
    )
    if (result === 'left') return
    setLeaving(false)
    if (result === 'failed') showToast(t('settings.signOut.failed'), 'error')
  }
  return (
    <button
      type="button"
      disabled={leaving}
      onClick={() => void signOut()}
      className={`${className} disabled:opacity-50`}
    >
      {t('settings.signOut.button')}
    </button>
  )
}
