import { useEffect, useState } from 'react'
import { CalendarClock, ChevronRight, Maximize2, Paperclip, Plus } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { openReplyInFullEditor } from '../../states/compose'
import { canSendLater } from '../../states/scheduled'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { MenuItem } from '../menu/MenuItem'
import { byKeyboard, useMenuKeys } from '../menu/useMenuKeys'
import { useScheduledTranslation } from '../scheduled/labels'
import { SendLaterItems } from '../scheduled/SendLaterItems'
import { SendTimeDialog } from '../scheduled/SendTimeDialog'
import { useConversationView } from './conversationView'

const MENU_GAP_PX = 6

/** The quick reply's + menu: attach files, send later, open the full editor. */
export function QuickReplyActions({
  canSend,
  onAttach,
  onSchedule,
}: {
  canSend: boolean
  onAttach: () => void
  onSchedule: (time: number) => void
}) {
  const { t } = useTranslation()
  const scheduled = useScheduledTranslation()
  const { active, scope } = useConversationView()
  // `later`: the menu shows the times to send at in place of the actions.
  const [menu, setMenu] = useState<{
    x: number
    y: number
    later: boolean
    keyboard: boolean
  } | null>(null)
  const { trigger, items, onKeyDown, giveBack } = useMenuKeys(menu)
  const [pickingTime, setPickingTime] = useState(false)
  useEffect(() => {
    setMenu(null)
    setPickingTime(false)
  }, [active, scope])

  const close = () => {
    giveBack()
    setMenu(null)
  }

  return (
    <>
      <button
        ref={trigger}
        type="button"
        onClick={(event) => {
          const rect = event.currentTarget.getBoundingClientRect()
          setMenu({
            x: rect.left,
            y: rect.top - MENU_GAP_PX,
            later: false,
            keyboard: byKeyboard(event),
          })
        }}
        className="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl text-secondary hover:bg-active hover:text-primary transition-colors cursor-pointer"
        title={t('chat.moreActions')}
        aria-label={t('chat.moreActions')}
        aria-haspopup="menu"
        aria-expanded={!!menu}
      >
        <Plus size={17} />
      </button>

      {active && menu && (
        <FloatingContextMenu
          x={menu.x}
          y={menu.y}
          placement="up"
          overlay
          onClose={close}
          className="fixed z-50 min-w-56 shadow-xl"
          onClick={(event) => event.stopPropagation()}
          onContextMenu={(event) => event.preventDefault()}
        >
          <div ref={items} onKeyDown={onKeyDown}>
            {menu.later ? (
              <SendLaterItems
                onChoose={(time) => {
                  close()
                  if (time === undefined) setPickingTime(true)
                  else onSchedule(time)
                }}
              />
            ) : (
              <>
                <MenuItem
                  icon={<Paperclip size={14} />}
                  label={t('composer.actions.attachFiles')}
                  onClick={() => {
                    close()
                    onAttach()
                  }}
                />
                {/* Not on a Meron server that works for nobody in the background: it would never go. */}
                {canSendLater() && (
                  <MenuItem
                    icon={<CalendarClock size={14} />}
                    label={scheduled('sendLater')}
                    trailing={<ChevronRight size={14} className="shrink-0 text-secondary rtl:rotate-180" />}
                    disabled={!canSend}
                    className="disabled:pointer-events-none disabled:opacity-50"
                    onClick={() => setMenu({ ...menu, later: true })}
                  />
                )}
                <MenuItem
                  icon={<Maximize2 size={14} />}
                  label={t('composer.actions.openFullEditor')}
                  onClick={() => {
                    close()
                    openReplyInFullEditor()
                  }}
                />
              </>
            )}
          </div>
        </FloatingContextMenu>
      )}
      {active && pickingTime && (
        <SendTimeDialog
          onClose={() => setPickingTime(false)}
          onConfirm={(time) => {
            setPickingTime(false)
            onSchedule(time)
          }}
        />
      )}
    </>
  )
}
