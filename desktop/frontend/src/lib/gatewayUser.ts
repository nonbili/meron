// Imported before anything that reads the browser's storage: on the
// multi-user gateway one browser can be used by several people in turn, and
// what one of them left in it (open tabs, drafts) must not show for the next.
const marker = 'meron.gatewayUser'

export function claimStorageForGatewayUser(doc: Document = document, storage: Storage = localStorage) {
  const user = doc.querySelector('meta[name="meron-gateway"]')?.getAttribute('content')
  if (!user) return
  try {
    if (storage.getItem(marker) === user) return
    storage.clear()
    storage.setItem(marker, user)
  } catch {
    // Storage turned off: nothing was kept either.
  }
}

claimStorageForGatewayUser()
