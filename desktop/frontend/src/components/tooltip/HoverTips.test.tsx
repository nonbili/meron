import { afterEach, beforeEach, describe, expect, it, mock } from 'bun:test'
import { StrictMode, useState } from 'react'
import { createPortal } from 'react-dom'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { useEscapeKey } from '../../lib/useEscapeKey'
import { HoverTips } from './HoverTips'

beforeEach(cleanup)
afterEach(cleanup)

function allowFocusVisible(el: Element) {
  const orig = el.matches.bind(el)
  el.matches = ((selector: string) => (selector === ':focus-visible' ? true : orig(selector))) as Element['matches']
}

describe('HoverTips', () => {
  it("shows a control's title, holding the native one back until the pointer leaves", async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title={'Signature added\n\nMe'}>
            <svg />
          </button>
        </div>
      </>,
    )
    const button = view.getByRole('button')
    fireEvent.mouseOver(button.querySelector('svg')!)
    expect(button.getAttribute('title')).toBe('')
    expect((await view.findByRole('tooltip')).textContent).toBe('Signature added\n\nMe')

    fireEvent.mouseDown(button)
    expect(view.queryByRole('tooltip')).toBeNull()

    fireEvent.mouseOut(button, { relatedTarget: document.body })
    expect(button.getAttribute('title')).toBe('Signature added\n\nMe')
  })

  it('keeps an icon-only control named while its title is held', () => {
    const view = render(
      <>
        <HoverTips />
        <button title="Attach files">
          <svg />
        </button>
        <button title="Send now" aria-label="Send">
          <svg />
        </button>
      </>,
    )
    const [attach, send] = view.getAllByRole('button')
    fireEvent.mouseOver(attach)
    expect(view.getByRole('button', { name: 'Attach files' })).toBe(attach)
    fireEvent.mouseOver(send)
    expect(attach.hasAttribute('aria-label')).toBe(false)
    expect(send.getAttribute('aria-label')).toBe('Send')
    // Named already, it keeps its title as a description.
    expect(send.getAttribute('aria-description')).toBe('Send now')
    fireEvent.mouseOut(send, { relatedTarget: document.body })
    expect(send.hasAttribute('aria-description')).toBe(false)
    expect(send.getAttribute('title')).toBe('Send now')
  })

  it('leaves the name of a control with visible text to that text', () => {
    const view = render(
      <>
        <HoverTips />
        <button title="Send as another address">me@example.com</button>
      </>,
    )
    const from = view.getByRole('button')
    fireEvent.mouseOver(from)
    expect(from.hasAttribute('aria-label')).toBe(false)
    expect(from.getAttribute('aria-description')).toBe('Send as another address')
  })

  it('shows immediately on keyboard focus-visible and hides on activation', async () => {
    const view = render(
      <>
        <HoverTips />
        <button title="More send options">
          <svg />
        </button>
      </>,
    )
    const button = view.getByRole('button')
    allowFocusVisible(button)
    fireEvent.focusIn(button)
    expect(view.getByRole('tooltip').textContent).toBe('More send options')
    fireEvent.click(button)
    expect(view.queryByRole('tooltip')).toBeNull()
  })

  it('captures a title change made by a React onMouseOver handler', async () => {
    function DynamicButton() {
      const [title, setTitle] = useState('abc')
      return (
        <div data-tooltip-delay="10">
          <button title={title} onMouseOver={() => setTitle('xyz')}>
            Hover
          </button>
        </div>
      )
    }
    const view = render(
      <>
        <HoverTips />
        <DynamicButton />
      </>,
    )
    const button = view.getByRole('button')
    fireEvent.mouseOver(button)
    await waitFor(() => expect(view.getByRole('tooltip').textContent).toBe('xyz'))
    expect(button.getAttribute('title')).toBe('')
  })

  it('follows a title that changes under the pointer, and goes with its control', async () => {
    const tree = (status: string | null) => (
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          {status && (
            <div>
              <span title={status}>icon</span>
            </div>
          )}
        </div>
      </>
    )
    const view = render(tree('Saving draft'))
    fireEvent.mouseOver(view.getByText('icon'))
    expect((await view.findByRole('tooltip')).textContent).toBe('Saving draft')

    view.rerender(tree('Saved to server'))
    await waitFor(() => expect(view.getByRole('tooltip').textContent).toBe('Saved to server'))
    expect(view.getByText('icon').getAttribute('title')).toBe('')

    await act(async () => view.rerender(tree(null)))
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
  })

  it('does not restore a removed title, and shows again if a title returns while hovered', async () => {
    const tree = (title?: string) => (
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title={title}>Drag me</button>
        </div>
      </>
    )
    const view = render(tree('April 12'))
    const button = view.getByRole('button')
    fireEvent.mouseOver(button)
    expect((await view.findByRole('tooltip')).textContent).toBe('April 12')

    view.rerender(tree(undefined))
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())

    // If a new title returns while still hovered, the tooltip appears again.
    view.rerender(tree('April 13'))
    await waitFor(() => expect(view.getByRole('tooltip').textContent).toBe('April 13'))

    // If removed again and pointer leaves, nothing stale is restored.
    view.rerender(tree(undefined))
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
    fireEvent.mouseOut(button, { relatedTarget: document.body })
    expect(button.hasAttribute('title')).toBe(false)
  })

  it('closes when the pointer leaves the control, not when it moves within it', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title="Attach files">
            <svg />
          </button>
          <button disabled title="Disabled send">
            Send
          </button>
        </div>
      </>,
    )
    const [attach, send] = view.getAllByRole('button')
    fireEvent.mouseOver(attach)
    await view.findByRole('tooltip')

    // Leaving closes it at once (the disabled button gets no mouseover) and restores the title.
    fireEvent.mouseOut(attach, { relatedTarget: send })
    expect(view.queryByRole('tooltip')).toBeNull()
    expect(attach.getAttribute('title')).toBe('Attach files')

    // Internal mouseOut within the control keeps the tooltip open, resize dismisses it.
    fireEvent.mouseOver(attach)
    await view.findByRole('tooltip')
    fireEvent.mouseOut(attach.querySelector('svg')!, { relatedTarget: attach })
    expect(view.getByRole('tooltip')).toBeTruthy()
    fireEvent(window, new Event('resize'))
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
  })

  it('coordinates mixed keyboard focus and pointer hover without dropping active state', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="500">
          <button title="Save draft">Save</button>
        </div>
      </>,
    )
    const button = view.getByRole('button')
    allowFocusVisible(button)

    // Hover starts a 500ms timer; tabbing onto it shows the tooltip immediately.
    fireEvent.mouseOver(button)
    expect(view.queryByRole('tooltip')).toBeNull()
    fireEvent.focusIn(button)
    expect(view.getByRole('tooltip').textContent).toBe('Save draft')

    // Moving the pointer away while still focused keeps the tooltip open.
    fireEvent.mouseOut(button, { relatedTarget: document.body })
    await new Promise((resolve) => setTimeout(resolve, 130))
    expect(view.getByRole('tooltip').textContent).toBe('Save draft')

    // Hovering again and then tabbing away keeps the tooltip open for the pointer.
    fireEvent.mouseOver(button)
    fireEvent.focusOut(button, { relatedTarget: document.body })
    expect(view.getByRole('tooltip').textContent).toBe('Save draft')
    expect(button.getAttribute('title')).toBe('')

    // Leaving with the pointer now closes it and restores the title.
    fireEvent.mouseOut(button, { relatedTarget: document.body })
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
    expect(button.getAttribute('title')).toBe('Save draft')
  })

  it('keeps an Escape-dismissed focused tooltip closed when pointer leaves or after hovering another control', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title="Save draft">Save</button>
          <button title="Other action">Other</button>
        </div>
      </>,
    )
    const [save, other] = view.getAllByRole('button')
    allowFocusVisible(save)

    fireEvent.focusIn(save)
    expect(view.getByRole('tooltip').textContent).toBe('Save draft')
    fireEvent.keyDown(window, { key: 'Escape' })
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())

    // Hovering another control and leaving it must not reopen the Escape-dismissed focused tooltip.
    fireEvent.mouseOver(other)
    expect((await view.findByRole('tooltip')).textContent).toBe('Other action')
    fireEvent.mouseOut(other, { relatedTarget: document.body })
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
  })

  it('keeps Escape dismissal across internal descendant mouseover, and reopens on fresh pointer hover after focus Escape', async () => {
    const tree = (title: string) => (
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title={title}>
            <svg />
          </button>
        </div>
      </>
    )
    const view = render(tree('First'))
    const button = view.getByRole('button')
    allowFocusVisible(button)

    // Hover -> Escape -> move onto child svg -> title update must NOT reopen.
    fireEvent.mouseOver(button)
    await view.findByRole('tooltip')
    fireEvent.keyDown(window, { key: 'Escape' })
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
    fireEvent.mouseOver(button.querySelector('svg')!)
    view.rerender(tree('Second'))
    await new Promise((resolve) => setTimeout(resolve, 35))
    expect(view.queryByRole('tooltip')).toBeNull()

    // Leave completely, then focus -> Escape -> fresh pointer hover reopens.
    fireEvent.mouseOut(button, { relatedTarget: document.body })
    fireEvent.focusIn(button)
    expect(view.getByRole('tooltip').textContent).toBe('Second')
    fireEvent.keyDown(window, { key: 'Escape' })
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
    fireEvent.mouseOver(button)
    expect((await view.findByRole('tooltip')).textContent).toBe('Second')
  })

  it('tracks removal after the active element is reparented', async () => {
    const view = render(
      <>
        <HoverTips />
        <div id="a" data-tooltip-delay="10">
          <button title="Movable">Move</button>
        </div>
        <div id="b" />
      </>,
    )
    const button = view.getByRole('button')
    fireEvent.mouseOver(button)
    await view.findByRole('tooltip')

    const dest = view.container.querySelector('#b')!
    dest.appendChild(button)
    await new Promise((resolve) => setTimeout(resolve, 10))
    dest.removeChild(button)
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
  })

  it('updates tooltip coordinates on position-only layout shifts and clamps horizontally', async () => {
    const origGetRect = HTMLElement.prototype.getBoundingClientRect
    const origInnerWidthDesc = Object.getOwnPropertyDescriptor(window, 'innerWidth')
    let buttonTop = 200
    HTMLElement.prototype.getBoundingClientRect = function () {
      if (this.getAttribute('role') === 'tooltip') {
        return {
          left: 0,
          right: 120,
          top: 0,
          bottom: 24,
          width: 120,
          height: 24,
          x: 0,
          y: 0,
          toJSON: () => {},
        } as DOMRect
      }
      if (this.tagName === 'BUTTON') {
        return {
          left: 10,
          right: 30,
          top: buttonTop,
          bottom: buttonTop + 24,
          width: 20,
          height: 24,
          x: 10,
          y: buttonTop,
          toJSON: () => {},
        } as DOMRect
      }
      return origGetRect.call(this)
    }
    Object.defineProperty(window, 'innerWidth', {
      configurable: true,
      value: 400,
    })
    try {
      const view = render(
        <>
          <HoverTips />
          <div data-tooltip-delay="10">
            <button title="Edge tip">Edge</button>
          </div>
        </>,
      )
      fireEvent.mouseOver(view.getByRole('button'))
      const tip = await view.findByRole('tooltip')
      // Clamped to MARGIN (8) + half width (60) = 68px.
      expect(tip.style.left).toBe('68px')
      expect(tip.style.top).toBe('170px')

      // Shift anchor downward without changing size or firing resize/scroll.
      buttonTop = 260
      await waitFor(() => expect(view.getByRole('tooltip').style.top).toBe('230px'))
    } finally {
      HTMLElement.prototype.getBoundingClientRect = origGetRect
      if (origInnerWidthDesc) Object.defineProperty(window, 'innerWidth', origInnerWidthDesc)
    }
  })

  it('skips adding a redundant aria-description when aria-label already equals title', () => {
    const view = render(
      <>
        <HoverTips />
        <button title="Delete" aria-label="Delete">
          <svg />
        </button>
      </>,
    )
    const button = view.getByRole('button')
    fireEvent.mouseOver(button)
    expect(button.getAttribute('aria-label')).toBe('Delete')
    expect(button.hasAttribute('aria-description')).toBe(false)
  })

  it('releases the active control when the pointer leaves and the window resizes', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title="Attach files">Attach</button>
        </div>
      </>,
    )
    const button = view.getByRole('button')
    fireEvent.mouseOver(button)
    await view.findByRole('tooltip')

    fireEvent.mouseOut(button, { relatedTarget: null })
    fireEvent(window, new Event('resize'))
    expect(view.queryByRole('tooltip')).toBeNull()
    expect(button.getAttribute('title')).toBe('Attach files')

    // Re-entering the same button schedules its tooltip again cleanly.
    fireEvent.mouseOver(button)
    expect((await view.findByRole('tooltip')).textContent).toBe('Attach files')
  })

  it('restores the surviving input source when the active element is removed', async () => {
    const tree = (showB: boolean) => (
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title="First">A</button>
          {showB && <button title="Second">B</button>}
        </div>
      </>
    )
    const view = render(tree(true))
    const [a, b] = view.getAllByRole('button')
    allowFocusVisible(a)

    fireEvent.focusIn(a)
    expect(view.getByRole('tooltip').textContent).toBe('First')
    fireEvent.mouseOver(b)
    expect((await view.findByRole('tooltip')).textContent).toBe('Second')

    await act(async () => view.rerender(tree(false)))
    await waitFor(() => expect(view.getByRole('tooltip').textContent).toBe('First'))
  })

  it('does not overwrite an explicit empty title set synchronously before switching controls', () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title="First">A</button>
          <button title="Second">B</button>
        </div>
      </>,
    )
    const [a, b] = view.getAllByRole('button')
    fireEvent.mouseOver(a)
    a.setAttribute('title', '')
    fireEvent.mouseOver(b)
    expect(a.getAttribute('title')).toBe('')
  })

  it('keeps maxHeight applied across consecutive oversized titles and clears it when unconstrained', async () => {
    const origGetRect = HTMLElement.prototype.getBoundingClientRect
    let tipHeight = 300
    HTMLElement.prototype.getBoundingClientRect = function () {
      if (this.getAttribute('role') === 'tooltip') {
        return {
          left: 0,
          right: 120,
          top: 0,
          bottom: tipHeight,
          width: 120,
          height: tipHeight,
          x: 0,
          y: 0,
          toJSON: () => {},
        } as DOMRect
      }
      if (this.tagName === 'BUTTON') {
        return {
          left: 100,
          right: 140,
          top: 100,
          bottom: 130,
          width: 40,
          height: 30,
          x: 100,
          y: 100,
          toJSON: () => {},
        } as DOMRect
      }
      return origGetRect.call(this)
    }
    const origInnerHeightDesc = Object.getOwnPropertyDescriptor(window, 'innerHeight')
    Object.defineProperty(window, 'innerHeight', {
      configurable: true,
      value: 250,
    })

    try {
      const tree = (title: string) => (
        <>
          <HoverTips />
          <div data-tooltip-delay="10">
            <button title={title}>Sig</button>
          </div>
        </>
      )
      const view = render(tree('Oversized 1'))
      const button = view.getByRole('button')

      fireEvent.mouseOver(button)
      const tip = await view.findByRole('tooltip')
      // Above: 100 - 6 - 8 = 86; Below: 250 - 130 - 6 - 8 = 106 -> placed below with maxHeight 106px.
      expect(tip.style.maxHeight).toBe('106px')

      // Updating to another oversized title must keep maxHeight = 106px (not drop it!).
      view.rerender(tree('Oversized 2'))
      await waitFor(() => expect(view.getByRole('tooltip').textContent).toBe('Oversized 2'))
      expect(view.getByRole('tooltip').style.maxHeight).toBe('106px')

      // Shrinking to a short title that fits removes the maxHeight cap.
      tipHeight = 24
      view.rerender(tree('Short'))
      await waitFor(() => expect(view.getByRole('tooltip').textContent).toBe('Short'))
      expect(view.getByRole('tooltip').style.maxHeight).toBe('')
    } finally {
      HTMLElement.prototype.getBoundingClientRect = origGetRect
      if (origInnerHeightDesc) Object.defineProperty(window, 'innerHeight', origInnerHeightDesc)
    }
  })

  it('recovers mouse hover immediately after touch input via pointerover', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title="Touch then mouse">Go</button>
        </div>
      </>,
    )
    const button = view.getByRole('button')
    const touchDown = new Event('pointerdown', { bubbles: true })
    Object.defineProperty(touchDown, 'pointerType', { value: 'touch' })
    button.dispatchEvent(touchDown)

    // Mouse enters: pointerover updates pointerType before mouseover fires.
    const mouseOverPtr = new Event('pointerover', { bubbles: true })
    Object.defineProperty(mouseOverPtr, 'pointerType', { value: 'mouse' })
    button.dispatchEvent(mouseOverPtr)
    fireEvent.mouseOver(button)

    expect((await view.findByRole('tooltip')).textContent).toBe('Touch then mouse')
  })

  it('leaves a description React sets while the title is held to React', async () => {
    const tree = (title: string, description?: string) => (
      <>
        <HoverTips />
        <button title={title} aria-description={description}>
          Signature
        </button>
      </>
    )
    const view = render(tree('Choose a signature'))
    const button = view.getByRole('button')
    fireEvent.mouseOver(button)
    expect(button.getAttribute('aria-description')).toBe('Choose a signature')

    view.rerender(tree('Signature: Work', 'Me at work'))
    await waitFor(() => expect(button.getAttribute('title')).toBe(''))
    expect(button.getAttribute('aria-description')).toBe('Me at work')
    fireEvent.mouseOut(button, { relatedTarget: document.body })
    expect(button.getAttribute('aria-description')).toBe('Me at work')
  })

  it('handles tooltips inside portals mounted under document.body', async () => {
    const view = render(
      <>
        <HoverTips />
        {createPortal(
          <div role="dialog" data-tooltip-delay="10">
            <button title="Close dialog">X</button>
          </div>,
          document.body,
        )}
      </>,
    )
    const button = view.getByRole('button', { name: 'X' })
    fireEvent.mouseOver(button)
    expect((await view.findByRole('tooltip')).textContent).toBe('Close dialog')
  })

  it.each([
    ['explicit empty title=""', <button title="">Target</button>, ''],
    [
      'disabled button',
      <button disabled title="Disabled tip">
        Target
      </button>,
      'Disabled tip',
    ],
    [
      'contenteditable',
      <div contentEditable suppressContentEditableWarning>
        <span title="Editor tip">Target</span>
      </div>,
      'Editor tip',
    ],
    [
      'contenteditable="plaintext-only"',
      <div contentEditable="plaintext-only" suppressContentEditableWarning>
        <span title="Plain tip">Target</span>
      </div>,
      'Plain tip',
    ],
    [
      'ProseMirror',
      <div className="ProseMirror">
        <span title="PM tip">Target</span>
      </div>,
      'PM tip',
    ],
    [
      'data-no-hover-tip',
      <div data-no-hover-tip>
        <button title="Opted out">Target</button>
      </div>,
      'Opted out',
    ],
  ])('ignores excluded element: %s', async (_label, node, expectedTitle) => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10" title="Outer title">
          {node}
        </div>
      </>,
    )
    const target = view.getByText('Target')
    fireEvent.mouseOver(target)
    await new Promise((resolve) => setTimeout(resolve, 35))
    expect(view.queryByRole('tooltip')).toBeNull()
    expect(target.getAttribute('title')).toBe(expectedTitle)
  })

  it('ignores iframe elements', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <iframe title="Message body" />
        </div>
      </>,
    )
    const iframe = view.container.querySelector('iframe')!
    fireEvent.mouseOver(iframe)
    await new Promise((resolve) => setTimeout(resolve, 35))
    expect(view.queryByRole('tooltip')).toBeNull()
    expect(iframe.getAttribute('title')).toBe('Message body')
  })

  it('does not show a pending hover tip after the pointer returns to an Escape-dismissed focus', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="20">
          <button title="Save draft">Save</button>
        </div>
      </>,
    )
    const button = view.getByRole('button')
    allowFocusVisible(button)
    fireEvent.focusIn(button)
    expect(view.getByRole('tooltip').textContent).toBe('Save draft')
    fireEvent.keyDown(window, { key: 'Escape' })
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())

    // A brief hover starts the pointer timer; leaving hands back to the dismissed focus.
    fireEvent.mouseOver(button)
    fireEvent.mouseOut(button, { relatedTarget: document.body })
    await new Promise((resolve) => setTimeout(resolve, 60))
    expect(view.queryByRole('tooltip')).toBeNull()
  })

  it('keeps a focus tip through a scroll but dismisses a hover tip', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title="Focused">A</button>
          <button title="Hovered">B</button>
        </div>
      </>,
    )
    const [a, b] = view.getAllByRole('button')
    allowFocusVisible(a)
    fireEvent.focusIn(a)
    expect(view.getByRole('tooltip').textContent).toBe('Focused')
    fireEvent.scroll(window)
    expect(view.getByRole('tooltip').textContent).toBe('Focused')

    fireEvent.focusOut(a, { relatedTarget: document.body })
    fireEvent.mouseOver(b)
    expect((await view.findByRole('tooltip')).textContent).toBe('Hovered')
    fireEvent.scroll(window)
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
  })

  it('cancels a pending hover tip on Escape', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="20">
          <button title="Attach files">Attach</button>
        </div>
      </>,
    )
    fireEvent.mouseOver(view.getByRole('button'))
    fireEvent.keyDown(window, { key: 'Escape' })
    await new Promise((resolve) => setTimeout(resolve, 60))
    expect(view.queryByRole('tooltip')).toBeNull()
  })

  it('does not bring back the tip of a focused control that is out of sight', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title="Focused row">A</button>
          <button title="Other">B</button>
        </div>
      </>,
    )
    const [a, b] = view.getAllByRole('button')
    allowFocusVisible(a)
    fireEvent.focusIn(a)
    expect(view.getByRole('tooltip').textContent).toBe('Focused row')

    // A scrolls out of view while B is hovered; leaving B must not restore A's tip.
    fireEvent.mouseOver(b)
    expect((await view.findByRole('tooltip')).textContent).toBe('Other')
    const origRect = a.getBoundingClientRect
    a.getBoundingClientRect = () =>
      ({
        left: 0,
        right: 10,
        top: -100,
        bottom: -80,
        width: 10,
        height: 20,
        x: 0,
        y: -100,
        toJSON: () => {},
      }) as DOMRect
    try {
      fireEvent.mouseOut(b, { relatedTarget: document.body })
      expect(view.queryByRole('tooltip')).toBeNull()

      // Scrolling it back into view brings the tip back.
      a.getBoundingClientRect = origRect
      fireEvent.scroll(window)
      expect(view.getByRole('tooltip').textContent).toBe('Focused row')
    } finally {
      a.getBoundingClientRect = origRect
    }
  })

  it('keeps a hover tip when an unrelated pane scrolls', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title="Thread list action">A</button>
        </div>
        <div data-testid="pane" />
      </>,
    )
    fireEvent.mouseOver(view.getByRole('button'))
    await view.findByRole('tooltip')
    fireEvent.scroll(view.getByTestId('pane'))
    await new Promise((resolve) => setTimeout(resolve, 30))
    expect(view.getByRole('tooltip').textContent).toBe('Thread list action')

    fireEvent.scroll(view.getByRole('button').parentElement!)
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
  })

  it('moves a tip placed at the pointer along a tall control', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <div data-testid="handle" title="Drag to resize" />
        </div>
      </>,
    )
    const handle = view.getByTestId('handle')
    handle.getBoundingClientRect = () =>
      ({ left: 300, right: 304, top: 0, bottom: 700, width: 4, height: 700, x: 300, y: 0, toJSON: () => {} }) as DOMRect
    fireEvent.mouseOver(handle, { clientX: 302, clientY: 600 })
    const tip = await view.findByRole('tooltip')
    await waitFor(() => expect(tip.style.visibility).toBe('visible'))
    const firstTop = parseFloat(tip.style.top)

    fireEvent.mouseMove(handle, { clientX: 302, clientY: 200 })
    await waitFor(() => expect(parseFloat(view.getByRole('tooltip').style.top)).toBeLessThan(firstTop - 300))
  })

  it('shows a focus tip over a control taller than the window', async () => {
    const view = render(
      <>
        <HoverTips />
        <button title="All-day planning">Event</button>
      </>,
    )
    const button = view.getByRole('button')
    button.getBoundingClientRect = () =>
      ({
        left: 100,
        right: 200,
        top: -50,
        bottom: window.innerHeight + 50,
        width: 100,
        height: window.innerHeight + 100,
        x: 100,
        y: -50,
        toJSON: () => {},
      }) as DOMRect
    allowFocusVisible(button)
    fireEvent.focusIn(button)
    const tip = view.getByRole('tooltip')
    await waitFor(() => expect(tip.style.visibility).toBe('visible'))
    expect(tip.style.maxHeight).not.toBe('0px')
    expect(parseFloat(tip.style.top)).toBeGreaterThanOrEqual(8)
  })

  it('re-places a visible tip from the pointer when hover takes over from focus on a wide control', async () => {
    const view = render(
      <>
        <HoverTips />
        <button title="Thread row">Row</button>
      </>,
    )
    const button = view.getByRole('button')
    button.getBoundingClientRect = () =>
      ({
        left: 0,
        right: 800,
        top: 300,
        bottom: 330,
        width: 800,
        height: 30,
        x: 0,
        y: 300,
        toJSON: () => {},
      }) as DOMRect
    allowFocusVisible(button)
    fireEvent.focusIn(button)
    const tip = view.getByRole('tooltip')
    await waitFor(() => expect(tip.style.visibility).toBe('visible'))
    expect(parseFloat(tip.style.left)).toBe(400)

    fireEvent.mouseOver(button, { clientX: 650, clientY: 315 })
    await waitFor(() => expect(parseFloat(view.getByRole('tooltip').style.left)).toBe(650))
  })

  it('shows a tip below a wide row hovered at the pointer, and above a small control', async () => {
    const view = render(
      <>
        <HoverTips />
        <div data-tooltip-delay="10">
          <div data-testid="row" title="Thread row" />
          <button title="Archive">A</button>
        </div>
      </>,
    )
    const row = view.getByTestId('row')
    row.getBoundingClientRect = () =>
      ({
        left: 0,
        right: 800,
        top: 300,
        bottom: 360,
        width: 800,
        height: 60,
        x: 0,
        y: 300,
        toJSON: () => {},
      }) as DOMRect
    fireEvent.mouseOver(row, { clientX: 400, clientY: 320 })
    const tip = await view.findByRole('tooltip')
    await waitFor(() => expect(tip.style.visibility).toBe('visible'))
    expect(parseFloat(tip.style.top)).toBe(366)

    fireEvent.mouseOut(row, { relatedTarget: document.body })
    const button = view.getByRole('button')
    button.getBoundingClientRect = () =>
      ({
        left: 100,
        right: 124,
        top: 300,
        bottom: 324,
        width: 24,
        height: 24,
        x: 100,
        y: 300,
        toJSON: () => {},
      }) as DOMRect
    fireEvent.mouseOver(button, { clientX: 110, clientY: 310 })
    await waitFor(() => expect(view.getByRole('tooltip').textContent).toBe('Archive'))
    await waitFor(() => expect(parseFloat(view.getByRole('tooltip').style.top)).toBeLessThan(300))
  })

  it('shows a tip beside a control in a side marked right', async () => {
    const view = render(
      <>
        <HoverTips />
        <aside data-tooltip-side="right" data-tooltip-delay="10">
          <button title="Local Folders">L</button>
        </aside>
      </>,
    )
    const button = view.getByRole('button')
    button.getBoundingClientRect = () =>
      ({
        left: 10,
        right: 50,
        top: 100,
        bottom: 140,
        width: 40,
        height: 40,
        x: 10,
        y: 100,
        toJSON: () => {},
      }) as DOMRect
    fireEvent.mouseOver(button)
    const tip = await view.findByRole('tooltip')
    await waitFor(() => expect(tip.style.visibility).toBe('visible'))
    const box = tip.getBoundingClientRect()
    expect(parseFloat(tip.style.left)).toBe(56 + box.width / 2)
    expect(parseFloat(tip.style.top)).toBe(Math.max(8, 120 - box.height / 2))
  })

  it('keeps a right tip its gap from the marked tile, not the rail-wide item or its badge', async () => {
    const view = render(
      <>
        <HoverTips />
        <aside data-tooltip-side="right" data-tooltip-delay="10">
          <div data-testid="item" title="Local Folders">
            <span data-testid="icon" data-tooltip-anchor />
            <span data-testid="badge" />
          </div>
        </aside>
      </>,
    )
    const item = view.getByTestId('item')
    item.getBoundingClientRect = () =>
      ({ left: 0, right: 60, top: 100, bottom: 140, width: 60, height: 40, x: 0, y: 100, toJSON: () => {} }) as DOMRect
    view.getByTestId('icon').getBoundingClientRect = () =>
      ({
        left: 10,
        right: 50,
        top: 100,
        bottom: 140,
        width: 40,
        height: 40,
        x: 10,
        y: 100,
        toJSON: () => {},
      }) as DOMRect
    view.getByTestId('badge').getBoundingClientRect = () =>
      ({ left: 38, right: 56, top: 96, bottom: 114, width: 18, height: 18, x: 38, y: 96, toJSON: () => {} }) as DOMRect
    fireEvent.mouseOver(item)
    const tip = await view.findByRole('tooltip')
    await waitFor(() => expect(tip.style.visibility).toBe('visible'))
    expect(parseFloat(tip.style.left)).toBe(56 + tip.getBoundingClientRect().width / 2)
  })

  it('dismisses the tooltip on Escape and still lets the Escape layer underneath close', async () => {
    const onDialogEscape = mock(() => {})
    function DialogHost() {
      useEscapeKey(onDialogEscape, true)
      return (
        <div data-tooltip-delay="10">
          <button title="Info action">Action</button>
        </div>
      )
    }
    const view = render(
      <>
        <HoverTips />
        <DialogHost />
      </>,
    )
    fireEvent.mouseOver(view.getByRole('button'))
    await view.findByRole('tooltip')

    fireEvent.keyDown(window, { key: 'Escape' })
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
    expect(onDialogEscape).toHaveBeenCalledTimes(1)
  })

  it('works cleanly under StrictMode and restores held attributes on unmount', async () => {
    const view = render(
      <StrictMode>
        <HoverTips />
        <div data-tooltip-delay="10">
          <button title="Strict tip">Send</button>
        </div>
      </StrictMode>,
    )
    const button = view.getByRole('button')
    fireEvent.mouseOver(button)
    expect((await view.findAllByRole('tooltip')).length).toBe(1)
    expect(view.getByRole('tooltip').textContent).toBe('Strict tip')

    view.unmount()
    expect(button.getAttribute('title')).toBe('Strict tip')
  })
})
