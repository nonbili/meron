import { useEffect, useState } from 'react'
import { useTranslation } from '../../lib/i18n'
import { isServedToWebBrowser } from '../../lib/servedToWebBrowser'
import { announceSignOut } from '../../lib/webSignOut'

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

// The web version's sign-out (web_sign_in.go). A plain form, so the page
// follows the server to the sign-in page. Nothing in the desktop app.
export function SignOutButton({ className }: { className: string }) {
  const { t } = useTranslation()
  const web = useServedToWebBrowser()
  if (!web) return null
  return (
    <form method="post" action="/sign-out" onSubmit={announceSignOut} className="contents">
      <button type="submit" className={className}>
        {t('settings.signOut.button')}
      </button>
    </form>
  )
}
