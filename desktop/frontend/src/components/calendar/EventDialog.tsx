import type { EventEditor } from '../../states/calendar'
import { EventDetailsDialog } from './EventDetailsDialog'
import { EventEditorDialog } from './EventEditorDialog'

/** The calendar's dialog: an event's details, or its editor. */
export function EventDialog({ editor }: { editor: EventEditor }) {
  return editor.mode === 'view' ? <EventDetailsDialog item={editor.item} /> : <EventEditorDialog editor={editor} />
}
