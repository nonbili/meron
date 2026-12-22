// The reader tab's view of a mail, inside its frame (HtmlMessageView outside).
import { frameMetrics, measureFrameHeight } from '../components/chat/frameHeight'
import {
  applyReaderFont,
  applyReaderLayout,
  applyReaderMediaHeight,
  applyReaderTheme,
  pinViewportHeights,
} from '../components/chat/readerHtml'
import type { HostMessage, ReaderView, SendToHost } from './protocol'
import { copyHere } from './shared'

export function showReader(doc: Document, view: ReaderView, send: SendToHost) {
  applyReaderLayout(doc, view.font, view.theme, view.article, (text) => {
    if (!copyHere(doc, text)) send({ type: 'copy', text })
  })
  // The header, the body and its attachments share one scroll container, so the
  // frame is sized to its body instead of filling the viewport. It still
  // scrolls sideways: a table too wide to shrink would otherwise be clipped
  // where the outer scroller can't reach.
  for (const element of [doc.documentElement, doc.body]) {
    element.style.setProperty('height', 'auto', 'important')
    element.style.setProperty('min-height', '0', 'important')
  }
  doc.documentElement.style.setProperty('overflow-x', 'auto', 'important')
  doc.documentElement.style.setProperty('overflow-y', 'hidden', 'important')
  pinViewportHeights(doc, view.viewportHeight)
  applyReaderMediaHeight(doc, view.viewportHeight)

  let overflowExtent = 0
  const measure = () => {
    const measurement = measureFrameHeight(frameMetrics(doc), overflowExtent)
    overflowExtent = measurement.overflowExtent
    send({ type: 'height', height: measurement.height })
  }
  measure()
  const observer = new ResizeObserver(measure)
  observer.observe(doc.documentElement)
  observer.observe(doc.body)
  // A picture taken out of flow grows the scroll area without resizing either
  // box, so each one that loads, and the whole document's load, is measured for
  // too. `load` doesn't bubble; the capture phase sees it.
  const frameWindow = doc.defaultView
  doc.addEventListener('load', measure, true)
  frameWindow?.addEventListener('load', measure)
  send({ type: 'ready' })

  return {
    receive(message: HostMessage) {
      switch (message.type) {
        case 'readerFont':
          applyReaderFont(doc, message.font, view.article)
          break
        case 'readerTheme':
          applyReaderTheme(doc, message.theme)
          break
        case 'viewport':
          applyReaderMediaHeight(doc, message.height)
          break
        case 'measure':
          break
        default:
          return
      }
      measure()
    },
    dispose() {
      observer.disconnect()
      doc.removeEventListener('load', measure, true)
      frameWindow?.removeEventListener('load', measure)
    },
  }
}
