import { afterEach, describe, expect, it } from 'bun:test'
import { cleanup, fireEvent, render } from '@testing-library/react'
import { createPortal } from 'react-dom'

import { submitOnShortcut } from '../../lib/submitShortcut'
import { Form } from './Form'

afterEach(cleanup)

const ctrlEnter = { key: 'Enter', ctrlKey: true, keyCode: 13 }

describe('<Form> Ctrl+Enter', () => {
  it('leaves a popup portaled from inside the form alone', () => {
    let submitted = 0
    let outer = 0
    const view = render(
      <div onKeyDown={() => outer++}>
        <Form
          onSubmit={(event) => {
            event.preventDefault()
            submitted++
          }}
        >
          <input aria-label="field" />
          {createPortal(<input aria-label="popup" />, document.body)}
          <button>Save</button>
        </Form>
      </div>,
    )
    const typed = fireEvent.keyDown(view.getByLabelText('popup'), ctrlEnter)
    expect(submitted).toBe(0)
    expect(typed).toBe(true)
    expect(outer).toBe(1)
  })

  it('leaves the key alone in a form without a submit button', () => {
    let outer = 0
    const view = render(
      <div onKeyDown={() => outer++}>
        <Form onSubmit={(event) => event.preventDefault()}>
          <textarea aria-label="field" />
          <button type="button">Help</button>
        </Form>
      </div>,
    )
    const typed = fireEvent.keyDown(view.getByLabelText('field'), ctrlEnter)
    expect(typed).toBe(true)
    expect(outer).toBe(1)
  })

  it('presses a submit button tied to the form from outside it', () => {
    let submitted = 0
    const view = render(
      <>
        <Form
          id="outside-button"
          onSubmit={(event) => {
            event.preventDefault()
            submitted++
          }}
        >
          <input aria-label="field" />
        </Form>
        <button type="submit" form="outside-button">
          OK
        </button>
      </>,
    )
    const typed = fireEvent.keyDown(view.getByLabelText('field'), ctrlEnter)
    expect(submitted).toBe(1)
    expect(typed).toBe(false)
  })
})

describe('submitOnShortcut', () => {
  it('leaves a popup portaled from inside the editor alone', () => {
    let submitted = 0
    const view = render(
      <div onKeyDown={submitOnShortcut(() => submitted++)}>
        <textarea aria-label="field" />
        {createPortal(<input aria-label="popup" />, document.body)}
      </div>,
    )
    const typed = fireEvent.keyDown(view.getByLabelText('popup'), ctrlEnter)
    expect(submitted).toBe(0)
    expect(typed).toBe(true)
    fireEvent.keyDown(view.getByLabelText('field'), ctrlEnter)
    expect(submitted).toBe(1)
  })

  it('leaves a key something inside has already taken alone', () => {
    let submitted = 0
    const view = render(
      <div onKeyDown={submitOnShortcut(() => submitted++)}>
        <input aria-label="field" onKeyDown={(event) => event.preventDefault()} />
      </div>,
    )
    fireEvent.keyDown(view.getByLabelText('field'), ctrlEnter)
    expect(submitted).toBe(0)
  })
})
