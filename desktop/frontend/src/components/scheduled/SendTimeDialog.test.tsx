import { afterEach, expect, it, setSystemTime } from 'bun:test'
import { cleanup, render } from '@testing-library/react'
import { SendTimeDialog } from './SendTimeDialog'

const originalTimeZone = process.env.TZ

afterEach(() => {
  cleanup()
  setSystemTime()
  if (originalTimeZone === undefined) delete process.env.TZ
  else process.env.TZ = originalTimeZone
})

it('defaults to a local half-hour slot even in a quarter-hour offset zone', () => {
  process.env.TZ = 'Asia/Kathmandu'
  setSystemTime(new Date('2026-12-19T16:20:00Z')) // 22:05 local
  const { baseElement } = render(<SendTimeDialog onClose={() => {}} onConfirm={() => {}} />)
  expect(baseElement.querySelector('input[type="time"]')).toHaveProperty('value', '23:30')
})

it('updates the default date when the next local slot is at midnight', () => {
  process.env.TZ = 'Asia/Kathmandu'
  setSystemTime(new Date('2026-12-19T17:05:00Z')) // 22:50 local
  const { baseElement } = render(<SendTimeDialog onClose={() => {}} onConfirm={() => {}} />)
  expect(baseElement.querySelector('input[type="date"]')).toHaveProperty('value', '2026-12-20')
  expect(baseElement.querySelector('input[type="time"]')).toHaveProperty('value', '00:00')
})
