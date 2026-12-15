import type { KeyboardEvent } from 'react'

/**
 * Finishing a form from the keyboard, the same in every form (see
 * spec/forms.json): in a field of more than one line Enter starts a new line,
 * so Ctrl+Enter (Cmd+Enter on a Mac) presses the form's main button instead.
 * Forms use <Form> (components/field/Form.tsx), or `submitOnShortcut` where
 * there is no <form>, never a key check of their own.
 */

/** Whether a keydown is the shortcut that finishes a form. An input method
 *  still composing keeps its keys; WebKit reports that as keyCode 229. */
export function isSubmitShortcut(event: KeyboardEvent): boolean {
  if (event.key !== 'Enter' || !(event.ctrlKey || event.metaKey)) return false
  if (event.shiftKey || event.altKey) return false
  return !event.nativeEvent.isComposing && event.keyCode !== 229
}

/** A keydown handler that runs `submit` on the shortcut, for editors without a
 *  <form>: pass nothing while their main button is disabled. */
export function submitOnShortcut(submit: (() => void) | undefined) {
  return (event: KeyboardEvent) => {
    if (!isSubmitShortcut(event)) return
    // Not typed as a line break, nor taken by an outer shortcut.
    event.preventDefault()
    event.stopPropagation()
    submit?.()
  }
}

/** On the shortcut, presses the main button of the form the keydown happened
 *  in, as a click would: not while it is disabled. That is its first submit
 *  button, the one the browser's own Enter picks, a <button> without a type
 *  included. */
export function submitFormOnShortcut(event: KeyboardEvent<HTMLFormElement>) {
  if (!isSubmitShortcut(event)) return
  event.preventDefault()
  event.stopPropagation()
  const form = event.currentTarget
  const button = Array.from(form.elements).find(
    (element): element is HTMLButtonElement | HTMLInputElement =>
      (element instanceof HTMLButtonElement || element instanceof HTMLInputElement) && element.type === 'submit',
  )
  if (!button || button.matches(':disabled')) return
  form.requestSubmit(button)
}
