import { describe, expect, it } from 'bun:test'
import { parseQuietHours } from './quietHours'

describe('parseQuietHours', () => {
  it('reads stored ranges, enabled or not', () => {
    expect(
      parseQuietHours([
        { enabled: true, start: '22:00', end: '07:30' },
        { enabled: false, start: '12:00', end: '13:00' },
      ]),
    ).toEqual([
      { enabled: true, start: '22:00', end: '07:30' },
      { enabled: false, start: '12:00', end: '13:00' },
    ])
  })

  it('drops malformed ranges and rejects non-lists', () => {
    expect(
      parseQuietHours([
        { enabled: true, start: '24:00', end: '07:00' },
        { enabled: true, start: '7:00', end: '08:00' },
        { start: '22:00', end: '07:00' },
        null,
        { enabled: true, start: '09:00', end: '10:00' },
      ]),
    ).toEqual([{ enabled: true, start: '09:00', end: '10:00' }])
    expect(parseQuietHours(null)).toBeNull()
    expect(parseQuietHours({ enabled: true, start: '22:00', end: '07:00' })).toBeNull()
  })
})
