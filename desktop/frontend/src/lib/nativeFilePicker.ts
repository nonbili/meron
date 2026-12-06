import { invoke } from './bridge'
import { chooseBrowserFiles } from './browserFilePicker'
import { isServedToWebBrowser } from './servedToWebBrowser'

export type PickedFile = {
  name: string
  mime: string
  data: string
}

// Decode the `data:<mime>;base64,<payload>` URL the native picker returns into a
// File. We parse it by hand rather than `fetch(dataUrl)` because the app's CSP
// `connect-src` doesn't allow `data:`, which makes fetch throw "Load failed".
export function pickedToFile(picked: PickedFile): File {
  const comma = picked.data.indexOf(',')
  const base64 = comma >= 0 ? picked.data.slice(comma + 1) : picked.data
  const binary = atob(base64)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  const mime = picked.mime || 'application/octet-stream'
  return new File([bytes], picked.name, { type: mime })
}

// In the web version the page already holds the files the browser's chooser
// returns, so it uses that directly rather than a dialog on the server, which
// would send each file to the server and back.

export async function pickImageFile(title = 'Choose image'): Promise<File | null> {
  if (await isServedToWebBrowser()) {
    const file = (await chooseBrowserFiles({ accept: 'image/*' }))?.[0] ?? null
    // Some browsers give no type for HEIC or AVIF; the server looks at the content.
    if (file?.type && !file.type.startsWith('image/')) throw new Error('selected file is not an image')
    return file
  }
  const res = await invoke<PickedFile | { cancelled: true }>('system.pickImageFile', { title })
  if ('cancelled' in res && res.cancelled) return null

  return pickedToFile(res as PickedFile)
}
