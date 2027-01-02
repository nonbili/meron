import { useEffect, useRef, useState, type MouseEvent } from 'react'
import { TaskOrReminderItems } from './TaskOrReminderItems'
import { Check, ListChecks, ListPlus } from 'lucide-react'
import { errorMessage } from '../../lib/errors'
import { useTranslation } from '../../lib/i18n'
import {
  addTaskFromMessage,
  loadTaskLists,
  setThreadTaskDone,
  tasks$,
  threadToggleTask,
  updateTask,
  type Task,
  type TaskList,
} from '../../states/tasks'
import { showToast, ui$ } from '../../states/ui'
import { IconButton } from '../button/IconButton'
import { ActionBarButton } from '../chat/ActionBarButton'
import { useConversationView } from '../chat/conversationView'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'

/** How long the tick stays lit after a press completes the thread's task. */
export const TASK_DONE_FLASH_MS = 1000

// The conversation header's twin of AddMailToTasksMenu, and a toggle once the
// thread is filed: lit while the thread has an open task, a press completes it
// (a tick lights up briefly) and the next one opens that same task again rather
// than filing a copy. A thread not filed yet goes straight into the selected
// list. A right-click, or the notice's Remind me, asks instead: which list, or
// when to be reminded. Lists are read on press rather than on mount, so one made
// in the panel meanwhile counts.
export function AddToTasksButton({
  title,
  account,
  threadId,
  labelled = false,
}: {
  title: string
  account: string
  threadId: string
  /** A button of the bar at the bottom of a conversation: named, and with its
   *  menu above it. */
  labelled?: boolean
}) {
  const { t } = useTranslation()
  const [menu, setMenu] = useState<{ x: number; y: number; lists: TaskList[]; task: Task | null } | null>(null)
  const [task, setTask] = useState<Task | null>(null)
  const [flash, setFlash] = useState(false)
  // A press spans two awaits before anything is filed: a second press meanwhile
  // is dropped, and one that outlives its thread being on screen files nothing.
  const busy = useRef<Promise<void> | null>(null)
  const buttonRef = useRef<HTMLButtonElement>(null)
  const shownThread = useRef(threadId)
  shownThread.current = threadId
  // A conversation behind another tab stays mounted, but its menu must not open
  // over the one on screen.
  const { active } = useConversationView()
  const visible = useRef(active)
  visible.current = active
  // Reads can overlap (a press and a tasks.changed): only the latest paints.
  const reads = useRef(0)

  /** The thread's task, null for none, undefined when the read failed. */
  async function readTask() {
    const read = ++reads.current
    const found = await threadToggleTask(threadId).catch(() => undefined)
    if (found !== undefined && read === reads.current && shownThread.current === threadId) setTask(found)
    return found
  }

  useEffect(() => {
    shownThread.current = threadId
    return () => {
      shownThread.current = ''
    }
  }, [threadId])

  useEffect(() => {
    setMenu(null)
    setTask(null)
    setFlash(false)
    void readTask()
    // Ticked off or deleted in the panel, or synced from elsewhere.
    const stop = (window as any).runtime?.EventsOn?.('tasks.changed', () => void readTask())
    return () => stop?.()
  }, [threadId])

  useEffect(() => {
    if (!active) setMenu(null)
  }, [active])

  useEffect(() => {
    if (!flash) return
    const timer = setTimeout(() => setFlash(false), TASK_DONE_FLASH_MS)
    return () => clearTimeout(timer)
  }, [flash])

  async function add(listId: string) {
    setMenu(null)
    try {
      await addTaskFromMessage({ title, account, threadId, listId, checked: true, onRemind: () => void remind() })
      await readTask()
    } catch (error) {
      showToast(errorMessage(error, t('tasks.addFromMessage')), 'error')
    }
  }

  /** The notice's Remind me: the button's menu, or only the time to pick once
   *  its conversation is no longer on screen. */
  async function remind() {
    // The notice is up before the press that filed the thread is through.
    await busy.current
    if (visible.current && shownThread.current === threadId) void openMenu()
    else tasks$.reminderFor.set({ title, account, threadId })
  }

  async function move(task: Task, listId: string) {
    setMenu(null)
    if (listId === task.list_id) return
    try {
      await updateTask(task.id, { listId })
      await readTask()
    } catch (error) {
      showToast(errorMessage(error, t('tasks.moveToList')), 'error')
    }
  }

  // Complete the open task, or open again the one finished last. A task in a
  // list this device can't change is only pointed out while open, and a
  // finished one there leaves the press to file a new task.
  async function toggle(current: Task, lists: TaskList[]): Promise<boolean> {
    const readOnly = lists.find((list) => list.id === current.list_id)?.read_only
    if (readOnly && !current.done) {
      showToast(t('tasks.alreadyInTasks'))
      return true
    }
    if (readOnly) return false
    const done = !current.done
    try {
      await setThreadTaskDone(current.id, done)
    } catch (error) {
      showToast(errorMessage(error, t('tasks.addFromMessage')), 'error')
      return true
    }
    if (shownThread.current !== threadId) return true
    setFlash(done)
    // Re-read rather than assume: the thread may have another open task.
    await readTask()
    return true
  }

  /** Run a press on the thread's task and the lists, both read afresh. */
  type Press = (current: Task | null, lists: TaskList[], defaultListId: string) => unknown
  async function withTask(run: Press) {
    if (busy.current) return
    busy.current = runPress(run).finally(() => {
      busy.current = null
    })
    await busy.current
  }

  async function runPress(run: Press) {
    const result = await loadTaskLists().catch(() => ({ lists: [] as TaskList[], defaultListId: '' }))
    // Read afresh rather than trust what is lit: the panel may have just
    // changed it, and a thread already filed isn't filed again. Read last, so a
    // reminder set meanwhile, which is a task too, counts.
    const current = await readTask()
    // Not knowing whether the thread has a task, filing one could copy it.
    if (current === undefined || shownThread.current !== threadId) return
    await run(current, result.lists, result.defaultListId)
  }

  const press = () =>
    withTask(async (current, lists, defaultListId) => {
      if (current && (await toggle(current, lists))) return
      if (shownThread.current !== threadId) return
      const writable = lists.filter((list) => !list.read_only)
      const selected = ui$.activeTaskList.peek()
      const target =
        writable.find((list) => list.id === selected) ??
        writable.find((list) => list.id === defaultListId) ??
        writable[0]
      if (target) await add(target.id)
    })

  const openMenu = () =>
    withTask((current, lists) => {
      const rect = buttonRef.current?.getBoundingClientRect()
      const writable = lists.filter((list) => !list.read_only)
      if (!visible.current || !rect || !writable.length) return
      const task = current && !current.done ? current : null
      // Only a task kept on this device can change lists, and only to another
      // one kept here.
      const local = writable.filter((list) => !list.provider)
      const movable = local.length > 1 && local.some((list) => list.id === task?.list_id)
      setMenu({
        x: labelled ? rect.left : rect.right - 310,
        y: labelled ? rect.top - 8 : rect.bottom + 8,
        lists: !task ? writable : movable ? local : [],
        task,
      })
    })

  const open = !!task && !task.done
  const iconSize = labelled ? 15 : 16
  const Button = labelled ? ActionBarButton : IconButton
  return (
    <>
      <Button
        ref={buttonRef}
        label={open ? t('tasks.completeThreadTask') : t('tasks.addFromMessage')}
        active={!!menu}
        aria-pressed={open}
        aria-haspopup="menu"
        onClick={() => void press()}
        onContextMenu={(event: MouseEvent) => {
          event.preventDefault()
          // The conversation around it opens a menu of its own on right-click.
          event.stopPropagation()
          void openMenu()
        }}
      >
        {flash ? (
          <Check size={iconSize} className="text-emerald-500" data-testid="task-done-flash" />
        ) : open ? (
          <ListChecks size={iconSize} className="text-accent" />
        ) : (
          <ListPlus size={iconSize} />
        )}
      </Button>
      {menu && (
        <FloatingContextMenu
          x={menu.x}
          y={menu.y}
          placement={labelled ? 'up' : 'down'}
          onClose={() => setMenu(null)}
          overlay
          overlayClassName="fixed inset-0 z-[60]"
          className="fixed z-[61] max-h-[calc(100vh-1rem)] w-[310px] overflow-y-auto shadow-xl"
          onContextMenu={(event) => {
            event.preventDefault()
            event.stopPropagation()
          }}
        >
          <TaskOrReminderItems
            mail={{ title, account, threadId }}
            lists={menu.lists}
            filedIn={menu.task?.list_id}
            onPick={(id) => void (menu.task ? move(menu.task, id) : add(id))}
            close={() => setMenu(null)}
            onReminded={() => void readTask()}
          />
        </FloatingContextMenu>
      )}
    </>
  )
}
