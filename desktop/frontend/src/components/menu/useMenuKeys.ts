import { useEffect, useRef, type KeyboardEvent } from 'react'

/** Whether a click was made with the keyboard: those count no presses. */
export const byKeyboard = (event: { detail: number }) => event.detail === 0

/** Keyboard use of a menu that a button opens. Opened from the keyboard, the
 *  menu takes the focus; opened with the mouse while typing, the text keeps it.
 *  `menu` is what is shown, or null; put `items` and `onKeyDown` around its rows. */
export function useMenuKeys(menu: { keyboard: boolean } | null) {
  const trigger = useRef<HTMLButtonElement>(null)
  const items = useRef<HTMLDivElement>(null)
  const buttons = () => [...(items.current?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? [])]

  useEffect(() => {
    if (menu?.keyboard) buttons()[0]?.focus()
  }, [menu])

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
    event.preventDefault()
    const all = buttons()
    const index = all.indexOf(document.activeElement as HTMLButtonElement)
    all[(index + (event.key === 'ArrowDown' ? 1 : -1) + all.length) % all.length]?.focus()
  }

  /** Call before closing: the button gets the focus back from the menu. */
  const giveBack = () => {
    if (items.current?.contains(document.activeElement)) trigger.current?.focus()
  }
  return { trigger, items, onKeyDown, giveBack }
}
