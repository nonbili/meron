import { useEffect, useRef, useState } from 'react'
import { ChevronRight, ListPlus } from 'lucide-react'
import { errorMessage } from '../../lib/errors'
import { useTranslation } from '../../lib/i18n'
import { addTaskFromMessage, loadTaskLists, type TaskList } from '../../states/tasks'
import { showToast } from '../../states/ui'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { MenuItem } from '../menu/MenuItem'
import { flyoutClass, useFlyoutPosition } from '../threads/ThreadMoveCopyItems'
import { TaskOrReminderItems } from './TaskOrReminderItems'

const FLYOUT_WIDTH = 310
// Long enough to cross the gap to the flyout, whose edge the row doesn't touch.
const CLOSE_DELAY_MS = 200

/** A mail thread menu's one row for both tasks and reminders: its flyout has
 *  the lists to add the mail to, and times to be reminded of it. */
export function AddMailToTasksMenu({
  title,
  account,
  threadId,
  onAdded,
  itemClassName,
  iconSize = 13,
}: {
  title: string
  account: string
  threadId: string
  onAdded: () => void
  itemClassName?: string
  iconSize?: number
}) {
  const { t } = useTranslation()
  const [lists, setLists] = useState<TaskList[]>([])
  const [open, setOpen] = useState(false)
  const anchorRef = useRef<HTMLDivElement>(null)
  const position = useFlyoutPosition(open, anchorRef, FLYOUT_WIDTH)
  const closing = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  useEffect(() => {
    let active = true
    void loadTaskLists()
      .then((result) => {
        if (active) setLists(result.lists.filter((list) => !list.read_only))
      })
      .catch(() => {})
    return () => {
      active = false
      clearTimeout(closing.current)
    }
  }, [])

  function pick(listId: string) {
    onAdded()
    void addTaskFromMessage({ title, account, threadId, listId }).catch((error) => {
      showToast(errorMessage(error, t('tasks.addFromMessage')), 'error')
    })
  }

  return (
    <div
      ref={anchorRef}
      onMouseEnter={() => {
        clearTimeout(closing.current)
        setOpen(lists.length > 0)
      }}
      onMouseLeave={() => {
        closing.current = setTimeout(() => setOpen(false), CLOSE_DELAY_MS)
      }}
    >
      <MenuItem
        icon={<ListPlus size={iconSize} className="shrink-0 text-secondary" />}
        label={t('tasks.addOrRemind')}
        disabled={!lists.length}
        className={itemClassName}
        submenuOpen={open}
        trailing={<ChevronRight size={13} className="text-secondary" />}
        onClick={() => setOpen(true)}
      />
      {open && position && (
        <FloatingContextMenu
          x={position.x}
          y={position.y}
          dataAttribute="data-thread-context-menu"
          className={`${flyoutClass} w-[310px]`}
        >
          <TaskOrReminderItems mail={{ title, account, threadId }} lists={lists} onPick={pick} close={onAdded} />
        </FloatingContextMenu>
      )}
    </div>
  )
}
