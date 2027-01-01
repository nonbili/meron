import { afterEach, beforeEach, expect, it, mock } from 'bun:test'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useState } from 'react'
import { hydrateSettings } from '../../states/settings'
import { DateInput, type DateInputProps } from './DateInput'
import { Form } from './Form'

beforeEach(() => hydrateSettings({ date_format: 'dmy', first_day_of_week: '1' }))
afterEach(() => {
  cleanup()
  hydrateSettings({ date_format: 'system', first_day_of_week: 'system' })
})

function setup(initial = '2026-06-10', props: Partial<DateInputProps> = {}, form = false) {
  const onChange = mock((_value: string) => {})
  const onSubmit = mock((event: React.FormEvent) => event.preventDefault())
  const Field = () => {
    const [value, setValue] = useState(initial)
    const field = (
      <DateInput
        aria-label="Starts"
        {...props}
        value={value}
        onChange={(next) => {
          onChange(next)
          setValue(next)
        }}
      />
    )
    return form ? <Form onSubmit={onSubmit}>{field}</Form> : field
  }
  render(<Field />)
  return { onChange, onSubmit, input: screen.getByLabelText<HTMLInputElement>('Starts') }
}

const grid = () => screen.queryByRole('grid')
const cells = () => screen.getAllByRole('gridcell')
const inMonth = (day: number) => cells().filter((cell) => cell.textContent === `${day}`)[0]

it("is the webview's own field while the settings are the locale's", () => {
  hydrateSettings({ date_format: 'system', first_day_of_week: 'system' })
  const { input, onChange } = setup()
  expect(input.type).toBe('date')
  fireEvent.change(input, { target: { value: '2026-06-11' } })
  expect(onChange).toHaveBeenCalledWith('2026-06-11')
})

it('shows the date in the format chosen', () => {
  expect(setup().input.value).toBe('10/06/2026')
  cleanup()
  hydrateSettings({ date_format: 'ymd' })
  expect(setup().input.value).toBe('2026-06-10')
})

it('opens a month that starts on the day chosen, and picks from it', () => {
  const { input, onChange } = setup()
  fireEvent.click(input)
  // 1 June 2026 is a Monday.
  expect(cells()[0].textContent).toBe('1')
  expect(inMonth(10).getAttribute('aria-selected')).toBe('true')
  fireEvent.click(inMonth(18))
  expect(onChange).toHaveBeenCalledWith('2026-06-18')
  expect(grid()).toBeNull()
  hydrateSettings({ first_day_of_week: '0' })
  fireEvent.click(input)
  expect(cells()[0].textContent).toBe('31')
})

it('takes a typed date once the field is left', () => {
  const { input, onChange } = setup()
  fireEvent.change(input, { target: { value: '1/06/2026' } })
  fireEvent.change(input, { target: { value: '/06/2026' } })
  fireEvent.blur(input)
  expect(onChange).not.toHaveBeenCalled()
  expect(input.value).toBe('10/06/2026')
  fireEvent.change(input, { target: { value: '1.8.27' } })
  fireEvent.blur(input)
  expect(onChange.mock.calls).toEqual([['2027-08-01']])
  expect(input.value).toBe('01/08/2027')
})

it('takes a typed date on Enter', () => {
  const { input, onChange } = setup('2026-06-10', {}, true)
  fireEvent.change(input, { target: { value: '12/07/2027' } })
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(onChange).toHaveBeenCalledWith('2027-07-12')
})

it('goes back from what is no date, which a form keeps to be corrected', () => {
  const { input, onChange } = setup()
  fireEvent.change(input, { target: { value: '31/02/2026' } })
  fireEvent.blur(input)
  expect(input.value).toBe('10/06/2026')
  expect(onChange).not.toHaveBeenCalled()
  cleanup()
  const inForm = setup('2026-06-10', {}, true).input
  fireEvent.change(inForm, { target: { value: '31/02/2026' } })
  fireEvent.blur(inForm)
  expect(inForm.value).toBe('31/02/2026')
  expect(inForm.validity.customError).toBe(true)
})

it('can be emptied unless it is required', () => {
  const { input, onChange } = setup()
  fireEvent.change(input, { target: { value: '' } })
  fireEvent.blur(input)
  expect(onChange).toHaveBeenCalledWith('')
  cleanup()
  const required = setup('2026-06-10', { required: true })
  fireEvent.change(required.input, { target: { value: '' } })
  fireEvent.blur(required.input)
  expect(required.onChange).not.toHaveBeenCalled()
  expect(required.input.value).toBe('10/06/2026')
})

it('keeps to the earliest date', () => {
  const { input, onChange } = setup('2026-06-10', { min: '2026-06-08' })
  fireEvent.click(input)
  expect(inMonth(7).getAttribute('aria-disabled')).toBe('true')
  fireEvent.click(inMonth(7))
  expect(onChange).not.toHaveBeenCalled()
  fireEvent.change(input, { target: { value: '01/06/2026' } })
  fireEvent.blur(input)
  expect(input.value).toBe('10/06/2026')
  cleanup()
  const form = setup('2026-06-10', { min: '2026-06-08' }, true)
  fireEvent.change(form.input, { target: { value: '01/06/2026' } })
  fireEvent.keyDown(form.input, { key: 'Enter' })
  expect(form.input.validationMessage).toContain('08/06/2026')
  expect(form.onChange).not.toHaveBeenCalled()
  expect(form.input.value).toBe('01/06/2026')
})

it('opens on mounting, after the field is laid out', async () => {
  setup('2026-06-10', { openOnMount: true })
  expect(grid()).toBeNull()
  expect(await screen.findByRole('grid')).toBeTruthy()
})

it('is moved through with the keyboard', () => {
  const { input, onChange } = setup('2026-01-31')
  fireEvent.keyDown(input, { key: 'ArrowDown', altKey: true })
  expect(document.activeElement).toBe(grid())
  fireEvent.keyDown(grid()!, { key: 'PageDown' })
  fireEvent.keyDown(grid()!, { key: 'ArrowRight' })
  fireEvent.keyDown(grid()!, { key: 'Enter' })
  expect(onChange).toHaveBeenCalledWith('2026-03-01')
  expect(document.activeElement).toBe(input)
})

it('takes a date kept for being too early once it no longer is', () => {
  const onChange = mock((_value: string) => {})
  const field = (min: string) => (
    <Form>
      <DateInput aria-label="Ends" value="2026-06-12" min={min} onChange={onChange} />
    </Form>
  )
  const view = render(field('2026-06-10'))
  const input = screen.getByLabelText<HTMLInputElement>('Ends')
  fireEvent.change(input, { target: { value: '06/06/2026' } })
  fireEvent.blur(input)
  expect(onChange).not.toHaveBeenCalled()
  view.rerender(field('2026-06-05'))
  expect(onChange).toHaveBeenCalledWith('2026-06-06')
})

it('opens the month on the date typed', () => {
  const { input, onChange } = setup()
  fireEvent.change(input, { target: { value: '12/07/2027' } })
  fireEvent.keyDown(input, { key: 'ArrowDown', altKey: true })
  expect(screen.getByText('July 2027')).toBeTruthy()
  fireEvent.keyDown(grid()!, { key: 'Enter' })
  expect(onChange).toHaveBeenLastCalledWith('2027-07-12')
  expect(input.value).toBe('12/07/2027')
})
