export type SendPreset = { key: 'laterToday' | 'tomorrowMorning' | 'tomorrowAfternoon' | 'mondayMorning'; at: Date }

function at(base: Date, days: number, hour: number) {
  return new Date(base.getFullYear(), base.getMonth(), base.getDate() + days, hour, 0, 0, 0)
}

/**
 * The quick send-later times offered under Send: tomorrow morning and
 * afternoon, and Monday morning unless tomorrow already is Monday.
 */
export function sendPresets(now = new Date()): SendPreset[] {
  const presets: SendPreset[] = [
    { key: 'tomorrowMorning', at: at(now, 1, 8) },
    { key: 'tomorrowAfternoon', at: at(now, 1, 13) },
  ]
  // Days until the coming Monday: a week on from a Monday itself.
  const toMonday = (8 - now.getDay()) % 7 || 7
  if (toMonday !== 1) presets.push({ key: 'mondayMorning', at: at(now, toMonday, 8) })
  return presets
}

/**
 * The quick times offered to be reminded of mail at: a few hours from now, on
 * the hour, while that is still today, then tomorrow morning and the coming
 * Monday.
 */
export function reminderPresets(now = new Date()): SendPreset[] {
  const later = new Date(now.getFullYear(), now.getMonth(), now.getDate(), now.getHours() + 3)
  const today = later.getDate() === now.getDate()
  return [
    ...(today ? [{ key: 'laterToday' as const, at: later }] : []),
    ...sendPresets(now).filter((preset) => preset.key !== 'tomorrowAfternoon'),
  ]
}
