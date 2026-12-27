import { useValue } from '@legendapp/state/react'
import { errorMessage } from '../../lib/errors'
import { useTranslation } from '../../lib/i18n'
import { remindOfMail, tasks$, type MailToRemind, type TaskList } from '../../states/tasks'
import { showToast, ui$ } from '../../states/ui'
import { TimePresetItems } from '../scheduled/SendLaterItems'
import { reminderPresets } from '../scheduled/presets'
import { SendTimeDialog } from '../scheduled/SendTimeDialog'
import { TaskListMenuItems } from './TaskListMenuItems'

/** What mail's Tasks menu offers: the lists to add it to, or to move its task
 *  in `filedIn` to, and times to be reminded of it at. */
export function TaskOrReminderItems({
  mail,
  lists,
  filedIn,
  onPick,
  close,
  onReminded,
}: {
  mail: MailToRemind
  lists: TaskList[]
  filedIn?: string
  onPick: (listId: string) => void
  close: () => void
  onReminded?: () => void
}) {
  const { t } = useTranslation()
  const selected = useValue(ui$.activeTaskList)
  return (
    <>
      {lists.length > 0 && (
        <>
          <div className="px-2.5 pt-1.5 pb-1 text-[0.6875rem] font-semibold text-secondary">
            {t(filedIn ? 'tasks.moveToList' : 'tasks.addFromMessage')}
          </div>
          <TaskListMenuItems lists={lists} selected={filedIn ?? selected} onPick={onPick} />
          <div className="my-1 border-t border-border" />
        </>
      )}
      <TimePresetItems
        heading={t('tasks.remindMe')}
        presets={reminderPresets()}
        onChoose={(time) => {
          close()
          // The dialog is the window's, as the menu is gone by then.
          if (time === undefined) tasks$.reminderFor.set(mail)
          else void remind(mail, time, t('tasks.remindMe')).then(onReminded)
        }}
      />
    </>
  )
}

function remind(mail: MailToRemind, time: number, fallback: string) {
  return remindOfMail(mail, time).catch((error) => showToast(errorMessage(error, fallback), 'error'))
}

/** Picks the time of a reminder of mail, once a menu asked for one. */
export function ReminderTimeDialog() {
  const { t } = useTranslation()
  const mail = useValue(tasks$.reminderFor)
  if (!mail) return null
  const close = () => tasks$.reminderFor.set(null)
  return (
    <SendTimeDialog
      heading={t('tasks.remindMe')}
      onClose={close}
      onConfirm={(time) => {
        close()
        void remind(mail, time, t('tasks.remindMe'))
      }}
    />
  )
}
