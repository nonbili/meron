import { CalendarClock } from 'lucide-react'
import { MenuItem } from '../menu/MenuItem'
import { useScheduledTranslation } from './labels'
import { sendPresets } from './presets'

/** The send-later rows of a menu: the preset times, and picking one's own
 *  (`onChoose` without a time). */
export function SendLaterItems({ onChoose }: { onChoose: (time?: number) => void }) {
  const scheduled = useScheduledTranslation()
  const format = new Intl.DateTimeFormat(undefined, {
    weekday: 'short',
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
  })
  return (
    <>
      <div className="px-2.5 pt-1.5 pb-1 text-[0.6875rem] font-semibold text-secondary">{scheduled('sendLater')}</div>
      {sendPresets().map((preset) => (
        <MenuItem
          key={preset.key}
          label={scheduled(preset.key)}
          trailing={<span className="shrink-0 text-secondary">{format.format(preset.at)}</span>}
          onClick={() => onChoose(Math.floor(preset.at.getTime() / 1000))}
        />
      ))}
      <MenuItem icon={<CalendarClock size={14} />} label={scheduled('pickTime')} onClick={() => onChoose()} />
    </>
  )
}
