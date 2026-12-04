import { invoke } from './bridge'
import { chooseBrowserFiles } from './browserFilePicker'
import { isServedToWebBrowser } from './wails'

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

async function chooseBrowserImages(multiple: boolean): Promise<File[]> {
  const files = (await chooseBrowserFiles({ accept: 'image/*', multiple })) ?? []
  // Some browsers give no type for HEIC or AVIF; the server looks at the content.
  if (files.some((file) => file.type && !file.type.startsWith('image/')))
    throw new Error('selected file is not an image')
  return files
}

export async function pickImageFile(title = 'Choose image'): Promise<File | null> {
  if (await isServedToWebBrowser()) return (await chooseBrowserImages(false))[0] ?? null
  const res = await invoke<PickedFile | { cancelled: true }>('system.pickImageFile', { title })
  if ('cancelled' in res && res.cancelled) return null

  return pickedToFile(res as PickedFile)
}

export async function pickFiles(title = 'Choose files'): Promise<File[]> {
  if (await isServedToWebBrowser()) return (await chooseBrowserFiles({ multiple: true })) ?? []
  const res = await invoke<{ files: PickedFile[] } | { cancelled: true }>('system.pickFiles', { title })
  if (!('files' in res)) return []
  return Promise.all(res.files.map(pickedToFile))
}

export async function pickImageFiles(title = 'Choose images'): Promise<File[]> {
  if (await isServedToWebBrowser()) return chooseBrowserImages(true)
  const res = await invoke<{ files: PickedFile[] } | { cancelled: true }>('system.pickImageFiles', { title })
  if (!('files' in res)) return []
  return Promise.all(res.files.map(pickedToFile))
}
