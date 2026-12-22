// A chat bubble's view of a mail, inside its frame (BubbleHtmlFrame outside):
// themes the document, folds its quote, wraps each standalone <pre> in a
// copy-code affordance, marks search hits, and reports the height it needs.
import {
  applyBubbleTheme,
  applyBubbleThemeAsync,
  releaseFailedImageBox,
  reserveImageBox,
  restoreImageBox,
} from '../components/chat/bubbleHtml'
import { frameMetrics, measureFrameHeight } from '../components/chat/frameHeight'
import { applyFrameHighlights } from '../components/chat/frameSearchHighlight'
import { fitMediaBox } from '../components/chat/mediaSize'
import { markOwnSignature } from '../components/chat/ownSignatureMark'
import { wrapPreformattedMessage } from '../components/chat/preformattedMessage'
import { HTML_QUOTE_SELECTOR, installFrameQuoteFold, isInFoldedQuote } from '../components/chat/quoteFold'
import type { BubbleView, FrameSpan, HostMessage, SendToHost } from './protocol'
import { coalesce, copyHere } from './shared'

// Anything whose layout depends on the width it is given rather than on its text.
const NON_TEXT_SELECTOR = 'table, img, video, iframe, svg, pre, [width], [style*="width"]'
// Boxes that can move into a scroll wrapper without changing how they lay out.
const WRAPPABLE_DISPLAYS = new Set(['block', 'flow-root', 'flex', 'grid', 'table', 'list-item'])

const signatureFolds = new WeakMap<Document, boolean>()

function spanOf(element: Element): FrameSpan {
  const { top, bottom } = element.getBoundingClientRect()
  return { top, bottom }
}

/** Scrolls whatever inside the document scrolls (a wide table, a sender's own
 *  scroller) to `element`. The app does the rest, outside the frame. */
function scrollWithin(element: Element) {
  const doc = element.ownerDocument
  for (let box = element.parentElement; box && box !== doc.body; box = box.parentElement) {
    if (box.scrollWidth <= box.clientWidth && box.scrollHeight <= box.clientHeight) continue
    const at = element.getBoundingClientRect()
    const view = box.getBoundingClientRect()
    if (at.left < view.left || at.right > view.right) {
      box.scrollLeft += (at.left + at.right - view.left - view.right) / 2
    }
    if (at.top < view.top || at.bottom > view.bottom) {
      box.scrollTop += (at.top + at.bottom - view.top - view.bottom) / 2
    }
  }
}

