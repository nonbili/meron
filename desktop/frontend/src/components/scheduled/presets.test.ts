import { expect, it } from 'bun:test'
import { sendPresets } from './presets'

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
