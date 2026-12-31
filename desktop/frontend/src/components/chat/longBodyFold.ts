// Folding a long message body in a chat bubble: it shows its first lines,
// faded out, above a "211 more lines" button that unfolds it in place, so the
// conversation keeps its chat rhythm and the reader can still read a long mail
// right there by scrolling the conversation. Which bodies the reader unfolded
// is kept for the session, like the quote fold, so a bubble that scrolls out of
// view and back comes back the way it was left.

import { createContext } from 'react'
import { MESSAGE_BODY_MAX_HEIGHT } from './messageHelpers'

/** A body hiding fewer lines than this shows whole: folding it would save
 *  less room than the button and its fade take. */
export const MIN_FOLDED_LINES = 3

/** Line height assumed where the style leaves it `normal` (an HTML body,
 *  whose text sits inside its frame), as a multiple of the font size. */
const NORMAL_LINE_HEIGHT = 1.6

const unfolded = new Set<string>()
// Bodies the reader folded where the whole body shows by default: the reader
// asked for full messages, and double-clicked a header to make room.
const collapsed = new Set<string>()
// Bodies the reader showed whole where a long one scrolls inside its box. Kept
// apart from `unfolded`: a search or a quote fills that one, and a body that
// scrolls inside has no button to cap it again.
const expanded = new Set<string>()
// Bodies whose quote was opened while unfolded: "Show less" closes it again.
const quoteOpenedWhileUnfolded = new Set<string>()

export function isBodyUnfolded(key: string): boolean {
  return unfolded.has(key)
}

export function setBodyUnfolded(key: string, open: boolean) {
  if (open) unfolded.add(key)
  else unfolded.delete(key)
}

export function isBodyCollapsed(key: string): boolean {
  return collapsed.has(key)
}

export function setBodyCollapsed(key: string, fold: boolean) {
  if (fold) collapsed.add(key)
  else collapsed.delete(key)
}

export function isBodyExpanded(key: string): boolean {
  return expanded.has(key)
}

export function setBodyExpanded(key: string, open: boolean) {
  if (open) expanded.add(key)
  else expanded.delete(key)
}

export function markQuoteOpenedWhileUnfolded(key: string) {
  quoteOpenedWhileUnfolded.add(key)
}

/** Whether "Show less" should close the body's quote too; forgets it. */
export function takeQuoteOpenedWhileUnfolded(key: string): boolean {
  return quoteOpenedWhileUnfolded.delete(key)
}

/** What a quote tells the folded body around it. Opening the quote unfolds
 *  the body too, so the quote the reader asked for shows at once; "Show less"
 *  then undoes both, closing the quote it opened. */
export interface BodyFoldControl {
  quoteOpened: () => void
  /** The quote's way to close itself, for "Show less"; null when there is none. */
  setQuoteCloser: (close: (() => void) | null) => void
  /** Something in the body took keyboard focus, its bottom edge this far down
   *  the window: a folded body opens when that is below the fold, then shows
   *  it with `reveal`. */
  focused: (bottom: number, reveal: () => void) => void
}

export const BodyFoldContext = createContext<BodyFoldControl>({
  quoteOpened: () => {},
  setQuoteCloser: () => {},
  focused: () => {},
})

/** Where a bubble's body puts its way to open or close itself, for the
 *  bubble's header to call on a double-click: a body cut short shows whole,
 *  a whole one goes back to its usual size (folded, or capped to scroll), or
 *  folds when it shows whole by default. */
export type BodyToggleSlot = { current: (() => void) | null }

export const BodyToggleContext = createContext<BodyToggleSlot | null>(null)

/** How many lines of a body `contentHeight` tall a fold would hide, or 0 when
 *  the body is short enough to show whole. */
export function foldedLineCount(
  contentHeight: number,
  lineHeight: number,
  maxHeight = MESSAGE_BODY_MAX_HEIGHT,
): number {
  if (!(lineHeight > 0) || contentHeight <= maxHeight) return 0
  const hidden = Math.ceil((contentHeight - maxHeight) / lineHeight)
  return hidden >= MIN_FOLDED_LINES ? hidden : 0
}

/** The line height `element` lays its text out with, in pixels. */
export function lineHeightOf(element: Element): number {
  const style = getComputedStyle(element)
  const lineHeight = parseFloat(style.lineHeight)
  if (lineHeight > 0) return lineHeight
  return (parseFloat(style.fontSize) || 16) * NORMAL_LINE_HEIGHT
}

/** Fades a folded body out towards its bottom edge, whatever the bubble's
 *  color underneath: drafts are translucent, so painting a gradient over the
 *  text would not match. */
export const FOLDED_BODY_MASK = 'linear-gradient(to bottom, black calc(100% - 3rem), transparent)'
