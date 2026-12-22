// What the app and the script inside a mail's frame say to each other.
//
// A mail is shown in a sandboxed frame of an origin of its own: nothing in it,
// were it to get past the sanitizer and the frame's policy, reaches the app's
// page, its cookies or its API. The app can't reach into such a frame either,
// so a script of ours, the first thing in the frame's document (main.ts), does
// what needs the mail's document and reports back.
//
// The app takes what comes out of a frame as coming from the mail's sender:
// HtmlFrame.tsx checks every message before acting on it.
import type { ReaderTheme, BubbleTheme } from '../components/chat/frameTheme'
import type { QuoteToggleLabels } from '../components/chat/quoteFold'
import type { MessageFrameFont } from '../lib/fonts'
import type { Chord, IdleKey, ShortcutOverrides } from '../lib/shortcuts'

/** How the frame tells the app's shortcuts: it must decide on the spot whether
 *  a key is the app's or the browser's. */
export interface FrameShortcuts {
  overrides: ShortcutOverrides
  /** Shortcuts with nothing to do right now, whose keys stay the browser's. */
  idle: IdleKey[]
}

export interface BubbleView {
  kind: 'bubble'
  article: boolean
  /** Shrink what is wider than the bubble instead of letting it scroll. */
  autoFit: boolean
  theme: BubbleTheme
  /** My signature as plain text, which folds with the quote; '' for others' mail. */
  ownSignature: string
  quoteOpen: boolean
  labels: { quote: QuoteToggleLabels; signature: QuoteToggleLabels; copyCode: string }
}

export interface ReaderView {
  kind: 'reader'
  article: boolean
  font: MessageFrameFont
  theme: ReaderTheme
  viewportHeight: number
}

export type FrameView = BubbleView | ReaderView

export interface FrameOptions {
  /** See HtmlFrame's props of the same names. */
  contextMenu: boolean | 'except-images'
  selectionMenu: boolean
  allowRemoteImages: boolean
}

export type HostMessage =
  /** Asks for `parsed` again, from a frame that was there before its listener. */
  | { type: 'hello' }
  | { type: 'start'; view: FrameView; options: FrameOptions; shortcuts: FrameShortcuts }
  | { type: 'options'; options: FrameOptions }
  | { type: 'shortcuts'; shortcuts: FrameShortcuts }
  /** The file at `url`, which the frame asked for; null when there is none. */
  | { type: 'media'; url: string; blob: Blob | null }
  /** Files that were missing may be there now. */
  | { type: 'retryMedia' }
  /** The frame changed size: off screen, the browser may not tell it. */
  | { type: 'measure' }
  | { type: 'bubbleTheme'; theme: BubbleTheme }
  | { type: 'readerTheme'; theme: ReaderTheme }
  | { type: 'readerFont'; font: MessageFrameFont }
  | { type: 'viewport'; height: number }
  | { type: 'foldQuote'; open: boolean }
  | { type: 'search'; query: string; active: number; reveal: boolean }

export interface FrameImage {
  src: string
  filename: string
}

/** Where something is, down the frame's document. */
export interface FrameSpan {
  top: number
  bottom: number
}

export type FrameMessage =
  | { type: 'parsed' }
  | { type: 'media'; url: string }
  /** The view is styled and can be shown. */
  | { type: 'ready' }
  | { type: 'height'; height: number }
  | { type: 'naturalWidth'; width: number | null }
  | { type: 'quote'; open: boolean; byReader: boolean }
  | ({ type: 'focus' } & FrameSpan)
  | ({ type: 'reveal' } & FrameSpan)
  | { type: 'images'; images: FrameImage[]; index: number }
  | { type: 'copy'; text: string }
  | { type: 'open'; url: string }
  | { type: 'linkHover'; url: string | null }
  | { type: 'scrollIntent' }
  | { type: 'press'; x: number; y: number; button: number; buttons: number; pointerType: string }
  | { type: 'contextMenu'; x: number; y: number; link?: string; selection?: string; image?: string }
  | { type: 'key'; chord: Chord; repeat: boolean }
  | { type: 'drag'; state: 'started' | 'ended' | 'none' }
  | { type: 'fileDrag'; types: string[]; fileTypes: string[] }

export type SendToHost = (message: FrameMessage) => void
