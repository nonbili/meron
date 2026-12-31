import { afterEach, beforeEach, describe, expect, it, mock } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import { useState } from 'react'
import { hydrateSettings } from '../../states/settings'
import { isMac } from '../../lib/shortcuts'
import { Form } from './Form'
import { TimeInput } from './TimeInput'

afterEach(() => {
  cleanup()
  hydrateSettings({ time_format: 'system' })
})

const list = () => document.body.querySelector('[role="listbox"]')
const options = () => Array.from(document.body.querySelectorAll<HTMLElement>('[role="option"]'))

function setup(value = '09:00') {
  const onChange = mock((_value: string) => {})
  const view = render(<TimeInput aria-label="Starts" value={value} onChange={onChange} />)
  return { ...view, onChange, input: view.getByLabelText('Starts') }
}

it('opens half-hour slots on click, marking the current time', () => {
  const { input } = setup()
  expect(list()).toBeNull()
  fireEvent.click(input)
  expect(options()).toHaveLength(48)
  const selected = options().filter((option) => option.getAttribute('aria-selected') === 'true')
  expect(selected).toEqual([options()[18]])
})

it('picks a slot and closes', () => {
  const { input, onChange } = setup()
  fireEvent.click(input)
  fireEvent.click(options()[21])
  expect(onChange).toHaveBeenCalledWith('10:30')
  expect(list()).toBeNull()
})

it('still takes a typed time', () => {
  const { input, onChange } = setup()
  fireEvent.change(input, { target: { value: '09:17' } })
  expect(onChange).toHaveBeenCalledWith('09:17')
})

it('closes on typing, Escape, and a press outside', () => {
  const { input } = setup()
  fireEvent.click(input)
  fireEvent.keyDown(input, { key: '1' })
  expect(list()).toBeNull()

  fireEvent.click(input)
  fireEvent.keyDown(input, { key: 'Escape' })
  expect(list()).toBeNull()

  fireEvent.click(input)
  fireEvent.pointerDown(document.body)
  expect(list()).toBeNull()
})

it('keeps focus in the input when a slot is pressed', () => {
  const { input } = setup()
  fireEvent.click(input)
  expect(fireEvent.mouseDown(options()[0])).toBe(false)
})

it('opens on Alt+Down into the list, which the arrows move and Enter picks from', () => {
  const { input, onChange } = setup()
  fireEvent.keyDown(input, { key: 'ArrowDown' })
  expect(list()).toBeNull()
  fireEvent.keyDown(input, { key: 'ArrowDown', altKey: true })
  const slots = list() as HTMLElement
  expect(input.getAttribute('aria-expanded')).toBe('true')
  expect(document.activeElement).toBe(slots)
  expect(slots.getAttribute('aria-activedescendant')).toBe(options()[18].id)
  expect(fireEvent.keyDown(slots, { key: 'ArrowDown' })).toBe(false)
  fireEvent.keyDown(slots, { key: 'ArrowDown' })
  fireEvent.keyDown(slots, { key: 'ArrowUp' })
  expect(slots.getAttribute('aria-activedescendant')).toBe(options()[19].id)
  fireEvent.keyDown(slots, { key: 'Enter' })
  expect(onChange).toHaveBeenCalledWith('09:30')
  expect(list()).toBeNull()
  expect(document.activeElement).toBe(input)
})

it('returns focus to the input when Escape or Tab leaves the list', () => {
  const { input } = setup()
  fireEvent.keyDown(input, { key: 'ArrowDown', altKey: true })
  fireEvent.keyDown(document.activeElement!, { key: 'Escape' })
  expect(list()).toBeNull()
  expect(document.activeElement).toBe(input)

  fireEvent.keyDown(input, { key: 'ArrowDown', altKey: true })
  expect(fireEvent.keyDown(document.activeElement!, { key: 'Tab' })).toBe(false)
  expect(list()).toBeNull()
  expect(document.activeElement).toBe(input)
})

it('keeps bare keys pressed in the list from the app shortcuts, but not chords', () => {
  const { input } = setup()
  const seen = mock((_event: KeyboardEvent) => {})
  window.addEventListener('keydown', seen)
  try {
    fireEvent.keyDown(input, { key: 'ArrowDown', altKey: true })
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' })
    fireEvent.keyDown(document.activeElement!, { key: 'e' })
    expect(seen).toHaveBeenCalledTimes(1)
    fireEvent.keyDown(document.activeElement!, { key: 'q', ctrlKey: true })
    expect(seen).toHaveBeenCalledTimes(2)
  } finally {
    window.removeEventListener('keydown', seen)
  }
})

it('renders the list inside the modal that holds the input', () => {
  const view = render(
    <div data-dialog-surface="" aria-modal="true">
      <TimeInput aria-label="Starts" value="09:00" onChange={() => {}} />
    </div>,
  )
  fireEvent.click(view.getByLabelText('Starts'))
  expect(list()?.parentElement).toBe(view.container.querySelector('[data-dialog-surface]'))
})

