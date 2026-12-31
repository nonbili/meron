import { act, cleanup, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, it } from 'bun:test'
import { hydrateSettings, settings$ } from '../states/settings'
import { formatEventRange } from './date'
import { clockOptions, dateLocale, formatDateTime, parseTime, setSystemHour24 } from './dateLocale'
import i18n, { supportedI18nLanguages, useTranslation } from './i18n'

const evening = new Date(2026, 5, 10, 22, 5, 9)
// Some versions of ICU put a narrow space before PM.
const plain = (text: string) => text.replace(/\s/g, ' ')
const shown = () => plain(evening.toLocaleTimeString('en-US', clockOptions()))

afterEach(() => {
  cleanup()
  hydrateSettings({ time_format: 'system' })
  setSystemHour24(null)
})

describe('the clock', () => {
  it("is the desktop's, unless one is chosen", () => {
    setSystemHour24(true)
    expect(shown()).toBe('22:05')
    setSystemHour24(false)
    expect(shown()).toBe('10:05 PM')
    hydrateSettings({ time_format: '24' })
    expect(shown()).toBe('22:05')
    setSystemHour24(true)
    hydrateSettings({ time_format: '12' })
    expect(shown()).toBe('10:05 PM')
  })

  it('leaves the choice alone for a value it does not know', () => {
    hydrateSettings({ time_format: '24' })
    hydrateSettings({ time_format: 'swatch' })
    expect(settings$.timeFormat.peek()).toBe('24')
  })

  it('writes midnight as 00:00 on 24 hours', () => {
    hydrateSettings({ time_format: '24' })
    expect(new Date(2026, 5, 10).toLocaleTimeString('en-US', clockOptions())).toBe('00:00')
  })

  it('reaches ranges and full timestamps', () => {
    const at = evening.getTime() / 1000
    hydrateSettings({ time_format: '24' })
    expect(formatEventRange(at, at + 3600, false)).toContain('22:05')
    expect(formatDateTime(evening)).toContain('22:05:09')
    hydrateSettings({ time_format: '12' })
    expect(formatEventRange(at, at + 3600, false)).toContain('10:05')
    expect(plain(formatDateTime(evening))).toContain('10:05:09 PM')
  })

  it('changes the times on screen', () => {
    hydrateSettings({ time_format: '12' })
    const Time = () => {
      useTranslation()
      return <p>{shown()}</p>
    }
    render(<Time />)
    expect(screen.getByText('10:05 PM')).toBeTruthy()
    act(() => settings$.timeFormat.set('24'))
    expect(screen.getByText('22:05')).toBeTruthy()
    act(() => {
      settings$.timeFormat.set('system')
      setSystemHour24(false)
    })
    expect(screen.getByText('10:05 PM')).toBeTruthy()
  })
})

describe('parseTime', () => {
  it('reads either clock, and nothing half typed', () => {
    for (const [typed, time] of Object.entries({
      '14:05': '14:05',
      '9:05': '09:05',
      '14.05': '14:05',
      '1405': '14:05',
      '0:30': '00:30',
      '2:05 pm': '14:05',
      '2:05 P.M.': '14:05',
      '2:05\u202fPM': '14:05',
      '2pm': '14:00',
      '12:00 am': '00:00',
      '12 pm': '12:00',
      '': '',
      '1': '',
      '14': '',
      '14:': '',
      '14:0': '',
      '140': '',
      '24:00': '',
      '12:60': '',
      '14:05 pm': '',
      '0:30 am': '00:30',
      '2:05 x': '',
      '12:30:15': '',
      noon: '',
    })) {
      expect([typed, parseTime(typed)]).toEqual([typed, time])
    }
  })

  it('reads back what the regions of those languages write', () => {
    const regions =
      'ar-AE ar-EG ar-MA ar-SA de-AT de-CH el-CY en-AU en-CA en-GB en-IE en-IN en-ZA es-AR es-CO es-MX es-US ' +
      'fr-BE fr-CA fr-CH it-CH nl-BE pt-AO pt-PT ru-KZ sv-FI tr-CY zh-HK zh-MO zh-SG zh-TW'
    for (const region of regions.split(' ')) {
      for (const clock of ['12', '24']) {
        hydrateSettings({ time_format: clock })
        for (const hour of [0, 1, 5, 9, 12, 13, 18, 23]) {
          const text = new Date(2000, 0, 1, hour, 7).toLocaleTimeString(region, clockOptions())
          expect([region, text, parseTime(text, region)]).toEqual([region, text, `${`${hour}`.padStart(2, '0')}:07`])
        }
      }
    }
    expect(parseTime('2 h 30 p.m.', 'fr-CA')).toBe('14:30')
    expect(parseTime('14 h 30', 'fr-CA')).toBe('14:30')
  })

  it('reads a 24-hour time with the word some languages end it with', () => {
    expect(parseTime('14:05 น.', 'th')).toBe('14:05')
    expect(parseTime('02:05น.', 'th-TH')).toBe('02:05')
    expect(parseTime('14 น.', 'th')).toBe('')
    expect(parseTime('14:05 น.', 'en-US')).toBe('')
  })

  it('reads back what every language writes', async () => {
    try {
      for (const language of supportedI18nLanguages) {
        await i18n.changeLanguage(language)
        for (const clock of ['12', '24']) {
          hydrateSettings({ time_format: clock })
          for (const hour of [0, 1, 5, 9, 12, 13, 18, 23]) {
            const text = new Date(2000, 0, 1, hour, 7).toLocaleTimeString(dateLocale(), clockOptions())
            expect([language, text, parseTime(text)]).toEqual([language, text, `${`${hour}`.padStart(2, '0')}:07`])
          }
        }
      }
    } finally {
      await i18n.changeLanguage('en')
    }
  })
})
