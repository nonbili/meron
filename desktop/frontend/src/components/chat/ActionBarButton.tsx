import type { ComponentProps } from 'react'

/** A named button of the bar at the bottom of a conversation or reader tab. Its
 *  children are the icon. */
export function ActionBarButton({
  label,
  danger = false,
  active = false,
  children,
  ...rest
}: ComponentProps<'button'> & {
  label: string
  danger?: boolean
  /** Its menu is open. */
  active?: boolean
}) {
  return (
    <button
      type="button"
      className={`flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-semibold cursor-pointer hover:bg-hover disabled:cursor-default disabled:opacity-40 disabled:hover:bg-transparent ${
        danger ? 'text-red-500' : active ? 'bg-active text-primary' : 'text-secondary hover:text-primary'
      }`}
      {...rest}
    >
      {children}
      {label}
    </button>
  )
}
