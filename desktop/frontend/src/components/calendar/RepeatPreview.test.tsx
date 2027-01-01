import { act, cleanup, render, screen } from '@testing-library/react'
import { afterEach, expect, it } from 'bun:test'
import { setSystemDates } from '../../lib/dateLocale'
import { parseRepeat } from '../../lib/repeatRule'
import { RepeatPreview } from './RepeatPreview'

afterEach(() => {
  cleanup()
  act(() => setSystemDates(null, null))
})

it("writes its dates as the desktop's region does", () => {
  setSystemDates('en-GB', null)
  const rule = parseRepeat('FREQ=DAILY;INTERVAL=2;UNTIL=20990630')!
  render(<RepeatPreview rule={rule} first={new Date(2099, 5, 10)} />)
  const text = screen.getByRole('status').textContent
  expect(text).toContain('30 Jun 2099')
  expect(text).toContain('10 Jun 2099 · 12 Jun 2099')
})
