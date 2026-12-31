import { useConversationView } from './conversationView'
import { useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { ReactNode, Ref } from 'react'
import { ChevronUp, Copy } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { copyText, openExternal } from '../../lib/native'
import { messageRenderKey } from '../../states/mail'
import { thread$ } from '../../states/thread'
import type { Message } from '../../types'
import {
  MESSAGE_BODY_MAX_HEIGHT,
  bodyContentKey,
  getShortenedLinkText,
  messageContentBlocks,
  normalizeBodySection,
  plainBodyLinks,
  plainBodySections,
  sectionHighlightTexts,
  type BodySection,
  splitInlineMarkup,
} from './messageHelpers'
import { BubbleHtmlFrame } from './BubbleHtmlFrame'
import { matchRanges } from './frameSearchHighlight'
import { isQuoteUnfolded, setQuoteUnfolded, splitQuotedBody } from './quoteFold'
import { foldStartWithOwnSignature, useOwnSignatureComposerText, useOwnSignatureText } from './ownSignatureFold'
import { ConversationHoldContext, ConversationScrollIntentContext } from './useConversationScroll'
import { FOLDED_SCROLL_ATTR, paneScrolls } from './messagePaging'
import {
  BodyFoldContext,
  type BodyFoldControl,
  BodyToggleContext,
  FOLDED_BODY_MASK,
  foldedLineCount,
  isBodyCollapsed,
  isBodyExpanded,
  isBodyUnfolded,
  lineHeightOf,
  markQuoteOpenedWhileUnfolded,
  setBodyCollapsed,
  setBodyExpanded,
  setBodyUnfolded,
  takeQuoteOpenedWhileUnfolded,
} from './longBodyFold'
import type { FrameSurface } from './frameTheme'

const setHoveredLink = (url: string | null) => thread$.hoveredLink.set(url)

// The message body: the sandboxed HTML view, or the plain/markdown renderer with
// inline bold/italic/code, fenced code blocks (with copy buttons) and links,
// highlighting the in-thread search query when one is active.
export function MessageBubbleBody({
  message,
  useHtmlBody,
  translatedBody = null,
  translatedHtml = null,
  outgoing = false,
  surface = 'bubble',
  allowRemote = false,
  article = false,
  normalizedSearchQuery,
  activeSearchOffset,
  fullHeight = false,
  scrollInside = false,
  onNaturalWidth,
}: {
  message: Message
  useHtmlBody: boolean
  /** Plain translated reply text, also the fallback for HTML translation. */
  translatedBody?: string | null
  translatedHtml?: string | null
  /** Whether this message sits in an outgoing bubble; its HTML frame is painted
   *  with that bubble's colors. */
  outgoing?: boolean
  /** A chat bubble, a draft's, or a traditional layout's row: what a darkened body blends onto. */
  surface?: FrameSurface
  /** Whether this message's remote content may load (account setting, allowed
   *  sender, or a reveal the user just made). */
  allowRemote?: boolean
  article?: boolean
  normalizedSearchQuery: string
  /** Which of this message's matches the search is parked on, -1 for none:
   *  that one gets the stronger highlight and is what the pane scrolls to. */
  activeSearchOffset: number
  /** Always show the whole body instead of folding a long one — the
   *  traditional layout, or the reader asking for full messages in chat. */
  fullHeight?: boolean
  /** Scroll a long body inside a capped box instead of folding it, as the
   *  reader may choose for chat. Ignored with `fullHeight`. */
  scrollInside?: boolean
  /** HTML body only: the width a plain-text-like document needs, null when it should fill the bubble. */
  onNaturalWidth?: (width: number | null) => void
}) {
  const { t } = useTranslation()
  const { active } = useConversationView()
  const bodyRef = useRef<HTMLDivElement | null>(null)
  const releasePinForUserScroll = useContext(ConversationScrollIntentContext)
  // The active <mark> is scrolled to from here, where it is rendered — the pane
  // only knows which message to bring into view, and its own effect runs a
  // render before this body has moved its highlight. (The HTML frame does the
  // same for the marks it places inside its document.)
  // Also when the body is built anew around it (the reader switched to
  // scrolling inside, which starts at the top).
  const scrolls = scrollInside && !fullHeight
  useEffect(() => {
    if (!active || activeSearchOffset < 0) return
    const mark = bodyRef.current?.querySelector<HTMLElement>('[data-search-active="true"]')
    mark?.scrollIntoView({ block: 'center', behavior: 'smooth' })
  }, [activeSearchOffset, normalizedSearchQuery, message.id, scrolls])

  // The plain body's quoted tail folds behind a toggle (see quoteFold).
  const quoteKey = bodyContentKey(message.body)
  const [quoteUnfolded, setQuoteUnfoldedState] = useState(() => isQuoteUnfolded(quoteKey))
  useEffect(() => setQuoteUnfoldedState(isQuoteUnfolded(quoteKey)), [quoteKey])

  // My own signature folds with the quote.
  const ownSignature = useOwnSignatureText(message)
  const ownComposerSignature = useOwnSignatureComposerText(message)

  // A search parked on one of this body's matches unfolds it, so the match can
  // be scrolled to.
  const foldProps = {
    messageId: message.id,
    fullHeight,
    searchFocus: activeSearchOffset >= 0 ? `${normalizedSearchQuery}\n${activeSearchOffset}` : null,
  }
  const Body = scrolls ? ScrollingBody : FoldableBody
  if (useHtmlBody && (!translatedBody || translatedHtml)) {
    return (
      <Body {...foldProps}>
        <BubbleHtmlFrame
          html={translatedHtml ?? message.body_html!}
          attachments={message.attachments}
          outgoing={outgoing}
          surface={surface}
          allowRemote={allowRemote}
          article={article}
          mediaMissing={message.media_missing ?? 0}
          searchQuery={normalizedSearchQuery}
          activeSearchOffset={activeSearchOffset}
          onLinkHover={setHoveredLink}
          // A folded or full body never scrolls itself, so the wheel always
          // moves the pane; one that scrolls inside leaves the pane where it is.
          onUserScrollIntent={scrolls ? undefined : releasePinForUserScroll}
          onNaturalWidth={onNaturalWidth}
          ownSignature={ownSignature}
        />
      </Body>
    )
  }

  const foldStart = foldStartWithOwnSignature(
    message.body,
    message.body_quote_start,
    ownSignature,
    ownComposerSignature,
  )
  const { reply, quote } = translatedBody
    ? {
        reply: {
          text: translatedBody,
          links: plainBodyLinks(translatedBody, undefined),
        },
        quote: null,
      }
    : plainBodySections(message.body, foldStart, plainBodyLinks(message.body, message.body_links))
  // Named for what it hides: just my signature, or the quote (with it).
  const signatureOnly = !!quote && !splitQuotedBody(message.body, message.body_quote_start).quote
  // A search parked on a match inside the folded quote opens it: the reply's
  // matches come first in the count, so any later occurrence is in the quote.
  const replyHits =
    quote && activeSearchOffset >= 0
      ? sectionHighlightTexts(reply).reduce((sum, text) => sum + matchRanges([text], normalizedSearchQuery).hits, 0)
      : 0
  const showQuote = !!quote && (quoteUnfolded || (activeSearchOffset >= 0 && activeSearchOffset >= replyHits))
  // Matches are numbered as they are rendered, in the same order the search bar
  // counted them (plainHighlightTexts walks these blocks), so occurrence n here
  // is occurrence n there. Reset on every render pass.
  let matchOrdinal = 0

  // matchRanges is the matcher the search bar counted with (and the one the HTML
  // frame marks with), so every match it counted gets a <mark> here — a private
  // regex would disagree with it over case folding: /i/i does not match "İ".
  function renderHighlightedPlainText(content: string, keyPrefix: string): ReactNode {
    if (!normalizedSearchQuery) return content
    const hits = matchRanges([content], normalizedSearchQuery).ranges.get(0)
    if (!hits) return content

    const nodes: ReactNode[] = []
    let cursor = 0
    for (const [from, to] of hits) {
      if (to <= cursor) continue
      const start = Math.max(from, cursor)
      if (start > cursor) nodes.push(content.slice(cursor, start))
      const active = matchOrdinal === activeSearchOffset
      matchOrdinal += 1
      nodes.push(
        <mark
          key={`${keyPrefix}-match-${start}`}
          data-search-active={active ? 'true' : undefined}
          className={`rounded px-0.5 ${
            active ? 'bg-amber-300 text-black' : 'bg-amber-200/70 text-inherit dark:bg-amber-400/35'
          }`}
        >
          {content.slice(start, to)}
        </mark>,
      )
      cursor = to
    }
    if (cursor < content.length) nodes.push(content.slice(cursor))
    return nodes
  }

  function renderText(content: string, keyPrefix: string) {
    return splitInlineMarkup(content).map((chunk, index) => {
      if (chunk.type === 'bold') {
        return (
          <strong key={`${keyPrefix}-${index}`} className="font-semibold">
            {renderHighlightedPlainText(chunk.text, `${keyPrefix}-bold-${index}`)}
          </strong>
        )
      }
      if (chunk.type === 'italic') {
        return (
          <em key={`${keyPrefix}-${index}`}>
            {renderHighlightedPlainText(chunk.text, `${keyPrefix}-italic-${index}`)}
          </em>
        )
      }
      if (chunk.type === 'code') {
        return (
          <code
            key={`${keyPrefix}-${index}`}
            className="rounded bg-black/5 px-1 py-0.5 font-mono text-[0.9em] text-primary dark:bg-white/10"
          >
            {renderHighlightedPlainText(chunk.text, `${keyPrefix}-code-${index}`)}
          </code>
        )
      }
      return renderHighlightedPlainText(chunk.text, `${keyPrefix}-${index}`)
    })
  }

  // Reply and quote are normalized apart, the way plainHighlightTexts counts them.
  function renderSection(source: BodySection, section: string) {
    const { text, links } = normalizeBodySection(source.text, source.links)
    return messageContentBlocks(text, links).map((block, blockIndex) => {
      if (block.type === 'code') {
        return (
          <div key={`${section}-code-${blockIndex}`} className="group relative my-2 max-w-full">
            <button
              type="button"
              onClick={() => copyText(block.content).catch(() => undefined)}
              className="absolute right-1.5 top-1.5 z-10 flex h-7 w-7 items-center justify-center rounded-md border border-border/70 bg-chats/90 text-secondary opacity-0 shadow-sm transition-opacity hover:text-primary group-hover:opacity-100"
              title={t('chat.copyCode')}
            >
              <Copy size={13} />
            </button>
            <pre className="m-0 max-w-full overflow-x-auto rounded-lg border border-border/60 bg-black/5 px-3 py-2.5 pr-11 pb-2 font-mono text-[calc(0.8125rem*var(--me-message-scale))] leading-relaxed text-primary shadow-inner dark:bg-white/10">
              <code className="block min-w-max whitespace-pre">{block.content}</code>
            </pre>
          </div>
        )
      }

      return (
        <span key={`${section}-inline-${blockIndex}`}>
          {block.parts.map((part, index) => {
            if (part.type === 'link') {
              return (
                <a
                  key={index}
                  href={part.content}
                  onClick={(e) => {
                    e.preventDefault()
                    openExternal(part.content)
                  }}
                  onMouseEnter={() => setHoveredLink(part.content)}
                  onMouseLeave={() => setHoveredLink(null)}
                  onFocus={() => setHoveredLink(part.content)}
                  onBlur={() => setHoveredLink(null)}
                  title={part.content}
                  className="text-accent hover:underline break-all font-semibold cursor-pointer"
                >
                  {part.label
                    ? renderText(part.label, `${section}-link-${blockIndex}-${index}`)
                    : getShortenedLinkText(part.content)}
                </a>
              )
            }
            return renderText(part.content, `${section}-text-${blockIndex}-${index}`)
          })}
        </span>
      )
    })
  }

  const quoteLabel = signatureOnly
    ? showQuote
      ? t('chat.hideSignature')
      : t('chat.showSignature')
    : showQuote
      ? t('chat.hideQuotedText')
      : t('chat.showQuotedText')
  return (
    <Body
      {...foldProps}
      boxRef={bodyRef}
      className="font-message text-[calc(0.9375rem*var(--me-message-scale))] leading-relaxed break-words whitespace-pre-wrap select-text font-normal tracking-[0.01em]"
    >
      {renderSection(reply, 'reply')}
      {quote && (
        <>
          <QuoteToggle
            open={showQuote}
            label={quoteLabel}
            onOpenChange={(open) => {
              setQuoteUnfolded(quoteKey, open)
              setQuoteUnfoldedState(open)
            }}
          />
          {showQuote && renderSection(quote, 'quote')}
        </>
      )}
    </Body>
  )
}

function assignRef(ref: Ref<HTMLDivElement> | undefined, node: HTMLDivElement | null) {
  if (typeof ref === 'function') ref(node)
  else if (ref) (ref as { current: HTMLDivElement | null }).current = node
}

// Hands the bubble's header the body's way to open or close itself.
function useBodyToggle(toggle: () => void) {
  const slot = useContext(BodyToggleContext)
  const toggleRef = useRef(toggle)
  toggleRef.current = toggle
  useLayoutEffect(() => {
    if (!slot) return
    const call = () => toggleRef.current()
    slot.current = call
    return () => {
      if (slot.current === call) slot.current = null
    }
  }, [slot])
}

// A long body in a capped box that scrolls inside the bubble, for readers who
// chose that over folding: no fold, so a quote or a search opens nothing around it.
// A double-click on the header shows it whole, and another caps it again.
function ScrollingBody({ messageId, boxRef, className = '', children }: Parameters<typeof FoldableBody>[0]) {
  const holdMessage = useContext(ConversationHoldContext)
  const foldKey = messageRenderKey(messageId)
  const [expanded, setExpandedState] = useState(() => isBodyExpanded(foldKey))
  useEffect(() => setExpandedState(isBodyExpanded(foldKey)), [foldKey])
  // The bottom fades out while there is more to scroll to, as a folded body's
  // does: an overlay scrollbar shows nothing until the reader scrolls.
  const ownRef = useRef<HTMLDivElement | null>(null)
  const recappedRef = useRef(false)
  const [more, setMore] = useState(false)
  const setRefs = useCallback(
    (node: HTMLDivElement | null) => {
      ownRef.current = node
      assignRef(boxRef, node)
    },
    [boxRef],
  )
  const measure = useCallback(() => {
    const box = ownRef.current
    if (box) setMore(box.scrollHeight - box.scrollTop - box.clientHeight > 1)
  }, [])
  useLayoutEffect(() => {
    const box = ownRef.current
    if (!box) return
    measure()
    if (typeof ResizeObserver === 'undefined') return
    // The content grows as images and the HTML frame load.
    const observer = new ResizeObserver(measure)
    observer.observe(box)
    if (box.firstElementChild) observer.observe(box.firstElementChild)
    return () => observer.disconnect()
  }, [measure])
  // Capped again, the reader may be looking at whatever came after the body.
  useLayoutEffect(() => {
    if (expanded || !recappedRef.current) return
    recappedRef.current = false
    ownRef.current?.scrollIntoView({ block: 'nearest' })
  }, [expanded])
  const setExpanded = (open: boolean) => {
    setBodyExpanded(foldKey, open)
    setExpandedState(open)
    // Growing, the bubble keeps its place, as an unfolded body does.
    if (open) holdMessage?.(messageId)
    else recappedRef.current = true
  }
  useBodyToggle(() => {
    const box = ownRef.current
    if (expanded) setExpanded(false)
    else if (box && box.scrollHeight - box.clientHeight > 1) setExpanded(true)
  })
  return (
    <div
      ref={setRefs}
      onScroll={expanded ? undefined : measure}
      className={`relative -mr-3.5 pr-3.5 ${expanded ? '' : 'overflow-y-auto'} ${className}`}
      style={
        expanded
          ? undefined
          : {
              maxHeight: MESSAGE_BODY_MAX_HEIGHT,
              ...(more ? { maskImage: FOLDED_BODY_MASK, WebkitMaskImage: FOLDED_BODY_MASK } : {}),
            }
      }
    >
      <div>{children}</div>
    </div>
  )
}

// The "•••" that opens or closes the quote. Inside the fold, so opening the
// quote can unfold the body too, and "Show less" can close it (see
// BodyFoldContext).
function QuoteToggle({
  open,
  label,
  onOpenChange,
}: {
  open: boolean
  label: string
  onOpenChange: (open: boolean) => void
}) {
  const bodyFold = useContext(BodyFoldContext)
  const onOpenChangeRef = useRef(onOpenChange)
  onOpenChangeRef.current = onOpenChange
  useLayoutEffect(() => {
    bodyFold.setQuoteCloser(() => onOpenChangeRef.current(false))
    return () => bodyFold.setQuoteCloser(null)
  }, [bodyFold])
  return (
    <span className="my-1.5 block">
      <button
        type="button"
        onClick={() => {
          if (!open) bodyFold.quoteOpened()
          onOpenChange(!open)
        }}
        title={label}
        aria-label={label}
        aria-expanded={open}
        className="flex h-3.5 w-7 cursor-pointer items-center justify-center rounded-full border border-border/70 bg-black/5 font-sans text-[10px] leading-none font-bold tracking-[1px] text-secondary hover:bg-black/10 hover:text-primary dark:bg-white/10 dark:hover:bg-white/15 aria-expanded:border-secondary aria-expanded:bg-black/15 aria-expanded:text-primary dark:aria-expanded:bg-white/25"
      >
        •••
      </button>
    </span>
  )
}

// A body taller than the bubble's cap folds to its first lines, faded out,
// above a button saying how many more there are. Unfolded, it grows to its
// full height and the conversation scrolls through it like a long page; the
// button to fold it again sticks to the bottom of the view while the body
// runs past it, so it is always at hand.
// With `fullHeight` the body shows whole, unless the reader folds it with a
// double-click on the bubble's header: its button then shows it whole again.
function FoldableBody({
  messageId,
  fullHeight,
  searchFocus,
  boxRef,
  className = '',
  children,
}: {
  messageId: string
  fullHeight: boolean
  /** The search match this body is parked on (query and offset), null for none. */
  searchFocus: string | null
  boxRef?: Ref<HTMLDivElement>
  className?: string
  children: ReactNode
}) {
  const { t } = useTranslation()
  const holdMessage = useContext(ConversationHoldContext)
  const releasePinForUserScroll = useContext(ConversationScrollIntentContext)
  const wrapperRef = useRef<HTMLDivElement | null>(null)
  const contentRef = useRef<HTMLDivElement | null>(null)
  // Null until measured: an unmeasured body starts folded, so a long one
  // never shows whole for a moment before it folds.
  const [hiddenLines, setHiddenLines] = useState<number | null>(null)
  // Kept when the server's copy of a sent reply takes the place of the local
  // one: the bubble stays, under a new message id.
  const foldKey = messageRenderKey(messageId)
  const [unfolded, setUnfoldedState] = useState(() => isBodyUnfolded(foldKey))
  useEffect(() => setUnfoldedState(isBodyUnfolded(foldKey)), [foldKey])
  // Only a chat bubble's header folds a full-height body: the same mail in a
  // traditional layout or its own tab still shows whole.
  const inBubble = useContext(BodyToggleContext) !== null
  const [collapsed, setCollapsedState] = useState(() => inBubble && isBodyCollapsed(foldKey))
  useEffect(() => setCollapsedState(inBubble && isBodyCollapsed(foldKey)), [inBubble, foldKey])
  // Whether this body folds at all: a full-height one only once folded.
  const foldable = !fullHeight || collapsed
  const refoldedRef = useRef(false)
  // The search match the reader folded the body over: "Show less" wins over
  // the search until it moves on to another match.
  const [dismissedFocus, setDismissedFocus] = useState<string | null>(null)
  if (searchFocus === null && dismissedFocus !== null) setDismissedFocus(null)
  const searchOpen = searchFocus !== null && searchFocus !== dismissedFocus
  // In a conversation that fits the view, the wheel and the arrow keys have
  // nothing else to move: the folded body scrolls inside itself then, so the
  // reader reads on without a click first. Only then: a box scrolling inside
  // a conversation that scrolls too is hard to steer, both under one wheel.
  // Checked as the pointer or focus comes to it, before the wheel or a key does.
  const [scrollsInside, setScrollsInside] = useState(false)
  const [moreBelow, setMoreBelow] = useState(true)
  const boxElRef = useRef<HTMLDivElement | null>(null)
  const setBoxRefs = useCallback(
    (node: HTMLDivElement | null) => {
      boxElRef.current = node
      assignRef(boxRef, node)
    },
    [boxRef],
  )
  const checkPane = () => {
    const pane = wrapperRef.current?.closest<HTMLElement>('[data-message-scroller]')
    setScrollsInside(!!pane && !paneScrolls(pane))
  }
  const measureMoreBelow = () => {
    const box = boxElRef.current
    if (box) setMoreBelow(box.scrollHeight - box.scrollTop - box.clientHeight > 1)
  }

  const countHiddenLines = () => {
    const content = contentRef.current
    return content ? foldedLineCount(content.offsetHeight, lineHeightOf(content)) : 0
  }
  useLayoutEffect(() => {
    const content = contentRef.current
    if (!foldable || !content) return
    const measure = () => setHiddenLines(countHiddenLines())
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(content)
    return () => observer.disconnect()
  }, [foldable])

  const long = foldable && hiddenLines !== 0
  const folded = long && (fullHeight || !unfolded) && !searchOpen
  const foldScrolls = folded && scrollsInside
  // Folded again, it starts at its top, faded out below.
  useLayoutEffect(() => {
    if (!folded) setMoreBelow(true)
  }, [folded])
  const foldedRef = useRef(folded)
  foldedRef.current = folded

  // Opens or folds the body, the way its view does: a full-height body that
  // opens shows whole again, with no "Show less".
  const applyOpen = useCallback(
    (open: boolean) => {
      if (fullHeight) {
        setBodyCollapsed(foldKey, !open)
        setCollapsedState(!open)
      } else {
        setBodyUnfolded(foldKey, open)
        setUnfoldedState(open)
      }
    },
    [fullHeight, foldKey],
  )

  // A body the search opened stays open when the search closes, so the reader
  // can read on from the match.
  useLayoutEffect(() => {
    if (!searchOpen || (fullHeight ? !collapsed : isBodyUnfolded(foldKey))) return
    applyOpen(true)
  }, [fullHeight, collapsed, searchOpen, foldKey, applyOpen])

  // Folding a body the reader has scrolled into leaves them looking at
  // whatever came after it: bring the folded bubble back into view.
  useLayoutEffect(() => {
    if (!folded || !refoldedRef.current) return
    refoldedRef.current = false
    wrapperRef.current?.scrollIntoView({ block: 'nearest' })
  }, [folded])

  const setUnfolded = useCallback(
    (open: boolean) => {
      applyOpen(open)
      // Unfolding grows the bubble downwards from where it sits; otherwise a
      // thread parked at its end would follow the body's end instead.
      if (open) holdMessage?.(messageId)
      else refoldedRef.current = true
    },
    [applyOpen, messageId, holdMessage],
  )
  // "Show less" undoes whatever unfolded the body: a quote opened since then
  // closes again.
  const quoteCloserRef = useRef<(() => void) | null>(null)
  const bodyFold = useMemo<BodyFoldControl>(
    () => ({
      quoteOpened: () => {
        // A full-height view has no "Show less" to close the quote with, and
        // must not open the capped bubble's fold.
        if (fullHeight) {
          if (collapsed) setUnfolded(true)
          return
        }
        markQuoteOpenedWhileUnfolded(foldKey)
        if (!isBodyUnfolded(foldKey)) setUnfolded(true)
      },
      setQuoteCloser: (close) => {
        quoteCloserRef.current = close
      },
      // A link reached with Tab below the fold would otherwise have focus
      // where nobody can see it.
      focused: (bottom, reveal) => {
        const wrapper = wrapperRef.current
        if (!foldedRef.current || !wrapper) return
        if (bottom <= wrapper.getBoundingClientRect().top + MESSAGE_BODY_MAX_HEIGHT) return
        // Moving focus is the reader moving through the thread: nothing holds
        // the bubble in place, and once it is laid out unfolded the view goes
        // to what has focus (the browser went there while it was cut off).
        applyOpen(true)
        requestAnimationFrame(() => {
          releasePinForUserScroll?.()
          reveal()
        })
      },
    }),
    [foldKey, fullHeight, collapsed, applyOpen, setUnfolded, releasePinForUserScroll],
  )
  const showLess = () => {
    if (takeQuoteOpenedWhileUnfolded(foldKey)) quoteCloserRef.current?.()
    setDismissedFocus(searchFocus)
    setUnfolded(false)
  }
  const showsLess = long && !fullHeight && unfolded
  useBodyToggle(() => {
    if (folded) setUnfolded(true)
    else if (showsLess) showLess()
    else if (fullHeight && countHiddenLines() > 0) {
      setDismissedFocus(searchFocus)
      setUnfolded(false)
    }
  })

  const buttonClass =
    'flex cursor-pointer items-center gap-1 rounded-full border border-border/60 bg-header/95 px-2.5 py-0.5 font-sans text-[0.6875rem] font-semibold whitespace-nowrap text-secondary shadow-sm transition-colors hover:text-primary'
  return (
    <div ref={wrapperRef} className="relative" onPointerEnter={checkPane}>
      <div
        ref={setBoxRefs}
        // Clipped, not hidden: a box with hidden overflow still scrolls to
        // whatever takes focus or is selected in it, cutting off its start.
        className={`relative -mr-3.5 pr-3.5 ${foldScrolls ? 'overflow-y-auto' : folded ? 'overflow-clip' : ''} ${className}`}
        {...(foldScrolls ? { [FOLDED_SCROLL_ATTR]: '' } : {})}
        onScroll={foldScrolls ? measureMoreBelow : undefined}
        onFocus={(event) => {
          checkPane()
          const target = event.target
          // Focus moving into a mail's frame (a click in it) focuses the
          // whole frame here, whose bottom is the mail's end: the frame's own
          // focusin listener measures what took focus inside it instead.
          if (target.tagName === 'IFRAME') return
          bodyFold.focused(target.getBoundingClientRect().bottom, () => target.scrollIntoView({ block: 'nearest' }))
        }}
        style={
          folded
            ? {
                maxHeight: MESSAGE_BODY_MAX_HEIGHT,
                // Scrolled to its end, nothing is cut off.
                ...(foldScrolls && !moreBelow
                  ? {}
                  : { maskImage: FOLDED_BODY_MASK, WebkitMaskImage: FOLDED_BODY_MASK }),
              }
            : undefined
        }
      >
        <div ref={contentRef}>
          <BodyFoldContext.Provider value={bodyFold}>{children}</BodyFoldContext.Provider>
        </div>
      </div>
      {folded && !!hiddenLines && (
        <button
          type="button"
          onClick={() => setUnfolded(true)}
          aria-expanded={false}
          className={`absolute right-0 bottom-0 ${buttonClass}`}
        >
          <span aria-hidden="true">…</span>
          {t('chat.moreLines', { count: hiddenLines })}
        </button>
      )}
      {showsLess && (
        <div
          // Stuck, the row lies over the body: only its button takes clicks.
          // It sticks inside the conversation's padding, which already keeps
          // clear of the composer floating over its end.
          className="pointer-events-none sticky bottom-0 mt-1.5 flex justify-end"
        >
          <button type="button" onClick={showLess} aria-expanded className={`pointer-events-auto ${buttonClass}`}>
            <ChevronUp size={12} />
            {t('common.showLess')}
          </button>
        </div>
      )}
    </div>
  )
}
