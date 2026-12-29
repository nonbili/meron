import type { MouseEvent } from 'react'
import type { MessageContextMenuState } from '../../states/thread'
import type { Message } from '../../types'
import { contextLinkUrl, imageSource, mediaFilename, messageSelection } from './messageHelpers'

function remoteContextImage(target: Element | null) {
  if (!target?.closest?.('[data-media-src]')) return undefined
  const img = target?.closest?.('img') as HTMLImageElement | null
  return img ? (imageSource(img.currentSrc || img.src) ?? undefined) : undefined
}

/** The menu for a right-click on a message's card: of the text selected there,
 *  the link or picture under the pointer, or the message. Undefined where the
 *  browser's own menu is left alone, over text selected elsewhere. */
export function messageMenuAt(event: MouseEvent<HTMLElement>, message: Message): MessageContextMenuState | undefined {
  const at = { x: event.clientX, y: event.clientY, message, linkUrl: contextLinkUrl(event) }
  const selection = messageSelection(event, event.currentTarget)
  if (!selection && window.getSelection()?.toString().trim()) return undefined
  event.preventDefault()
  if (selection) return { ...at, selection }
  const target = event.target as Element | null
  const imageEl =
    target && typeof target.closest === 'function' ? (target.closest('[data-media-key]') as HTMLElement | null) : null
  // A picture inside the email's frame, forwarded by HtmlFrame.
  const frameImageKey: string | undefined = (event.nativeEvent as any)?.meronImageKey
  const image = imageEl
    ? { key: imageEl.dataset.mediaKey!, filename: imageEl.dataset.mediaFilename ?? '' }
    : frameImageKey
      ? { key: frameImageKey, filename: mediaFilename(frameImageKey, message.attachments) }
      : ((event.nativeEvent as any)?.meronImage ?? remoteContextImage(target))
  return { ...at, image }
}
