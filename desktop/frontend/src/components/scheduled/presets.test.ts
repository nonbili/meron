import { expect, it } from 'bun:test'
import { reminderPresets, sendPresets } from './presets'

const shown = (now: Date) =>
  sendPresets(now).map(({ key, at }) => [key, at.getDate(), at.getHours()] as [string, number, number])

it('offers tomorrow morning and afternoon, and the coming Monday morning', () => {
  // Wednesday, December 9, 2026.
  expect(shown(new Date(2026, 11, 9, 15, 30))).toEqual([
    ['tomorrowMorning', 10, 8],
    ['tomorrowAfternoon', 10, 13],
    ['mondayMorning', 14, 8],
  ])
})

it('leaves out Monday when tomorrow is Monday, and looks a week ahead from a Monday', () => {
  // Sunday, December 13.
  expect(shown(new Date(2026, 11, 13, 20)).map(([key]) => key)).toEqual(['tomorrowMorning', 'tomorrowAfternoon'])
  // Monday, December 14.
  expect(shown(new Date(2026, 11, 14, 9)).at(-1)).toEqual(['mondayMorning', 21, 8])
})

it('crosses month and year ends', () => {
  // Thursday, December 31.
  expect(sendPresets(new Date(2026, 11, 31, 18))[0].at).toEqual(new Date(2027, 0, 1, 8))
})

it('reminds later today while today lasts, then tomorrow and on Monday', () => {
  // Wednesday, December 9.
  const presets = reminderPresets(new Date(2026, 11, 9, 15, 30))
  expect(presets.map(({ key }) => key)).toEqual(['laterToday', 'tomorrowMorning', 'mondayMorning'])
  expect(presets[0].at).toEqual(new Date(2026, 11, 9, 18))
  expect(reminderPresets(new Date(2026, 11, 9, 21, 5))[0].key).toBe('tomorrowMorning')
})
