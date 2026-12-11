export type SendPreset = { key: 'tomorrowMorning' | 'tomorrowAfternoon' | 'mondayMorning'; at: Date }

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
