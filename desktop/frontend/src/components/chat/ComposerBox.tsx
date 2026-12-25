import { Loader2, Send } from 'lucide-react'
import type { ReactNode, RefObject } from 'react'

/** A card floating over the foot of a conversation. */
export const FLOATING_CARD = 'pointer-events-auto rounded-2xl border border-border/40 bg-chats shadow-float'

/** The textarea of a ComposerBox. It runs through the box's right padding for
 *  its scrollbar, and keeps that padding inside, to preserve the text inset. */
export const COMPOSER_TEXT =
  '-mr-2 pl-1.5 pr-3.5 max-h-[254px] bg-transparent text-[calc(0.9375rem*var(--me-message-scale))] text-primary resize-none placeholder-secondary border-none outline-none leading-[1.3333]'

const isFocused = (el: HTMLElement | null) => !!el && el.ownerDocument.activeElement === el

/** The message box floating over the end of a conversation, of mail or a chat:
 *  the text over a row of controls. */
export function ComposerBox({
  input,
  children,
}: {
  input: RefObject<HTMLTextAreaElement | null>
  children: ReactNode
}) {
  return (
    <div
      onMouseDown={(event) => {
        if (event.button !== 0 || !(event.target instanceof Element)) return
        const target = event.target
        // A press on a control while typing leaves the focus in the text, its
        // menus' items (portalled out of the box) included. Taken by the
        // control, it would be lost when the control goes (a closing menu, an
        // attachment's ×) and in any case hand the next keys to the app's
        // single-key shortcuts — archive, delete.
        if (target.closest('button, [role="button"], [role="switch"], [role="menuitem"]')) {
          if (isFocused(input.current)) event.preventDefault()
          return
        }
        // A press on the box's bare padding or the gaps of the control row
        // goes to the text, keeping its caret; the rest of the menus and
        // previews portalled out of the box keep their own presses.
        if (!event.currentTarget.contains(target)) return
        if (target.closest('a, input, textarea, select, [role], [tabindex]')) return
        event.preventDefault()
        input.current?.focus()
      }}
      className={`${FLOATING_CARD} flex flex-col gap-1 w-full p-2 focus-within:ring-1 focus-within:ring-accent transition-all duration-150`}
    >
      {children}
    </div>
  )
}

export function SendButton({
  label,
  sending,
  disabled,
  onClick,
}: {
  label: string
  sending: boolean
  disabled: boolean
  onClick: () => void
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      className={`ml-1 flex h-8 w-8 shrink-0 items-center justify-center rounded-full shadow transition-all ${
        sending
          ? 'bg-accent text-accent-label cursor-wait'
          : disabled
            ? 'bg-active text-secondary/70 cursor-not-allowed'
            : 'bg-accent text-accent-label hover:scale-105 cursor-pointer'
      }`}
      title={label}
      aria-label={label}
    >
      {sending ? <Loader2 size={13} className="animate-spin" /> : <Send size={13} className="relative left-[0.5px]" />}
    </button>
  )
}
