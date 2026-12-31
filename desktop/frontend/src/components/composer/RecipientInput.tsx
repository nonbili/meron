import { X } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { Contact } from '../../types'
import { suggestContacts, formatContact } from '../../lib/contacts'
import { useTranslation } from '../../lib/i18n'
import { useEscapeKey } from '../../lib/useEscapeKey'
import { clsx } from '../../lib/utils'
import {
  isCompleteRecipient,
  joinRecipients,
  normalizeRecipientInput,
  parseRecipient,
  pasteRecipientInput,
  recipientSeparatorIndices,
  rewriteRecipients,
  splitRecipients,
} from '../../lib/recipientInput'

/** A recipient dragged out of a chip field, as the drop target reads it. */
export type RecipientDrag = {
  /** The composer it came from: one composer's drop never edits another's fields. */
  source: string
  field: string
  index: number
  entry: string
}

/** Chips dragged between a composer's fields carry this type. */
export const RECIPIENT_DRAG_TYPE = 'application/x-meron-recipient'

type RecipientInputProps = {
  value: string
  onChange: (value: string) => void
  accountId: string
  placeholder?: string
  /** Names the input where no label element does. */
  label?: string
  autoFocus?: boolean
  inputRef?: React.Ref<HTMLInputElement>
  onTab?: () => void
  /** Bare addresses, as search's `from:`/`to:` take them: a pick adds the address, not `Name <address>`. */
  bare?: boolean
  /** Rewrites what an edit leaves, before `onChange` gets it. */
  rewrite?: (value: string) => string
  className?: string
  /** Show each finished recipient as a chip, with only the one being typed as text. */
  chips?: boolean
  /** Where chips can be dragged between fields: this field's name and its
   * composer's, and what to do with a chip dropped here from a field of the
   * same composer (`at` is the chip index it lands before). */
  drag?: {
    source: string
    field: string
    onMove: (from: RecipientDrag, at: number) => void
    onStart?: () => void
    onEnd?: () => void
  }
}

// A comma-separated recipient field carries multiple addresses; autocomplete
// only ever completes the token after the final comma — outside quotes, as a
// quoted name like `"Lee, Ann"` holds one. Returns the leading portion
// (including that comma) plus the active token being typed.
function splitTail(value: string): { head: string; tail: string } {
  const idx = recipientSeparatorIndices(value).at(-1) ?? -1
  if (idx === -1) return { head: '', tail: value }
  return { head: value.slice(0, idx + 1), tail: value.slice(idx + 1) }
}

const inputClass = 'w-full bg-transparent text-[0.8125rem] text-primary placeholder-secondary outline-none'
// After the chips, taking the rest of their line, or a line of its own when
// too little is left.
const chipInputClass =
  'h-5.5 min-w-24 flex-1 basis-24 bg-transparent text-[0.8125rem] text-primary placeholder-secondary outline-none'

function readDrag(event: React.DragEvent): RecipientDrag | null {
  try {
    const drag = JSON.parse(event.dataTransfer.getData(RECIPIENT_DRAG_TYPE)) as RecipientDrag
    return typeof drag?.entry === 'string' && typeof drag.index === 'number' ? drag : null
  } catch {
    return null
  }
}

