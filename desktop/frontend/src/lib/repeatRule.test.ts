import { describe, expect, it } from 'bun:test'
import {
  alignRepeat,
  describeRepeat,
  firstDate,
  formatRepeat,
  initialRule,
  parseRepeat,
  skipsDates,
  spelledOut,
  upcomingDates,
  weekdayPlace,
  withFreq,
} from './repeatRule'
import { dateValue, parseDateValue } from './calendarGrid'

const day = (value: string) => parseDateValue(value)!

// Echo keys and values, so a summary's shape can be checked without a catalog.
const t = (key: string, values: Record<string, unknown> = {}) =>
  `${key.replace('calendar.repeat.', '')}(${Object.entries(values)
    .map(([name, value]) => `${name}=${value}`)
    .join(',')})`

describe('repeat rules', () => {
  it('keep the canonical form the core stores, and a plain choice by name', () => {
    for (const stored of [
      'weekly',
      'FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE',
      'FREQ=MONTHLY;BYDAY=-1FR;COUNT=6',
      'FREQ=MONTHLY;BYMONTHDAY=20;UNTIL=20270630',
      'FREQ=YEARLY;INTERVAL=3',
      'FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH;WKST=SU',
      'FREQ=MONTHLY;BYDAY=1TH,3TH',
      'FREQ=MONTHLY;INTERVAL=2;BYDAY=1MO,3WE,-1FR;COUNT=4',
      'FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1',
      'FREQ=MONTHLY;BYMONTHDAY=-1',
      'FREQ=YEARLY;BYMONTH=11;BYDAY=4TH',
      'FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29',
    ]) {
      expect(formatRepeat(parseRepeat(stored)!)).toBe(stored)
    }
    expect(formatRepeat(parseRepeat('FREQ=DAILY')!)).toBe('daily')
    expect(formatRepeat(parseRepeat('FREQ=MONTHLY;BYDAY=3WE,1MO,1MO')!)).toBe('FREQ=MONTHLY;BYDAY=1MO,3WE')
    expect(formatRepeat(parseRepeat('FREQ=WEEKLY;BYDAY=WE,MO,WE')!)).toBe('FREQ=WEEKLY;BYDAY=MO,WE')
    // A week start is kept only where it picks the weeks, as the core keeps it.
    expect(formatRepeat(parseRepeat('FREQ=WEEKLY;BYDAY=TU,TH;WKST=SU')!)).toBe('FREQ=WEEKLY;BYDAY=TU,TH')
  })

  it('leave out what the editor cannot say', () => {
    expect(parseRepeat('')).toBeNull()
    expect(parseRepeat('custom')).toBeNull()
    expect(parseRepeat('FREQ=HOURLY')).toBeNull()
    expect(parseRepeat('FREQ=DAILY;BYDAY=MO')).toBeNull()
    for (const rule of [
      'FREQ=MONTHLY;BYDAY=MO,TU;BYSETPOS=-1',
      'FREQ=MONTHLY;BYDAY=TH',
      'FREQ=MONTHLY;BYDAY=6TH',
      'FREQ=MONTHLY;BYMONTHDAY=-2',
      'FREQ=MONTHLY;BYMONTHDAY=3;BYDAY=1TH',
      'FREQ=MONTHLY;BYMONTH=3;BYDAY=1TH',
      'FREQ=YEARLY;BYDAY=1TH',
      'FREQ=YEARLY;BYMONTH=3',
      'FREQ=WEEKLY;BYDAY=TH;BYSETPOS=1',
    ])
      expect(parseRepeat(rule)).toBeNull()
  })

  it('start the custom editor from the event’s own day', () => {
    // Friday 20 November 2026: the third Friday, not the last.
    const day = new Date(2026, 10, 20)
    expect(initialRule('', day)).toMatchObject({ freq: 'weekly', weekdays: [4] })
    expect(initialRule('monthly', day).place).toEqual({ kind: 'day', day: 20 })
    expect(weekdayPlace(day)).toEqual({ nth: 3, last: false })
    expect(weekdayPlace(new Date(2026, 10, 27))).toEqual({ nth: 4, last: true })
  })

  it('describe each part in words', () => {
    const rule = parseRepeat('FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;UNTIL=20270630')!
    expect(describeRepeat(rule, t, 'en')).toBe(
      'summaryUntil(rule=summaryOnDays(rule=everyWeeks(count=2),days=Mon, Wed),date=Jun 30, 2027)',
    )
    expect(describeRepeat(parseRepeat('FREQ=MONTHLY;BYDAY=5FR')!, t, 'en')).toContain('nth=nth5()')
    expect(describeRepeat(parseRepeat('FREQ=YEARLY;BYMONTH=11;BYDAY=1MO,3WE')!, t, 'en')).toBe(
      'summaryInMonth(rule=summaryOnNthWeekdays(rule=everyYears(count=1),' +
        'days=nthWeekday(nth=nth1(),weekday=Monday) and nthWeekday(nth=nth3(),weekday=Wednesday)),month=November)',
    )
    expect(describeRepeat(spelledOut(parseRepeat('yearly')!, day('2028-02-29')), t, 'en')).toBe(
      'summaryOnDate(rule=everyYears(count=1),date=February 29)',
    )
    // An end date still being typed is left out rather than formatted.
    expect(describeRepeat({ ...rule, end: { kind: 'until', date: '' } }, t, 'en')).not.toContain('summaryUntil')
    expect(describeRepeat(parseRepeat('FREQ=MONTHLY;BYDAY=-1FR;COUNT=6')!, t, 'en')).toBe(
      'summaryCount(rule=summaryOnNthWeekdays(rule=everyMonths(count=1),days=nthWeekday(nth=nthLast(),weekday=Friday)),count=6)',
    )
  })

  it('preview the dates the core expands them to', () => {
    // The same as places_in_the_month_expand_to_their_dates in the core.
    for (const [repeat, ...dates] of [
      ['FREQ=MONTHLY;BYDAY=1TH,3TH', '2026-10-01', '2026-10-15', '2026-11-05', '2026-11-19'],
      ['FREQ=MONTHLY;INTERVAL=2;BYDAY=1MO,3WE', '2026-10-05', '2026-10-21', '2026-12-07', '2026-12-16'],
      ['FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=1', '2026-10-01', '2026-11-02', '2026-12-01', '2027-01-01'],
      ['FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1', '2026-10-30', '2026-11-30', '2026-12-31', '2027-01-29'],
      ['FREQ=MONTHLY;BYMONTHDAY=-1', '2026-12-31', '2027-01-31', '2027-02-28', '2027-03-31'],
      ['monthly', '2026-12-31', '2027-01-31', '2027-03-31', '2027-05-31'],
      ['yearly', '2028-02-29', '2032-02-29', '2036-02-29', '2040-02-29'],
      ['FREQ=YEARLY;BYMONTH=11;BYDAY=4TH', '2026-11-26', '2027-11-25', '2028-11-23', '2029-11-22'],
      // Weeks counted from the day they start on.
      ['FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU', '2026-10-05', '2026-10-11', '2026-10-19', '2026-10-25'],
      ['FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU;WKST=SU', '2026-10-05', '2026-10-18', '2026-10-19', '2026-11-01'],
    ])
      expect(upcomingDates(parseRepeat(repeat)!, day(dates[0]), 4).map(dateValue)).toEqual(dates)
    const ending = (end: string) =>
      upcomingDates(parseRepeat(`FREQ=DAILY;${end}`)!, day('2026-10-01'), 9, day('2026-10-02'))
    expect(ending('COUNT=3').map(dateValue)).toEqual(['2026-10-02', '2026-10-03'])
    expect(ending('UNTIL=20261002').map(dateValue)).toEqual(['2026-10-02'])
  })

  it('start on the next date they have', () => {
    const from = (repeat: string, date: string) => {
      const start = firstDate(parseRepeat(repeat)!, day(date))
      return start && dateValue(start)
    }
    expect(from('FREQ=MONTHLY;INTERVAL=2;BYDAY=3FR', '2026-11-24')).toBe('2026-12-18')
    expect(from('FREQ=MONTHLY;BYDAY=3FR', '2026-11-20')).toBe('2026-11-20')
    expect(from('FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29', '2096-03-01')).toBe('2104-02-29')
    expect(from('FREQ=YEARLY;BYMONTH=4;BYMONTHDAY=31', '2026-11-20')).toBeNull()
    expect(from('monthly', '2026-11-20')).toBe('2026-11-20')
  })

  it('say when some months or years are skipped', () => {
    const skips = (repeat: string, date = '2026-10-01') => skipsDates(parseRepeat(repeat)!, day(date))
    expect(skips('monthly', '2026-10-31')).toBe(true)
    expect(skips('monthly', '2026-10-28')).toBe(false)
    expect(skips('yearly', '2028-02-29')).toBe(true)
    expect(skips('yearly', '2026-10-31')).toBe(false)
    expect(skips('FREQ=MONTHLY;BYMONTHDAY=-1')).toBe(false)
    expect(skips('FREQ=MONTHLY;BYDAY=1TH,5TH')).toBe(true)
    expect(skips('FREQ=MONTHLY;BYDAY=-1TH')).toBe(false)
  })

  it('change their unit from the event’s own day', () => {
    const first = day('2026-10-31')
    const to = (repeat: string, freq: Parameters<typeof withFreq>[1]) =>
      formatRepeat(withFreq(parseRepeat(repeat)!, freq, first))
    expect(to('daily', 'monthly')).toBe('FREQ=MONTHLY;BYMONTHDAY=31')
    expect(to('FREQ=MONTHLY;BYMONTHDAY=12', 'yearly')).toBe('yearly')
    expect(to('FREQ=MONTHLY;BYDAY=1TH', 'yearly')).toBe('FREQ=YEARLY;BYMONTH=10;BYDAY=1TH')
    expect(to('FREQ=YEARLY;BYMONTH=3;BYDAY=1TH', 'monthly')).toBe('FREQ=MONTHLY;BYDAY=1TH')
    expect(to('FREQ=YEARLY;BYMONTH=3;BYDAY=1TH', 'weekly')).toBe('FREQ=WEEKLY;BYDAY=SA')
  })

  it('move with their series, as the core moves them', () => {
    const friday = new Date(2026, 10, 20)
    const tuesday = new Date(2026, 10, 24)
    expect(alignRepeat('FREQ=WEEKLY;BYDAY=MO,FR;COUNT=4', friday, tuesday)).toBe('FREQ=WEEKLY;BYDAY=TU,FR;COUNT=4')
    expect(alignRepeat('FREQ=WEEKLY;BYDAY=TU,FR', friday, tuesday)).toBe('FREQ=WEEKLY;BYDAY=TU,SA')
    expect(alignRepeat('FREQ=MONTHLY;BYMONTHDAY=20', friday, tuesday)).toBe('FREQ=MONTHLY;BYMONTHDAY=24')
    expect(alignRepeat('FREQ=MONTHLY;BYDAY=3FR', friday, tuesday)).toBe('FREQ=MONTHLY;BYDAY=4TU')
    expect(alignRepeat('FREQ=MONTHLY;BYDAY=-1FR', new Date(2026, 10, 27), tuesday)).toBe('FREQ=MONTHLY;BYDAY=-1TU')
    expect(alignRepeat('weekly', friday, tuesday)).toBe('weekly')
    const thursday = day('2026-11-05')
    const two = 'FREQ=MONTHLY;BYDAY=1TH,3TH'
    expect(alignRepeat(two, thursday, day('2026-11-19'))).toBe(two)
    expect(alignRepeat(two, thursday, day('2026-11-06'))).toBe('FREQ=MONTHLY;BYDAY=1FR,3FR')
    expect(alignRepeat(two, thursday, day('2026-11-13'))).toBe('FREQ=MONTHLY;BYDAY=2FR,4FR')
    expect(alignRepeat('FREQ=MONTHLY;BYDAY=1TH,3WE', thursday, day('2026-11-06'))).toBe('FREQ=MONTHLY;BYDAY=1FR,3TH')
    // The date dragged from the 19th to the 26th is one of them.
    expect(alignRepeat(two, thursday, day('2026-11-12'))).toBe('FREQ=MONTHLY;BYDAY=2TH,4TH')
    // And from the 19th to the 12th, though the first date leaves its month.
    expect(alignRepeat(two, thursday, day('2026-10-29'))).toBe('FREQ=MONTHLY;BYDAY=2TH,5TH')
    // None lands on another: the series keeps as many dates.
    expect(alignRepeat('FREQ=MONTHLY;BYDAY=1TH,2TH', day('2026-11-12'), day('2026-11-06'))).toBe(
      'FREQ=MONTHLY;BYDAY=1FR,2FR',
    )
    expect(alignRepeat('FREQ=MONTHLY;BYDAY=1TH,3TH', day('2026-11-19'), day('2026-12-04'))).toBe(
      'FREQ=MONTHLY;BYDAY=1FR,2FR',
    )
    expect(alignRepeat('FREQ=MONTHLY;BYDAY=3TH,4TH', day('2026-10-15'), day('2026-10-30'))).toBe(
      'FREQ=MONTHLY;BYDAY=4FR,5FR',
    )
    // A server's start its own rule leaves out.
    expect(alignRepeat('FREQ=MONTHLY;BYDAY=1TH', day('2026-11-04'), day('2026-11-06'))).toBe('FREQ=MONTHLY;BYDAY=1FR')
    expect(alignRepeat(two, day('2026-11-04'), day('2026-11-04'))).toBe(two)
    const business = 'FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=1'
    expect(alignRepeat(business, day('2026-11-02'), day('2026-12-01'))).toBe(business)
    expect(alignRepeat(business, day('2026-11-02'), thursday)).toBe('FREQ=MONTHLY;BYMONTHDAY=5')
    expect(alignRepeat('FREQ=YEARLY;BYMONTH=11;BYDAY=1TH', thursday, day('2026-12-10'))).toBe(
      'FREQ=YEARLY;BYMONTH=12;BYDAY=2TH',
    )
    // An every-other-week rule's weeks move with it.
    expect(alignRepeat('FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU', new Date(2026, 9, 11), new Date(2026, 9, 12))).toBe(
      'FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,TU;WKST=TU',
    )
  })
})
