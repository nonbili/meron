import { Events, clientId } from '@wailsio/runtime'
import { chooseBrowserFiles } from './browserFilePicker'
import { t } from './i18n'
import { confirmAction, showToast } from '../states/ui'

// The web version's stand-ins for the native file dialogs (webtransfer.go).
// The server offers a file it saved for the browser to download, or asks the
// browser to pick files and upload them for a command that waits for them.
// Every tab hears every event; each names the tab whose command it is for.

type DownloadOffer = { url: string; name: string; client?: string }
type PickRequest = { url: string; title: string; accept: string; multiple: boolean; client?: string }

/** What a pick needs from the page around it. */
export type PickUi = { confirmAction: typeof confirmAction; showToast: typeof showToast }

/** Whether an event is for this tab: the one whose command asked. */
export const forThisTab = (event: { client?: string }) => event.client === clientId

export function installWebTransfer() {
  const ui = { confirmAction, showToast }
  Events.On('web.download', (event) => {
    const offer = event.data as DownloadOffer
    if (forThisTab(offer)) downloadFile(offer)
  })
  Events.On('web.pickFiles', (event) => {
    const request = event.data as PickRequest
    if (forThisTab(request)) void pickFiles(request, ui)
  })
}

export function downloadFile(offer: DownloadOffer) {
  const link = document.createElement('a')
  link.href = offer.url
  link.download = offer.name
  link.style.display = 'none'
  document.body.appendChild(link)
  link.click()
  link.remove()
}

export async function pickFiles(request: PickRequest, ui: PickUi) {
  // Browsers show a file chooser only right after the user clicked something.
  // The click that started the command usually still counts; otherwise ask
  // for one more.
  const activation = (navigator as Navigator & { userActivation?: { isActive: boolean } }).userActivation
  if (activation && !activation.isActive) {
    const go = await ui.confirmAction({
      title: request.title,
      message: t('web.chooseFileMessage'),
      confirmLabel: t('web.chooseFile'),
      cancelLabel: t('buttons.cancel'),
    })
    if (!go) return answer(request.url, null, ui)
  }
  const files = await chooseBrowserFiles(request)
  await answer(request.url, files, ui)
}

/** Uploads the chosen files, or tells the server the user cancelled. The
 *  browser streams each file from disk; nothing is read into the page. */
async function answer(url: string, files: File[] | null, ui: PickUi) {
  try {
    await send(url, files)
  } catch (error) {
    console.error('File upload failed:', error)
    ui.showToast(t('web.uploadFailed'), 'error')
    // The server ends the pick when an upload it received fails; one that
    // never got there is cancelled, so the command isn't left waiting.
    if (files) await send(url, null).catch(() => {})
  }
}

async function send(url: string, files: File[] | null) {
  const form = new FormData()
  if (files) for (const file of files) form.append('file', file, file.name)
  else form.append('cancel', '')
  const response = await fetch(url, { method: 'POST', body: form })
  if (!response.ok) throw new Error(`${response.status} ${await response.text()}`)
}
