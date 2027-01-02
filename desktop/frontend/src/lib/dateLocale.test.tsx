import { act, cleanup, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, it } from 'bun:test'
import { hydrateSettings, settings$ } from '../states/settings'
import { formatQuotedTimestamp } from '../components/chat/messageHelpers'
import { formatDueDate, formatEventRange } from './date'
import {
  clockOptions,
  dateLocale,
  formatDate,
  formatDateTime,
  isLocaleCalendar,
  parseDate,
  parseTime,
  setSystemDates,
  setSystemHour24,
  weekStartDay,
} from './dateLocale'
import i18n, { supportedI18nLanguages, useTranslation } from './i18n'

const evening = new Date(2026, 5, 10, 22, 5, 9)
// Some versions of ICU put a narrow space before PM.
const plain = (text: string) => text.replace(/\s/g, ' ')
const shown = () => plain(evening.toLocaleTimeString('en-US', clockOptions()))

afterEach(() => {
  cleanup()
  hydrateSettings({ time_format: 'system', date_format: 'system', first_day_of_week: 'system' })
  setSystemHour24(null)
  setSystemDates(null, null)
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

describe('the date format', () => {
  const words = { weekday: 'short', month: 'short', day: 'numeric', year: 'numeric' } as const

  it('writes days in numbers, with what else was asked for', () => {
    hydrateSettings({ date_format: 'dmy', time_format: '24' })
    expect(formatDate(evening, words)).toBe('Wed, 10/06/2026')
    expect(formatDate(evening, { month: 'short', day: 'numeric' })).toBe('10/06')
    expect(formatDate(evening, { dateStyle: 'full' })).toBe('Wednesday, 10/06/2026')
    expect(formatDateTime(evening)).toBe('10/06/2026, 22:05:09')
    hydrateSettings({ date_format: 'mdy' })
    expect(formatDate(evening, words)).toBe('Wed, 06/10/2026')
    hydrateSettings({ date_format: 'ymd' })
    expect(formatDate(evening, words)).toBe('Wed, 2026-06-10')
    expect(formatDueDate(new Date(2020, 1, 3).getTime() / 1000)).toBe('2020-02-03')
  })

  it('leaves a month and its year in words', () => {
    hydrateSettings({ date_format: 'ymd' })
    expect(formatDate(evening, { month: 'long', year: 'numeric' }, 'en-US')).toBe('June 2026')
  })

  it('reaches ranges', () => {
    hydrateSettings({ date_format: 'ymd', time_format: '24' })
    const at = evening.getTime() / 1000
    expect(formatEventRange(at, at + 3600, false)).toBe('Wed, 2026-06-10, 22:05 – 23:05')
    expect(formatEventRange(at, at + 7200, false)).toBe('Wed, 2026-06-10, 22:05 – Thu, 2026-06-11, 00:05')
    const day = Date.UTC(2026, 5, 10) / 1000
    expect(formatEventRange(day, day + 86_400, true)).toBe('Wed, 2026-06-10')
    expect(formatEventRange(day, day + 2 * 86_400, true)).toBe('Wed, 2026-06-10 – Thu, 2026-06-11')
  })

  it('keeps its order among Arabic', () => {
    hydrateSettings({ date_format: 'ymd' })
    expect(formatDate(evening, { dateStyle: 'medium' }, 'ar')).toBe('\u20662026-06-10\u2069')
  })

  it('stays out of the mail others read', () => {
    hydrateSettings({ date_format: 'dmy' })
    expect(formatQuotedTimestamp(evening.getTime() / 1000)).toContain('Jun')
  })

  it('reads typed dates in its order, or year first', () => {
    hydrateSettings({ date_format: 'dmy' })
    expect(parseDate('10/6/2026')).toBe('2026-06-10')
    expect(parseDate('10.06.26')).toBe('2026-06-10')
    expect(parseDate('1/6/98')).toBe('1998-06-01')
    expect(parseDate('2026-06-10')).toBe('2026-06-10')
    hydrateSettings({ date_format: 'mdy' })
    expect(parseDate('10/6/2026')).toBe('2026-10-06')
    for (const typed of ['', '10/6', '13/1/2026', '2/30/2026', '10/6/202', '10/6/0026', 'soon'])
      expect([typed, parseDate(typed)]).toEqual([typed, ''])
  })
})

describe("the desktop's region", () => {
  it('writes the dates of the language the app is in', () => {
    setSystemDates('en-GB', null)
    expect(dateLocale()).toBe('en-GB')
    expect(formatDate(evening, { month: 'short', day: 'numeric' })).toBe('10 Jun')
    setSystemDates('de-DE', null)
    expect(dateLocale()).toBe('en-DE-u-ca-gregory')
    setSystemDates('th-TH', null)
    expect(formatQuotedTimestamp(evening.getTime() / 1000)).toContain('2026')
    setSystemDates('en-TH', null)
    expect(formatQuotedTimestamp(evening.getTime() / 1000)).toContain('2026')
    setSystemDates('en-SA', null)
    expect(formatQuotedTimestamp(evening.getTime() / 1000)).toContain('2026')
    setSystemDates('not a locale', null)
    expect(dateLocale()).toStartWith('en')
  })

  it('decides the first day of the week, unless one is chosen', () => {
    setSystemDates('en-GB', null)
    expect(weekStartDay()).toBe(1)
    setSystemDates('en-US', null)
    expect(weekStartDay()).toBe(0)
    setSystemDates('en-US', 1)
    expect(weekStartDay()).toBe(1)
    expect(isLocaleCalendar()).toBe(false)
    hydrateSettings({ first_day_of_week: '6' })
    expect(weekStartDay()).toBe(6)
    hydrateSettings({ first_day_of_week: '7' })
    expect(settings$.firstDayOfWeek.peek()).toBe('6')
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