it('only closes the list on Enter in the input, leaving Enter to the form once typing closes it', () => {
  const { input, onChange } = setup('09:17')
  fireEvent.click(input)
  expect(fireEvent.keyDown(input, { key: 'Enter' })).toBe(false)
  expect(onChange).not.toHaveBeenCalled()
  expect(list()).toBeNull()

  fireEvent.click(input)
  fireEvent.keyDown(input, { key: '1' })
  expect(fireEvent.keyDown(input, { key: 'Enter' })).toBe(true)
})

describe("on a clock that isn't the locale's", () => {
  const localeIs12 = !!new Intl.DateTimeFormat([], { hour: 'numeric' }).resolvedOptions().hour12
  const label = (input: HTMLInputElement) => input.value.replace(/\s/g, ' ')
  const type = (input: HTMLInputElement, value: string) => fireEvent.change(input, { target: { value } })

  beforeEach(() => hydrateSettings({ time_format: localeIs12 ? '24' : '12' }))

  function field({
    inForm = false,
    required = false,
    saved,
  }: {
    inForm?: boolean
    required?: boolean
    saved?: string
  }) {
    const onChange = mock((_value: string) => {})
    const onSubmit = mock((_value: string) => {})
    const Field = () => {
      const [value, setValue] = useState('14:00')
      const input = (
        <TimeInput
          aria-label="Starts"
          required={required}
          value={value}
          onChange={(next) => {
            onChange(next)
            setValue(next)
          }}
          onBlur={() => saved && setValue(saved)}
        />
      )
      if (!inForm) return input
      return (
        <Form
          onSubmit={(event) => {
            event.preventDefault()
            onSubmit(value)
          }}
        >
          {input}
          <button type="submit">Save</button>
        </Form>
      )
    }
    const view = render(<Field />)
    return { onChange, onSubmit, input: view.getByLabelText('Starts') as HTMLInputElement }
  }

  it('shows it, and reports a typed time once, when left', () => {
    const { input, onChange } = field({ saved: '14:00' })
    expect(input.type).toBe('text')
    expect(label(input)).toBe(localeIs12 ? '14:00' : '2:00 PM')
    for (const typed of ['3', '3:45', '3:45 p', '3:45 pm']) type(input, typed)
    expect(input.value).toBe('3:45 pm')
    expect(onChange).not.toHaveBeenCalled()
    fireEvent.blur(input)
    expect(onChange.mock.calls).toEqual([['15:45']])
    expect(label(input)).toBe(localeIs12 ? '15:45' : '3:45 PM')
    fireEvent.blur(input)
    expect(onChange).toHaveBeenCalledTimes(1)
  })

  it('reports a slot at once', () => {
    const { input, onChange } = field({})
    type(input, '3')
    fireEvent.click(input)
    fireEvent.click(options()[21])
    expect(onChange.mock.calls).toEqual([['10:30']])
    expect(label(input)).toBe(localeIs12 ? '10:30' : '10:30 AM')
  })

  it('goes back to the native field with the clock', () => {
    const { input } = field({})
    act(() => hydrateSettings({ time_format: 'system' }))
    expect(input.type).toBe('time')
    expect(input.value).toBe('14:00')
  })

  it('finishes what is being typed before following the clock', () => {
    const { input, onChange } = field({})
    type(input, '3:45 pm')
    act(() => hydrateSettings({ time_format: 'system' }))
    expect(input.value).toBe('3:45 pm')
    fireEvent.blur(input)
    expect(onChange.mock.calls).toEqual([['15:45']])
    expect(input.type).toBe('time')
    expect(input.value).toBe('15:45')
  })

  it('goes back to its time when left with something else, outside a form', () => {
    const { input, onChange } = field({ saved: '14:00' })
    for (const typed of ['15:7', '']) {
      type(input, typed)
      fireEvent.blur(input)
      expect(label(input)).toBe(localeIs12 ? '14:00' : '2:00 PM')
      expect(input.validity.customError).toBe(false)
    }
    expect(onChange).not.toHaveBeenCalled()
  })

  it('submits the time just typed', () => {
    const { input, onSubmit } = field({ inForm: true })
    type(input, '3:45 pm')
    fireEvent.keyDown(input, { key: 'Enter', ctrlKey: !isMac, metaKey: isMac })
    expect(onSubmit.mock.calls).toEqual([['15:45']])
  })

  it('keeps a form from being submitted with what is not a time', () => {
    const { input, onChange } = field({ inForm: true, required: true })
    for (const typed of ['15:7', '  ', '']) {
      type(input, typed)
      fireEvent.blur(input)
      expect(input.value).toBe(typed)
      expect(input.form!.checkValidity()).toBe(false)
    }
    expect(onChange).not.toHaveBeenCalled()
    type(input, '15:07')
    expect(input.form!.checkValidity()).toBe(true)
  })
})
