import { Bold, Code, EyeOff, Italic, Link, Strikethrough, TextQuote, Type, type LucideIcon } from 'lucide-react'
import { useState } from 'react'
import { isMac } from '../../lib/shortcuts'
import { IconButton } from '../button/IconButton'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { MenuItem } from '../menu/MenuItem'
import type { Look } from './compose'
import { useChatLabels } from './labels'

const LOOKS: [Look, LucideIcon, string?][] = [
  ['bold', Bold, 'B'],
  ['italic', Italic, 'I'],
  ['strikethrough', Strikethrough, '⇧X'],
  ['code', Code],
  ['spoiler', EyeOff],
  ['link', Link],
  ['quote', TextQuote],
]

/** Gives what is selected a look. */
export function FormatMenu({
  blocks,
  disabled,
  onPick,
}: {
  /** Whether there are links and quotes here. */
  blocks: boolean
  disabled: boolean
  onPick: (look: Look) => void
}) {
  const label = useChatLabels()
  const [at, setAt] = useState<{ x: number; y: number } | null>(null)
  return (
    <>
      <IconButton
        icon={Type}
        label={label('format')}
        disabled={disabled}
        onClick={(event) => {
          const box = event.currentTarget.getBoundingClientRect()
          setAt({ x: box.left, y: box.top - 4 })
        }}
      />
      {at && (
        <FloatingContextMenu
          {...at}
          placement="up"
          onClose={() => setAt(null)}
          overlay
          className="fixed z-50 min-w-44 shadow-xl"
        >
          {LOOKS.filter(([look]) => blocks || (look !== 'link' && look !== 'quote')).map(([look, Icon, key]) => (
            <MenuItem
              key={look}
              icon={<Icon size={13} className="text-secondary" />}
              label={label(`look_${look}`)}
              trailing={
                key && (
                  <span className="text-[0.625rem] text-secondary">
                    {isMac ? '⌘' : 'Ctrl+'}
                    {isMac ? key : key.replace('⇧', 'Shift+')}
                  </span>
                )
              }
              onClick={() => {
                setAt(null)
                onPick(look)
              }}
            />
          ))}
        </FloatingContextMenu>
      )}
    </>
  )
}
