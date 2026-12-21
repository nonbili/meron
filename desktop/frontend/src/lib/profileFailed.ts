import { t } from './i18n'

/**
 * The page can't open on its profile's storage: it says so, with a way to
 * try again, rather than start on another profile's.
 */
export function showProfileFailed(doc: Document = document) {
  const root = doc.getElementById('root') ?? doc.body
  const box = doc.createElement('div')
  box.style.cssText =
    'display:flex;flex-direction:column;align-items:center;justify-content:center;gap:12px;height:100vh;font:14px system-ui,sans-serif'
  const message = doc.createElement('p')
  message.textContent = t('profiles.openFailed')
  const retry = doc.createElement('button')
  retry.type = 'button'
  retry.textContent = t('connectivity.retry')
  retry.addEventListener('click', () => window.location.reload())
  box.append(message, retry)
  root.replaceChildren(box)
}
