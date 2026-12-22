import { claimStorageForGatewayUser } from './lib/gatewayUser'
import { holdStorageForProfile } from './lib/profileStorage'

const reloaded = 'meron.profileReload'

function session(act: (storage: Storage) => unknown) {
  try {
    return act(sessionStorage)
  } catch {
    // No session storage: no reload kept track of.
    return null
  }
}

// The storage is the open profile's before anything reads it.
void holdStorageForProfile().then(async (opening) => {
  // Once: a profile changing as the page loads is rare, again at once a fault.
  if (opening === 'reload' && !session((s) => s.getItem(reloaded))) {
    session((s) => s.setItem(reloaded, '1'))
    return window.location.reload()
  }
  if (opening !== 'ready') return (await import('./lib/profileFailed')).showProfileFailed()
  session((s) => s.removeItem(reloaded))
  // Here rather than as startApp's first import: the build puts the modules
  // that read the storage in chunks of their own, which run before startApp.
  claimStorageForGatewayUser()
  await import('./startApp')
})
