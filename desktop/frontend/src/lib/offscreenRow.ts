const CLASS = '[content-visibility:auto] [contain-intrinsic-size:auto_67px]'

/** For mail rows: off-screen ones skip style and layout, which any layout read
 * (opening a conversation, positioning a menu) otherwise does for the whole
 * list. `auto` keeps a row's real height once it has rendered. Only in Chromium:
 * in WebKit a row that has just come into view still moves and lets clicks
 * through its contents, so one there can be lost, and WebKitGTK can leave the
 * row blank (bug 321501). */
export function offscreenRowClassFor(userAgent: string): string {
  return /Chrom(?:e|ium)\//.test(userAgent) ? CLASS : ''
}

export const offscreenRowClass = offscreenRowClassFor(navigator.userAgent)
