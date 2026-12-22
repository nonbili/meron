// Which drags are under way in a document: the app's page, or a mail's frame,
// which runs its own copy of this (mailFrame/events.ts).

// A drag that starts inside the page (a link or an image in a message) is never
// a file drop. Cards and columns use pointer events, not HTML drag and drop.
let internalDrag = false
// When the internal drag started, while WebKitGTK's buttonless move that comes
// with the start is still to be passed over (see trackDrags); null once passed.
let startedAt: number | null = null
const DRAG_START_MOVE_MS = 500
const tracked = new WeakSet<Window | Document>()
const noDragListeners = new Set<() => void>()

export function dragIsInternal(): boolean {
  return internalDrag
}

/** Called when a free mouse says no drag is under way. */
export function onNoDrag(listener: () => void) {
  noDragListeners.add(listener)
}

export function noteDrag(state: 'started' | 'ended' | 'none') {
  internalDrag = state === 'started'
  startedAt = internalDrag ? Date.now() : null
  if (state === 'none') noDragListeners.forEach((listener) => listener())
}

/** Watches a document's drags.
 *
 *  Drags that start in it are marked internal. File drags over anything that is
 *  not a drop area (which accept those first) are refused, or the webview would
 *  open the dropped file in place of the app.
 *
 *  `report` is for a document whose events the app can't hear: a mail's frame. */
export function trackDrags(
  target: Window | Document,
  report?: { onState: (state: 'started' | 'ended' | 'none') => void; onFiles: (data: DataTransfer) => void },
) {
  if (tracked.has(target)) return
  tracked.add(target)
  const note = (state: 'started' | 'ended') => {
    if (state === 'ended' && !internalDrag) return
    noteDrag(state)
    report?.onState(state)
  }
  const ended = () => note('ended')
  target.addEventListener('dragstart', () => note('started'), true)
  target.addEventListener('dragend', ended, true)
  // `dragend` is lost when the dragged element is removed mid-drag, and a drag
  // that leaves the window may report nothing more. A mouse that moves or is
  // pressed with no button held from before says no drag is under way: the
  // mark is cleared, and drop areas put their overlays away.
  target.addEventListener('mousedown', ended, true)
  // But WebKitGTK moves the mouse once, with no button, just as a drag starts:
  // that one move is part of the drag. Any later one still ends it.
  let entered = false
  target.addEventListener('mouseout', () => (entered = false), { capture: true, passive: true })
  target.addEventListener(
    'mousemove',
    (event) => {
      if ((event as MouseEvent).buttons !== 0) return
      const since = startedAt
      startedAt = null
      if (internalDrag && since !== null && Date.now() - since < DRAG_START_MOVE_MS) return
      // Once each time the mouse comes to another part of a frame: only the app
      // knows whether it waits to hear this.
      if (report && (internalDrag || !entered)) report.onState('none')
      entered = true
      noteDrag('none')
    },
    { capture: true, passive: true },
  )
  if (report) {
    const overFrame = (event: Event) => {
      const data = (event as globalThis.DragEvent).dataTransfer
      if (data && carriesFiles(data)) report.onFiles(data)
    }
    target.addEventListener('dragenter', overFrame, true)
    target.addEventListener('dragover', overFrame, true)
  }
  const refuse = (event: Event) => {
    const drag = event as globalThis.DragEvent
    if (drag.defaultPrevented || !carriesFiles(drag.dataTransfer)) return
    // A Linux drag of addresses may be a link, which a text field takes.
    const mayBeLink = !Array.from(drag.dataTransfer?.types ?? []).includes('Files')
    if (mayBeLink && isEditable(drag.target)) return
    drag.preventDefault()
    if (drag.type === 'dragover' && drag.dataTransfer) drag.dataTransfer.dropEffect = 'none'
  }
  target.addEventListener('dragover', refuse)
  // After `refuse`, which still needs to see the drop as internal. Not
  // capturing either, for the drop handlers below.
  target.addEventListener('drop', refuse)
  target.addEventListener('drop', ended)
}

// WebKitGTK on Linux announces a file from the file manager only as its file://
// address (`text/uri-list`). Elsewhere that type means a link dragged in from
// another app, which is not a file drop.
let addressDrops = typeof navigator !== 'undefined' && /linux/i.test(navigator.userAgent)

export function fileAddressDrops(): boolean {
  return addressDrops
}

/** Whether a drag carries files from outside the page (the file manager). macOS
 *  and Windows announce them as `Files`; Linux as their addresses, and the files
 *  themselves then come from Go (filedrop.go, readNativeDrop). A link dragged in
 *  on Linux looks the same until the drop (see droppedFileAddresses). */
export function carriesFiles(data: DataTransfer | null | undefined): boolean {
  if (internalDrag || !data) return false
  const types = Array.from(data.types ?? [])
  return types.includes('Files') || (addressDrops && types.includes('text/uri-list'))
}

export function isEditable(target: EventTarget | null): boolean {
  // Not `instanceof Element`: a target in a message frame is of another realm.
  const closest = (target as Element | null)?.closest
  if (typeof closest !== 'function') return false
  return !!closest.call(target, 'input, textarea, [contenteditable]:not([contenteditable="false"])')
}

export function resetDragsForTests(addresses: boolean) {
  internalDrag = false
  startedAt = null
  addressDrops = addresses
}
