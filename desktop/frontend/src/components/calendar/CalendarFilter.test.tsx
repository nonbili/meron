import { expect, it } from 'bun:test'
import { cleanup, fireEvent, render } from '@testing-library/react'
import { calendar$ } from '../../states/calendar'
import { CalendarFilter } from './CalendarFilter'

it('anchors the side-panel filter to the header without changing the full-view filter', () => {
  const previous = calendar$.peek()
  calendar$.set({
    ...previous,
    calendars: [
      { id: 'test', name: 'Work', color: '#123456', writable: true, account_id: 'a', account_name: 'Account' },
    ],
    hiddenCalendars: [],
  })
  try {
    for (const alignToHeader of [true, false]) {
      const view = render(
        <header className="relative">
          <CalendarFilter alignToHeader={alignToHeader} />
        </header>,
      )
      const trigger = view.getByRole('button', { name: 'Show calendars' })
      fireEvent.click(trigger)
      const menu = view.getByRole('dialog', { name: 'Show calendars' })
      expect(trigger.parentElement!.classList.contains('relative')).toBe(!alignToHeader)
      expect(menu.classList.contains('right-1.5')).toBe(alignToHeader)
      expect(menu.classList.contains('right-0')).toBe(!alignToHeader)
      expect(menu.classList.contains('overflow-y-auto')).toBe(true)
      expect(view.getByText('Work')).toBeTruthy()
      fireEvent.pointerDown(document.body)
      expect(view.queryByRole('dialog')).toBeNull()
      view.unmount()
    }
  } finally {
    cleanup()
    calendar$.set(previous)
  }
})
