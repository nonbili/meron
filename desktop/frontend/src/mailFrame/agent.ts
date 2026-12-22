// The app's part inside a mail's frame: started by main.ts in the frame itself,
// and by tests on a document of their own.
import { clearMediaSession } from '../lib/mediaSession'
import { showBubble } from './bubble'
import { reportEvents, type FrameEvents } from './events'
import { claimMedia, type FrameMedia } from './media'
import type { HostMessage, SendToHost } from './protocol'
import { showReader } from './reader'

// WebKitGTK keeps a GStreamer pipeline (and its MPRIS "now playing"
// notification) alive for any <video>/<audio> that gets destroyed while still
// playing, e.g. when an RSS thread with embedded video is closed. Detaching the
// source and calling load() tears the pipeline down.
function stopMedia(doc: Document) {
  doc.querySelectorAll<HTMLMediaElement>('video, audio').forEach((media) => {
    try {
      media.pause()
      media.querySelectorAll('source').forEach((source) => source.remove())
      media.removeAttribute('src')
      media.load()
    } catch {
      // Ignore documents that are mid-teardown.
    }
  })
  clearMediaSession(doc.defaultView)
}

export interface MailFrameAgent {
  receive: (message: HostMessage) => void
  dispose: () => void
}

/** `doc` must be parsed. */
export function startAgent(doc: Document, send: SendToHost): MailFrameAgent {
  let media: FrameMedia | undefined
  let events: FrameEvents | undefined
  let allowRemote = false
  let view: { receive: (message: HostMessage) => void; dispose: () => void } | undefined
  const leave = () => stopMedia(doc)
  doc.defaultView?.addEventListener('pagehide', leave)
  send({ type: 'parsed' })
  return {
    receive(message) {
      switch (message.type) {
        case 'hello':
          send({ type: 'parsed' })
          break
        case 'start':
          // Again for an app that lost track of this frame: a view laid over
          // what the last one did, which each takes care of.
          view?.dispose()
          allowRemote = message.options.allowRemoteImages
          events ??= reportEvents(doc, send, message.options)
          events.setOptions(message.options)
          events.setShortcuts(message.shortcuts)
          if (media) media.resume()
          else media = claimMedia(doc, send)
          view =
            message.view.kind === 'bubble'
              ? showBubble(doc, message.view, send, () => allowRemote)
              : showReader(doc, message.view, send)
          break
        case 'options':
          allowRemote = message.options.allowRemoteImages
          events?.setOptions(message.options)
          break
        case 'shortcuts':
          events?.setShortcuts(message.shortcuts)
          break
        case 'media':
          media?.received(message.url, message.blob)
          break
        case 'retryMedia':
          media?.retry()
          break
        default:
          view?.receive(message)
      }
    },
    dispose() {
      view?.dispose()
      doc.defaultView?.removeEventListener('pagehide', leave)
    },
  }
}
