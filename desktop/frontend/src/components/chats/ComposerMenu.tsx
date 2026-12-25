import {
  Bold,
  Code,
  EyeOff,
  Italic,
  Link,
  Paperclip,
  Plus,
  Strikethrough,
  TextQuote,
  type LucideIcon,
} from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from '../../lib/i18n'
import { isMac } from '../../lib/shortcuts'
import { IconButton } from '../button/IconButton'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { MenuItem } from '../menu/MenuItem'
import { byKeyboard, useMenuKeys } from '../menu/useMenuKeys'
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

/** The + of the composer: attach files, or give what is selected a look. */
export function ComposerMenu({
  formats,
  blocks,
  disabled,
  onAttach,
  onPick,
}: {
  /** Whether the text can have looks. */
  formats: boolean
  /** Whether there are links and quotes here. */
  blocks: boolean
  disabled: boolean
  /** Missing where files can't be sent. */
  onAttach?: () => void
  onPick: (look: Look) => void
}) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const [at, setAt] = useState<{ x: number; y: number; keyboard: boolean } | null>(null)
  const { trigger, items, onKeyDown, giveBack } = useMenuKeys(at)
  const close = () => {
    giveBack()
    setAt(null)
  }
  if (!formats && !onAttach) return null
  const looks = formats ? LOOKS.filter(([look]) => blocks || (look !== 'link' && look !== 'quote')) : []
  return (
    <>
      <IconButton
        ref={trigger}
        icon={Plus}
        iconSize={18}
        label={t('chat.moreActions')}
        aria-haspopup="menu"
        aria-expanded={!!at}
        disabled={disabled}
        onClick={(event) => {
          const box = event.currentTarget.getBoundingClientRect()
          setAt({ x: box.left, y: box.top - 4, keyboard: byKeyboard(event) })
        }}
      />
      {at && (
        <FloatingContextMenu
          x={at.x}
          y={at.y}
          placement="up"
          onClose={close}
          overlay
          className="fixed z-50 min-w-44 shadow-xl"
        >
          <div ref={items} onKeyDown={onKeyDown}>
            {onAttach && (
              <MenuItem
                icon={<Paperclip size={13} className="text-secondary" />}
                label={label('attach')}
                onClick={() => {
                  close()
                  onAttach()
                }}
              />
            )}
            {onAttach && formats && <div className="my-1 border-b border-border/40" />}
            {looks.map(([look, Icon, key]) => (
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
                  close()
                  onPick(look)
                }}
              />
            ))}
          </div>
        </FloatingContextMenu>
      )}
    </>
  )
}
