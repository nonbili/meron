import { useId, useState } from 'react'
import { toDateInputValue } from '../../lib/date'
import { onMeronServer } from '../../lib/gateway'
import { useTranslation } from '../../lib/i18n'
import { Dialog } from '../dialog/Dialog'
import { DateInput } from '../field/DateInput'
import { TextInput } from '../field/Field'
import { TimeInput } from '../field/TimeInput'
import { useScheduledTranslation } from './labels'
import { Form } from '../field/Form'

const MINUTE = 60_000

function nextLocalSlot(now: number) {
  // Advance on the timeline, but match the half-hour slots in the local picker.
  // Rounding the timestamp to 30 minutes instead matches UTC slots.
  const slot = new Date(Math.ceil((now + 60 * MINUTE) / MINUTE) * MINUTE)
  while (slot.getMinutes() % 30 !== 0) slot.setTime(slot.getTime() + MINUTE)
  return slot
}

function timeInputValue(date: Date) {
  return `${date.getHours()}`.padStart(2, '0') + ':' + `${date.getMinutes()}`.padStart(2, '0')
}

/** A date and time input pair as a local moment, or null when either doesn't parse. */
function localMoment(date: string, time: string): Date | null {
  const [year, month, day] = date.split('-').map(Number)
  const match = /^(\d{1,2}):(\d{2})$/.exec(time)
  if (!year || !month || !day || !match) return null
  const [hour, minute] = [Number(match[1]), Number(match[2])]
  if (hour > 23 || minute > 59) return null
  const moment = new Date(year, month - 1, day, hour, minute)
  // Reject dates the calendar rolled over (Feb 30) and times a DST gap skipped.
  if (moment.getDate() !== day || moment.getHours() !== hour) return null
  return moment
}

/** Asks for a time to send mail at or, with a `heading` of its own, for
 *  something else. */
export function SendTimeDialog({
  sendAt,
  heading: purpose,
  onClose,
  onConfirm,
}: {
  sendAt?: number
  heading?: string
  onClose: () => void
  onConfirm: (time: number) => void
}) {
  const { t } = useTranslation()
  const scheduled = useScheduledTranslation()
  const heading = useId()
  // A still-future time to change, or else the first half-hour slot an hour or more away.
  const [initial] = useState(() =>
    sendAt !== undefined && sendAt * 1000 > Date.now() ? new Date(sendAt * 1000) : nextLocalSlot(Date.now()),
  )
  const [date, setDate] = useState(() => toDateInputValue(Math.floor(initial.getTime() / 1000)))
  const [time, setTime] = useState(() => timeInputValue(initial))
  const [invalid, setInvalid] = useState(false)
  const timeZone = Intl.DateTimeFormat().resolvedOptions().timeZone
  const title = purpose ?? scheduled(sendAt === undefined ? 'sendLater' : 'reschedule')

  return (
    <Dialog aria-labelledby={heading} onClose={onClose} className="w-96 max-w-[calc(100%-2rem)] p-5">
      <Form
        onSubmit={(event) => {
          event.preventDefault()
          const local = localMoment(date, time)
          if (!local || !(local.getTime() > Date.now())) {
            setInvalid(true)
            return
          }
          onConfirm(Math.floor(local.getTime() / 1000))
        }}
        className="stack-y-4"
      >
        <h2 id={heading} className="text-lg font-semibold">
          {title}
        </h2>
        <div className="stack-y-1">
          <div className="grid grid-cols-[1fr_auto] gap-2">
            <DateInput
              required
              aria-label={scheduled('date')}
              value={date}
              min={toDateInputValue(Math.floor(Date.now() / 1000))}
              onChange={(value) => {
                setDate(value)
                setInvalid(false)
              }}
            />
            <TimeInput
              required
              aria-label={scheduled('time')}
              value={time}
              onChange={(value) => {
                setTime(value)
                setInvalid(false)
              }}
            />
          </div>
          <p className="text-xs text-secondary">{timeZone}</p>
        </div>
        {invalid && (
          <p role="alert" className="text-sm text-rose-500">
            {scheduled('invalidTime')}
          </p>
        )}
        {/* A Meron server sends it on time, with this app closed too. */}
        {!purpose && !onMeronServer() && <p className="text-sm text-secondary">{scheduled('timing')}</p>}
        <div className="flex justify-end gap-2">
          <button type="button" className="rounded-lg px-3 py-2 text-sm hover:bg-hover" onClick={onClose}>
            {t('buttons.cancel')}
          </button>
          <button type="submit" className="rounded-lg bg-accent px-3 py-2 text-sm font-semibold text-accent-label">
            {title}
          </button>
        </div>
      </Form>
    </Dialog>
  )
}