export function RecipientInput({
  value,
  onChange,
  accountId,
  placeholder,
  label,
  autoFocus,
  inputRef,
  onTab,
  bare = false,
  rewrite,
  className = inputClass,
  chips = false,
  drag,
}: RecipientInputProps) {
  const { t } = useTranslation()
  const [suggestions, setSuggestions] = useState<Contact[]>([])
  const [open, setOpen] = useState(false)
  const [active, setActive] = useState(0)
  const [focused, setFocused] = useState(false)
  // The chip Backspace or the arrow keys picked, which a second Backspace removes.
  const [picked, setPicked] = useState<number | null>(null)
  // Select All with nothing typed takes in every chip, to remove or paste over.
  const [allPicked, setAllPicked] = useState(false)
  // Where a dragged chip would land: before the chip at this index.
  const [dropAt, setDropAt] = useState<number | null>(null)
  const focusedRef = useRef(false)
  const suggestionsEnabledRef = useRef(false)
  const blurTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const ownInput = useRef<HTMLInputElement | null>(null)
  const caretRef = useRef<{ input: HTMLInputElement; position: number } | null>(null)
  useLayoutEffect(() => {
    const caret = caretRef.current
    if (caret) {
      caret.input.setSelectionRange(caret.position, caret.position)
      caretRef.current = null
    }
  })

  // With chips the input holds only the token being typed; the entries before
  // it are chips. At rest, a complete address left without a separator (as a
  // reply fills To) is a chip too.
  const split = chips ? splitRecipients(value) : { entries: [], tail: value }
  const settled = chips && !focused && isCompleteRecipient(split.tail)
  const entries = settled ? [...split.entries, split.tail.trim()] : split.entries
  const inputValue = settled ? '' : split.tail
  const withTail = (text: string) => (chips ? joinRecipients(entries, text) : text)

  const tail = splitTail(value).tail.trim()
  // The account and token the held suggestions were looked up for.
  const lookupKey = `${accountId}\n${tail}`
  const suggestionsKeyRef = useRef('')

  // Fetch suggestions (debounced) while focused and typing. An empty token
  // shows nothing: a list of top correspondents on every open composer only
  // covers the fields below it.
  useEffect(() => {
    if (!tail) {
      setOpen(false)
      setSuggestions([])
      suggestionsKeyRef.current = ''
      return
    }
    if (!focusedRef.current || !suggestionsEnabledRef.current) return
    let cancelled = false
    const timer = setTimeout(async () => {
      const results = await suggestContacts(accountId, tail)
      if (cancelled || !suggestionsEnabledRef.current) return
      // Kept even when focus has left, so coming back finds the lookup for
      // the token as it stands rather than one from before the last edit.
      suggestionsKeyRef.current = `${accountId}\n${tail}`
      setSuggestions(results)
      setActive(0)
      setOpen(focusedRef.current && results.length > 0)
    }, 120)
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }, [tail, accountId])

  // A pick names a chip by its place, which any change to the field (a chip
  // removed, or moved here or away by a drag) may give to another.
  useEffect(() => {
    setPicked(null)
    setAllPicked(false)
  }, [value])

  // The topmost Escape layer, so closing the list leaves a form or dialog around it open.
  useEscapeKey(() => setOpen(false), open && suggestions.length > 0)

  function accept(contact: Contact) {
    suggestionsEnabledRef.current = false
    const formatted = bare ? contact.addr : formatContact(contact)
    if (chips) {
      onChange(joinRecipients([...entries, formatted]))
    } else {
      const { head } = splitTail(value)
      const prefix = head ? `${head} ` : ''
      onChange(`${prefix}${formatted}, `)
    }
    setOpen(false)
    setSuggestions([])
    suggestionsKeyRef.current = ''
  }

  function removeChip(index: number) {
    setPicked(null)
    onChange(
      joinRecipients(
        entries.filter((_, i) => i !== index),
        inputValue,
      ),
    )
  }

  /** Take a chip back into the input to change it; what was being typed
   * becomes a chip of its own first. */
  function editChip(index: number) {
    const rest = entries.filter((_, i) => i !== index)
    const typed = inputValue.trim()
    // Half an address being typed is not made a recipient to make room.
    if (typed && !isCompleteRecipient(typed)) {
      ownInput.current?.focus()
      return
    }
    const entry = entries[index]
    setPicked(null)
    onChange(joinRecipients(typed ? [...rest, typed] : rest, entry))
    const input = ownInput.current
    if (input) {
      caretRef.current = { input, position: entry.length }
      input.focus()
    }
  }

  function onKeyDown(e: React.KeyboardEvent<HTMLInputElement>) {
    // Keys an input method is using to compose text are its own.
    if (e.nativeEvent.isComposing || e.keyCode === 229) return
    const plainTab = e.key === 'Tab' && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey
    if (e.key === 'Tab' && (!plainTab || !(open && suggestions.length > 0))) {
      suggestionsEnabledRef.current = false
      setOpen(false)
      if (onTab && plainTab) {
        e.preventDefault()
        onTab()
      }
      return
    }
    if (open && suggestions.length > 0) {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        setActive((i) => (i + 1) % suggestions.length)
        return
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        setActive((i) => (i - 1 + suggestions.length) % suggestions.length)
        return
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        e.preventDefault()
        accept(suggestions[active])
        return
      }
    }
    if (!chips) return
    const input = e.currentTarget
    const atStart = input.selectionStart === 0 && input.selectionEnd === 0
    if (e.key.toLowerCase() === 'a' && (e.ctrlKey || e.metaKey) && !e.altKey && !inputValue && entries.length) {
      e.preventDefault()
      setPicked(null)
      setAllPicked(true)
      return
    }
    if (allPicked) {
      setAllPicked(false)
      if (e.key === 'Backspace' || e.key === 'Delete') {
        e.preventDefault()
        onChange('')
      } else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
        // Typed over every chip picked: what is typed takes their place.
        e.preventDefault()
        suggestionsEnabledRef.current = true
        onChange(e.key)
      }
      return
    }
    if (picked !== null) {
      if (e.key === 'Backspace' || e.key === 'Delete') {
        e.preventDefault()
        removeChip(picked)
        return
      }
      if (e.key === 'ArrowLeft') {
        e.preventDefault()
        setPicked(Math.max(0, picked - 1))
        return
      }
      if (e.key === 'ArrowRight') {
        e.preventDefault()
        setPicked(picked + 1 < entries.length ? picked + 1 : null)
        return
      }
      if (e.key === 'Enter') {
        e.preventDefault()
        editChip(picked)
        return
      }
      setPicked(null)
      return
    }
    // Backspace at the start first picks the last chip, so one stray press
    // cannot drop a recipient; a second removes it.
    if (entries.length && atStart && (e.key === 'Backspace' || e.key === 'ArrowLeft')) {
      e.preventDefault()
      setPicked(entries.length - 1)
      return
    }
    // Enter finishes the address being typed, as a separator would.
    if (e.key === 'Enter' && inputValue.trim()) {
      e.preventDefault()
      onChange(joinRecipients([...entries, inputValue.trim()]))
    }
  }

  const draggable = !!drag
  const chipDropProps = drag && {
    onDragOver: (event: React.DragEvent<HTMLDivElement>) => {
      if (!event.dataTransfer.types.includes(RECIPIENT_DRAG_TYPE)) return
      event.preventDefault()
      event.dataTransfer.dropEffect = 'move'
      // Before the chip under the pointer, or after it past its middle; past
      // every chip, at the end.
      const chip = (event.target as HTMLElement).closest<HTMLElement>('[data-chip-index]')
      let at = entries.length
      if (chip && event.currentTarget.contains(chip)) {
        const index = Number(chip.dataset.chipIndex)
        const rect = chip.getBoundingClientRect()
        at = event.clientX > rect.left + rect.width / 2 ? index + 1 : index
      }
      setDropAt(at)
    },
    onDragLeave: (event: React.DragEvent<HTMLDivElement>) => {
      if (event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget)) return
      setDropAt(null)
    },
    onDrop: (event: React.DragEvent<HTMLDivElement>) => {
      const moved = readDrag(event)
      const at = dropAt ?? entries.length
      setDropAt(null)
      if (!moved) return
      event.preventDefault()
      if (moved.source === drag.source) {
        drag.onMove(moved, at)
        // The chip it came from may be gone (its key changed with its place),
        // and with it the dragend that would have ended the drag.
        drag.onEnd?.()
      } else {
        // From another composer window: a copy, as its own field keeps it.
        onChange(joinRecipients([...entries.slice(0, at), moved.entry, ...entries.slice(at)], inputValue))
      }
    },
  }

  const input = (
    <input
      aria-label={label}
      ref={(node) => {
        ownInput.current = node
        if (typeof inputRef === 'function') inputRef(node)
        else if (inputRef) (inputRef as React.MutableRefObject<HTMLInputElement | null>).current = node
      }}
      autoFocus={autoFocus}
      value={inputValue}
      placeholder={chips && entries.length ? undefined : placeholder}
      spellCheck={false}
      className={chips ? chipInputClass : className}
      onChange={(e) => {
        suggestionsEnabledRef.current = true
        setPicked(null)
        setAllPicked(false)
        const input = e.currentTarget
        const raw = input.value
        // Leave deletions and mid-field typing alone: users must be able to
        // backspace through separators and edit without losing their caret.
        const deleting = (e.nativeEvent as InputEvent).inputType?.startsWith('delete') || raw.length < inputValue.length
        const atEnd = input.selectionStart === raw.length && input.selectionEnd === raw.length
        const event = e.nativeEvent as InputEvent
        const composing = event.isComposing || event.inputType === 'insertCompositionText'
        const next = withTail(raw)
        const edited = deleting || !atEnd || composing ? next : normalizeRecipientInput(next)
        if (composing || !rewrite) {
          onChange(edited)
          return
        }
        const rewritten = rewriteRecipients(
          edited,
          atEnd ? edited.length : (input.selectionStart ?? raw.length),
          rewrite,
        )
        // A value set from here moves the caret to the end: keep it where the typing was.
        if (rewritten.value !== edited) caretRef.current = { input, position: rewritten.caret }
        onChange(rewritten.value)
      }}
      onPaste={(e) => {
        // Read the clipboard before the single-line input removes tabs/newlines.
        e.preventDefault()
        const input = e.currentTarget
        const start = input.selectionStart ?? inputValue.length
        const end = input.selectionEnd ?? start
        const pasted = pasteRecipientInput(inputValue, start, end, e.clipboardData.getData('text'))
        suggestionsEnabledRef.current = true
        // Over every chip picked: the paste takes their place.
        const next = allPicked ? pasted.value : withTail(pasted.value)
        setAllPicked(false)
        // What the paste finished became chips; the caret stays in what is left.
        const left = chips ? splitRecipients(next).tail : next
        const position = Math.max(0, pasted.caret - (pasted.value.length - left.length))
        const result = rewrite ? rewriteRecipients(next, position, rewrite) : { value: next, caret: position }
        caretRef.current = { input, position: result.caret }
        onChange(result.value)
      }}
      onKeyDown={onKeyDown}
      onFocus={() => {
        focusedRef.current = true
        setFocused(true)
        if (blurTimer.current) clearTimeout(blurTimer.current)
        // A complete address shown as a chip at rest stays one.
        if (settled) onChange(joinRecipients(entries))
        // Focusing never starts suggesting; typing does (see onChange). Coming
        // back to a token that was mid-edit reopens what it had, though —
        // but only a lookup for that very token and account, never one the
        // edit overtook, or Tab would insert a recipient nobody typed.
        const resume = tail.length > 0 && suggestions.length > 0 && suggestionsKeyRef.current === lookupKey
        if (resume) suggestionsEnabledRef.current = true
        setOpen(resume)
      }}
      onBlur={() => {
        focusedRef.current = false
        setFocused(false)
        setPicked(null)
        setAllPicked(false)
        // Delay so a mousedown on a suggestion registers before we close.
        blurTimer.current = setTimeout(() => {
          setOpen(false)
        }, 150)
      }}
    />
  )

  return (
    <div className="relative min-w-0 flex-1">
      {chips ? (
        <div
          className={clsx(
            // A long list scrolls rather than push the message off the window.
            'flex max-h-24 min-w-0 flex-wrap items-center gap-1 overflow-y-auto rounded',
            dropAt !== null && 'bg-accent/5 ring-1 ring-accent/40',
          )}
          onMouseDown={(event) => {
            // A click between chips types at the end, as in one long field.
            if (event.target === event.currentTarget) {
              event.preventDefault()
              ownInput.current?.focus()
            }
          }}
          {...chipDropProps}
        >
          {entries.map((entry, index) => (
            <RecipientChip
              key={`${index}:${entry}`}
              entry={entry}
              index={index}
              picked={(allPicked || picked === index) && focused}
              dropBefore={dropAt === index}
              removeLabel={t('composer.actions.removeRecipient', { recipient: entry })}
              draggable={draggable}
              onRemove={() => removeChip(index)}
              onPick={() => {
                ownInput.current?.focus()
                setPicked(index)
              }}
              onEdit={() => editChip(index)}
              onDragStart={(event) => {
                if (!drag) return
                const data: RecipientDrag = { source: drag.source, field: drag.field, index, entry }
                event.dataTransfer.effectAllowed = 'move'
                event.dataTransfer.setData(RECIPIENT_DRAG_TYPE, JSON.stringify(data))
                // Out of the composer, a chip drops as its address text.
                event.dataTransfer.setData('text/plain', entry)
                drag.onStart?.()
              }}
              onDragEnd={() => {
                setDropAt(null)
                drag?.onEnd?.()
              }}
            />
          ))}
          {dropAt !== null && dropAt === entries.length && entries.length > 0 && (
            <span aria-hidden className="h-5 w-0.5 shrink-0 rounded-full bg-accent" />
          )}
          {input}
        </div>
      ) : (
        input
      )}
      {open && suggestions.length > 0 && (
        <ul className="absolute left-0 right-0 top-full z-50 mt-1 max-h-60 overflow-y-auto rounded-lg border border-border bg-chats py-1 shadow-xl">
          {suggestions.map((c, i) => (
            <li
              key={c.addr}
              // mousedown (not click) so it fires before the input's blur.
              onMouseDown={(e) => {
                e.preventDefault()
                accept(c)
              }}
              onMouseEnter={() => setActive(i)}
              className={`cursor-pointer px-3 py-1.5 text-[0.8125rem] ${i === active ? 'bg-accent/10' : ''}`}
            >
              {c.name.trim() && c.name.trim().toLowerCase() !== c.addr.toLowerCase() ? (
                <span>
                  <span className="text-primary">{c.name.trim()}</span>{' '}
                  <span className="text-secondary">{`<${c.addr}>`}</span>
                </span>
              ) : (
                <span className="text-primary">{c.addr}</span>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

function RecipientChip({
  entry,
  index,
  picked,
  dropBefore,
  removeLabel,
  draggable,
  onRemove,
  onPick,
  onEdit,
  onDragStart,
  onDragEnd,
}: {
  entry: string
  index: number
  picked: boolean
  dropBefore: boolean
  removeLabel: string
  draggable: boolean
  onRemove: () => void
  onPick: () => void
  onEdit: () => void
  onDragStart: (event: React.DragEvent<HTMLSpanElement>) => void
  onDragEnd: () => void
}) {
  const { name, addr } = parseRecipient(entry)
  // Something that is not an address at all, which sending would refuse.
  const invalid = !addr.includes('@')
  return (
    <>
      {dropBefore && <span aria-hidden className="h-5 w-0.5 shrink-0 rounded-full bg-accent" />}
      <span
        data-chip-index={index}
        draggable={draggable}
        title={entry}
        onDragStart={onDragStart}
        onDragEnd={onDragEnd}
        onMouseDown={(event) => {
          // Keep the focus in the input, where the keys for chips are read. Not
          // for a chip that drags: WebKit (macOS, Linux) starts no drag from a
          // press whose default was prevented. Its click (onPick) refocuses.
          if (!draggable && !(event.target as HTMLElement).closest('button')) event.preventDefault()
        }}
        onClick={onPick}
        onDoubleClick={onEdit}
        className={clsx(
          'inline-flex h-5.5 max-w-full min-w-0 select-none items-center gap-0.5 rounded-full border ps-2 pe-0.5 text-[0.75rem] leading-none',
          draggable && 'cursor-grab active:cursor-grabbing',
          invalid
            ? 'border-red-500/50 bg-red-500/10 text-red-600 dark:text-red-400'
            : picked
              ? 'border-accent bg-accent/20 text-primary'
              : 'border-border bg-hover/60 text-primary',
        )}
      >
        <span className="truncate leading-normal">{name || addr}</span>
        <button
          type="button"
          tabIndex={-1}
          aria-label={removeLabel}
          className="flex h-4 w-4 shrink-0 cursor-pointer items-center justify-center rounded-full text-secondary hover:bg-hover hover:text-primary"
          onClick={(event) => {
            event.stopPropagation()
            onRemove()
          }}
        >
          <X size={10} />
        </button>
      </span>
    </>
  )
}
