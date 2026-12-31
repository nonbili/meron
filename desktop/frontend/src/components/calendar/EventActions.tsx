import { Download, Mail, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { invoke } from '../../lib/bridge'
import { errorMessage } from '../../lib/errors'
import { useTranslation } from '../../lib/i18n'
import { askOccurrenceScope, calendar$, deleteEvent, openEventMail, type CalendarItem } from '../../states/calendar'
import { showToast } from '../../states/ui'
import { Button } from '../button/Button'
import { IconButton } from '../button/IconButton'

// What can be done with an event besides changing it: delete it, save it as a
// file, open the mail it came from. Shared by its details and its editor.
export function EventActions({
  item,
  readOnly,
  disabled = false,
}: {
  item: CalendarItem
  readOnly: boolean
  disabled?: boolean
}) {
  const { t } = useTranslation()
  const [exporting, setExporting] = useState(false)

  const remove = async () => {
    const scope = await askOccurrenceScope(item, 'delete')
    if (!scope) return
    calendar$.editor.set(null)
    await deleteEvent(item.id, scope === 'occurrence' ? item.occurrence : undefined)
  }

  const exportFile = async () => {
    setExporting(true)
    try {
      const result = await invoke<{ saved: boolean }>('calendar.exportIcs', { event_id: item.id })
      if (result.saved) showToast(t('calendar.file.exported', { defaultValue: 'Calendar file saved.' }), 'success')
    } catch (err) {
      showToast(
        errorMessage(err, t('calendar.file.failed', { defaultValue: 'Could not transfer calendar events.' })),
        'error',
      )
    } finally {
      setExporting(false)
    }
  }

  return (
    <>
      {!readOnly && (
        <IconButton
          icon={Trash2}
          label={item.source === 'invite' ? t('calendar.removeFromCalendar') : t('buttons.delete')}
          size="md"
          onClick={() => void remove()}
        />
      )}
      <IconButton
        icon={Download}
        label={
          item.recurring
            ? t('calendar.file.exportSeries', { defaultValue: 'Export series (.ics)' })
            : t('calendar.file.exportEvent', { defaultValue: 'Export event (.ics)' })
        }
        size="md"
        disabled={exporting || disabled}
        onClick={() => void exportFile()}
      />
      {item.thread_id && (
        <Button variant="ghost" size="sm" leftIcon={Mail} onClick={() => void openEventMail(item.thread_id)}>
          {t('calendar.openMail')}
        </Button>
      )}
    </>
  )
}