export function showBubble(doc: Document, view: BubbleView, send: SendToHost, allowRemote: () => boolean) {
  // Before the first measurement, so a folded quote never flashes open. My own
  // signature folds with it (or alone, named as such).
  if (!signatureFolds.has(doc)) {
    const hadQuote = !!doc.querySelector(HTML_QUOTE_SELECTOR)
    signatureFolds.set(doc, markOwnSignature(doc, view.ownSignature) && !hadQuote)
  }
  const foldQuote = installFrameQuoteFold(
    doc,
    view.quoteOpen,
    signatureFolds.get(doc) ? view.labels.signature : view.labels.quote,
    (open, byReader) => send({ type: 'quote', open, byReader }),
  )

  let disposed = false
  let themed = false
  let theme = view.theme
  // What its out-of-flow content was last seen to need.
  let overflowExtent = 0
  let reportedWidth: number | null | undefined
  const cleanupFns: Array<() => void> = []
  const measuring = coalesce(() => measure())

  // Only a document of plain flowing text can shrink its bubble: tables,
  // images and the like lay out against the width they are given. The body
  // is briefly laid out at max-content to read what its longest line needs;
  // it is restored before anything paints or any observer is delivered.
  const reportNaturalWidth = () => {
    if (!doc.body) return
    const commit = (width: number | null) => {
      if (width === reportedWidth) return
      reportedWidth = width
      send({ type: 'naturalWidth', width })
    }
    if (doc.querySelector(NON_TEXT_SELECTOR)) return commit(null)
    const style = doc.body.style
    // The base stylesheet caps the body at the frame's width (!important), which
    // would make this read no more than the current width: lift it while measuring.
    const saved = (prop: string) => [style.getPropertyValue(prop), style.getPropertyPriority(prop)] as const
    const [previous, previousPriority] = saved('width')
    const [previousMax, previousMaxPriority] = saved('max-width')
    style.setProperty('width', 'max-content', 'important')
    style.setProperty('max-width', 'none', 'important')
    const natural = Math.ceil(doc.body.getBoundingClientRect().width)
    if (previous) style.setProperty('width', previous, previousPriority)
    else style.removeProperty('width')
    if (previousMax) style.setProperty('max-width', previousMax, previousMaxPriority)
    else style.removeProperty('max-width')
    commit(natural > 0 ? natural : null)
  }

  const measure = () => {
    // Shown as soon as the document is parsed, which can be before the
    // frame has its column: a height read then is not the message's, and
    // would be shown and filed as if it were. The resize observer calls
    // again once there is a width.
    if (disposed || !themed || !doc.documentElement.clientWidth) return
    wrapOverflowingContent()
    reportNaturalWidth()
    const measurement = measureFrameHeight(frameMetrics(doc), overflowExtent)
    overflowExtent = measurement.overflowExtent
    send({ type: 'height', height: measurement.height })
  }

  // The body can't scroll sideways (the frame is `scrolling="no"` so it can
  // self-size), so anything wider than the frame would be clipped outright.
  // Give the outermost overflowing table — or fixed-width block, like a
  // `<div style="width: 600px">` layout — its own horizontal scroller, or,
  // with auto-fit on, shrink it to the bubble, the way the mobile reader
  // fits fixed-width mail. `zoom` rather than a transform: it scales the
  // layout box too, so the height measured below is the height drawn.
  const fitTargets = new Map<HTMLElement, { natural: number; zoom: number }>()
  // The margin box, so a fitted block's own side margins fit with it.
  const naturalWidth = (element: HTMLElement) => {
    const style = doc.defaultView?.getComputedStyle(element)
    const margin = (value: string | undefined) => Math.max(0, Number.parseFloat(value ?? '') || 0)
    return Math.max(element.scrollWidth, element.offsetWidth) + margin(style?.marginLeft) + margin(style?.marginRight)
  }
  const wrapForScroll = (element: HTMLElement) => {
    const wrapper = doc.createElement('div')
    wrapper.className = 'meron-table-scroll'
    element.parentNode?.insertBefore(wrapper, element)
    wrapper.appendChild(element)
    // The width it lays out at unscaled, read once: re-reading it would
    // mean dropping the zoom on every measurement.
    if (view.autoFit) {
      fitTargets.set(element, { natural: naturalWidth(element), zoom: 1 })
    }
  }
  const overflows = (element: Element, limit: number) => {
    const rect = element.getBoundingClientRect()
    return rect.left < -1 || rect.right > limit + 1
  }
  // Descend from the body to the outermost in-flow block that sticks out
  // past the frame. Inline and table-internal boxes can't be wrapped
  // without changing the layout, so the walk looks through them instead.
  const wrapOverflowingBlocks = (parent: Element, limit: number) => {
    // A flex or grid item would lose its placement to the wrapper that
    // took its slot, so look inside it instead.
    const parentDisplay = doc.defaultView?.getComputedStyle(parent).display ?? ''
    const itemsArePlaced = /\b(?:flex|grid)\b/.test(parentDisplay)
    for (const child of Array.from(parent.children) as HTMLElement[]) {
      if (child.classList.contains('meron-table-scroll')) continue
      const sticksOut = overflows(child, limit)
      if (!sticksOut && child.scrollWidth <= child.clientWidth + 1) continue
      const style = doc.defaultView?.getComputedStyle(child)
      // The sender already scrolls or clips this one's overflow.
      if (!sticksOut && style && style.overflowX !== 'visible') continue
      const wrappable =
        !!style &&
        !itemsArePlaced &&
        WRAPPABLE_DISPLAYS.has(style.display) &&
        style.float === 'none' &&
        (style.position === 'static' || style.position === 'relative')
      // A flex or grid container that fits but whose items run past the
      // frame scrolls as a whole: its items can't be wrapped one by one.
      const itemsStickOut =
        !sticksOut &&
        /\b(?:flex|grid)\b/.test(style?.display ?? '') &&
        child.getBoundingClientRect().left + child.scrollWidth > limit + 1
      if (wrappable && (sticksOut || itemsStickOut)) {
        wrapForScroll(child)
        continue
      }
      wrapOverflowingBlocks(child, limit)
    }
  }
  const wrapOverflowingContent = () => {
    const limit = doc.documentElement?.clientWidth ?? 0
    if (!limit) return
    // An effect replay keeps the DOM wrappers but replaces this map. Track
    // only each wrapped element itself, not the tables nested in it.
    if (view.autoFit) {
      for (const wrapper of doc.querySelectorAll('.meron-table-scroll')) {
        const element = wrapper.firstElementChild as HTMLElement | null
        if (!element || fitTargets.has(element)) continue
        fitTargets.set(element, {
          natural: naturalWidth(element),
          zoom: Number.parseFloat(element.style.getPropertyValue('zoom')) || 1,
        })
      }
    }
    if (doc.body && doc.body.scrollWidth > doc.body.clientWidth + 1) wrapOverflowingBlocks(doc.body, limit)
    for (const table of doc.querySelectorAll<HTMLTableElement>('table')) {
      if (table.closest('.meron-table-scroll')) continue
      const overflowsItself = table.scrollWidth > table.clientWidth + 1
      if (overflows(table, limit) || overflowsItself) wrapForScroll(table)
    }
    for (const [element, fit] of fitTargets) {
      const room = element.parentElement?.clientWidth ?? 0
      if (!room || !fit.natural) continue
      const zoom = Math.min(1, room / fit.natural)
      // Kept here, not read back off the style: the engine may serialise it
      // differently, and a write every measurement would relayout forever.
      if (Math.abs(zoom - fit.zoom) < 0.001) continue
      fit.zoom = zoom
      element.style.setProperty('zoom', String(zoom))
    }
  }

  if (!view.article) wrapPreformattedMessage(doc)
  for (const pre of doc.querySelectorAll<HTMLPreElement>('pre')) {
    if (pre.closest('.meron-code-block')) continue
    // GitLab diff rows use one <pre> per line-content cell; wrapping each
    // one would add a copy button and block padding to every diff row.
    if (pre.closest('td.line_content, th.line_content')) continue

    const wrapper = doc.createElement('div')
    wrapper.className = 'meron-code-block'
    pre.parentNode?.insertBefore(wrapper, pre)
    wrapper.appendChild(pre)

    const button = doc.createElement('button')
    button.type = 'button'
    button.className = 'meron-copy-code'
    const copyCodeText = view.labels.copyCode
    button.title = copyCodeText
    button.setAttribute('aria-label', copyCodeText)
    button.innerHTML = `
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"
      stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <rect width="14" height="14" x="8" y="8" rx="2" ry="2"></rect>
      <path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"></path>
    </svg>
  `
    button.addEventListener('click', (event) => {
      event.preventDefault()
      event.stopPropagation()
      if (!copyHere(doc, pre.innerText)) send({ type: 'copy', text: pre.innerText })
    })
    wrapper.appendChild(button)
  }

  // Observe media while the theme is prepared. Measurements wait for the
  // theme, and run in a separate frame after its work has yielded.
  const observer = new ResizeObserver(measuring.schedule)
  observer.observe(doc.documentElement)
  if (doc.body) observer.observe(doc.body)

  for (const video of doc.querySelectorAll<HTMLVideoElement>('video')) {
    reserveImageBox(video)
    cleanupFns.push(fitMediaBox(video, '320px'))
  }
  for (const image of doc.querySelectorAll<HTMLImageElement>('img')) {
    reserveImageBox(image)
    cleanupFns.push(fitMediaBox(image, '320px'))
    const onError = () => {
      // A blocked remote picture is an intentional placeholder, not a
      // failed attachment. Keep the sender's layout until it is revealed.
      const src = image.getAttribute('src') ?? ''
      if (allowRemote() || !/^(?:https?:)?\/\//i.test(src)) releaseFailedImageBox(image)
      measuring.schedule()
    }
    // Zero intrinsic width is valid for SVGs. Preserve those and intentional
    // remote placeholders; other completed zero-width requests have failed.
    const src = image.getAttribute('src') ?? ''
    if (image.complete && image.naturalWidth === 0 && src && !/\.svg(?:[?#]|$)|^data:image\/svg\+xml/i.test(src)) {
      onError()
    }
    const onLoad = () => {
      restoreImageBox(image)
      measuring.schedule()
    }
    image.addEventListener('load', onLoad)
    image.addEventListener('error', onError)
    cleanupFns.push(() => {
      image.removeEventListener('load', onLoad)
      image.removeEventListener('error', onError)
    })
  }

  // Focus inside the frame (a link reached with Tab) may be below the fold of
  // the body around it, which then opens.
  const onFocusIn = (event: FocusEvent) => {
    const target = event.target as Element | null
    if (typeof target?.getBoundingClientRect === 'function') send({ type: 'focus', ...spanOf(target) })
  }
  doc.addEventListener('focusin', onFocusIn)

  const frameWindow = doc.defaultView
  frameWindow?.addEventListener('load', measuring.schedule)
  frameWindow?.addEventListener('resize', measuring.schedule)
  const timers = [100, 500].map((delay) => setTimeout(measuring.schedule, delay))
  void doc.fonts?.ready.then(measuring.schedule).catch(() => undefined)

  const finishTheme = () => {
    if (disposed) return
    themed = true
    // Changed while the first one was being applied.
    if (theme !== view.theme) applyBubbleTheme(doc, theme)
    send({ type: 'ready' })
    measuring.schedule()
  }
  const themeFailed = (error: unknown) => {
    // A styling failure must not hide otherwise readable message text.
    if (disposed) return
    console.warn('Could not theme message HTML', error)
    try {
      applyBubbleTheme(doc, view.theme)
    } catch (fallbackError) {
      console.warn('Could not apply fallback message theme', fallbackError)
    }
    finishTheme()
  }
  // Batched even for a remount: the walk over a large newsletter would
  // otherwise block scrolling once per frame that comes back into view.
  void applyBubbleThemeAsync(doc, view.theme, () => disposed).then(finishTheme, themeFailed)

  return {
    receive(message: HostMessage) {
      switch (message.type) {
        case 'measure':
          measuring.schedule()
          break
        case 'bubbleTheme':
          theme = message.theme
          // A visible document changes palette atomically; only its initial
          // hidden theme walk yields, so intermediate canvas decisions cannot
          // flash.
          if (themed) applyBubbleTheme(doc, theme)
          measuring.schedule()
          break
        case 'foldQuote':
          foldQuote?.(message.open)
          break
        case 'search': {
          const { activeMark } = applyFrameHighlights(doc, message.query, message.active)
          if (!activeMark) break
          // A hit inside the folded quote has nothing to scroll to: unfold it
          // first, and have the app make room for it.
          if (isInFoldedQuote(activeMark)) foldQuote?.(true)
          measure()
          if (message.reveal) {
            scrollWithin(activeMark)
            send({ type: 'reveal', ...spanOf(activeMark) })
          }
          break
        }
      }
    },
    dispose() {
      disposed = true
      measuring.cancel()
      observer.disconnect()
      timers.forEach(clearTimeout)
      doc.removeEventListener('focusin', onFocusIn)
      frameWindow?.removeEventListener('load', measuring.schedule)
      frameWindow?.removeEventListener('resize', measuring.schedule)
      cleanupFns.forEach((cleanup) => cleanup())
    },
  }
}
