import { CalendarClock } from 'lucide-react'
import { clockOptions, dateLocale } from '../../lib/dateLocale'
import { MenuItem } from '../menu/MenuItem'
import { useScheduledTranslation } from './labels'
import { sendPresets, type SendPreset } from './presets'

/** A menu's rows for choosing a time: the presets, and picking one's own
 *  (`onChoose` without a time). */
export function TimePresetItems({
  heading,
  presets,
  onChoose,
}: {
  heading: string
  presets: SendPreset[]
  onChoose: (time?: number) => void
}) {
  const scheduled = useScheduledTranslation()
  const format = new Intl.DateTimeFormat(dateLocale(), {
    weekday: 'short',
    month: 'short',
    day: 'numeric',
    ...clockOptions(),
  })
  return (
    <>
      <div className="px-2.5 pt-1.5 pb-1 text-[0.6875rem] font-semibold text-secondary">{heading}</div>
      {presets.map((preset) => (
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

/** The send-later rows of a menu. */
export function SendLaterItems({ onChoose }: { onChoose: (time?: number) => void }) {
  const scheduled = useScheduledTranslation()
  return <TimePresetItems heading={scheduled('sendLater')} presets={sendPresets()} onChoose={onChoose} />
}
