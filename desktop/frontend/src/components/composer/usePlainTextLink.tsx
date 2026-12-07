import { useEffect, useRef, useState, type RefObject } from 'react'
import { matchComposerShortcut } from '../../lib/shortcuts'
import { LinkUrlDialog } from './LinkDialog'
import { currentSelection, linkFieldSelection, normalizeLinkUrl, singleUrl } from './plainTextLink'

const isPlainPasteChord = (event: React.KeyboardEvent) =>
  (event.ctrlKey || event.metaKey) && event.shiftKey && (event.key === 'v' || event.key === 'V')

/**
 * Links in a plain-text body: the link shortcut (⌘/Ctrl+K) asks for the text
 * (the selection) and an address, and pasting an address onto selected text
 * links it rather than replacing it, `label (https://…)` either way (see
 * plainTextLink).
 * ⌘/Ctrl+Shift+V pastes the address as text, as before.
 *
 * Both handlers return whether they took the event, for the field's own
 * handlers to stop there.
 */
export function usePlainTextLink(fieldRef: RefObject<HTMLTextAreaElement | null>, scope?: unknown) {
  // The selection the dialog links, and the text and scope (the quick reply's
  // conversation) it was made in.
  type Target = { from: number; to: number; text: string; scope: unknown }
  const [linking, setLinking] = useState<(Target & { container?: HTMLElement }) | null>(null)
  // The address given, applied once the dialog is gone and has handed the
  // focus back: the edit goes through the field as typing does.
  const [pending, setPending] = useState<(Target & { url: string; label: string }) | null>(null)
  const plainPaste = useRef(false)
  const scopeRef = useRef(scope)
  scopeRef.current = scope

  // Gone with the conversation it was opened in, for good: coming back to it
  // doesn't bring the dialog back.
  useEffect(() => {
    setLinking(null)
  }, [scope])

  useEffect(() => {
    if (!pending) return
    setPending(null)
    const field = fieldRef.current
    // The box moved on meanwhile (another conversation's reply, or edited
    // text): the selection no longer points at what was picked.
    if (field && pending.scope === scopeRef.current && field.value === pending.text)
      linkFieldSelection(field, pending.url, pending, pending.label)
  }, [pending, fieldRef])

  const onKeyDown = (event: React.KeyboardEvent<HTMLTextAreaElement>): boolean => {
    // Only for the paste this keystroke makes, which comes before the timer.
    plainPaste.current = isPlainPasteChord(event)
    if (plainPaste.current)
      setTimeout(() => {
        plainPaste.current = false
      })
    if (matchComposerShortcut(event.nativeEvent) !== 'compose.link') return false
    // Stopped here, so the command palette on the same chord stays shut.
    event.preventDefault()
    event.stopPropagation()
    // In the full composer the dialog sits over the composer, as the rich one does.
    const container = event.currentTarget.closest<HTMLElement>('[data-composer]') ?? undefined
    const field = event.currentTarget
    if (!event.repeat) setLinking({ ...currentSelection(field), text: field.value, scope, container })
    return true
  }

  const onPaste = (event: React.ClipboardEvent<HTMLTextAreaElement>): boolean => {
    const plain = plainPaste.current
    plainPaste.current = false
    if (plain || event.defaultPrevented || event.clipboardData?.files?.length) return false
    const field = event.currentTarget
    const selection = currentSelection(field)
    const selected = field.value.slice(selection.from, selection.to)
    // An address selected is being replaced, not labelled.
    if (!selected.trim() || singleUrl(selected)) return false
    const url = singleUrl(event.clipboardData?.getData('text/plain') ?? '')
    if (!url) return false
    event.preventDefault()
    linkFieldSelection(field, url, selection)
    return true
  }

  const close = () => setLinking(null)

  const dialog = linking && linking.scope === scope && (
    <LinkUrlDialog
      initialText={linking.text.slice(linking.from, linking.to)}
      onSubmit={(url, label) => {
        close()
        if (url) setPending({ ...linking, url: normalizeLinkUrl(url), label })
      }}
      onClose={close}
      portalContainer={linking.container}
    />
  )

  return { onKeyDown, onPaste, dialog }
}
