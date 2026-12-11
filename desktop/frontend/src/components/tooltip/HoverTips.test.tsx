import { afterEach, describe, expect, it } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { HoverTips } from './HoverTips'

afterEach(cleanup)

describe('HoverTips', () => {
  it("shows a control's title quickly, holding the native one back until the pointer leaves", async () => {
    const view = render(
      <HoverTips>
        <button title={'Signature added\n\nMe'}>
          <svg />
        </button>
      </HoverTips>,
    )
    const button = view.getByRole('button')
    fireEvent.mouseOver(button.querySelector('svg')!)
    expect(button.hasAttribute('title')).toBe(false)
    expect((await view.findByRole('tooltip')).textContent).toBe('Signature added\n\nMe')

    fireEvent.mouseDown(button)
    expect(view.queryByRole('tooltip')).toBeNull()

    fireEvent.mouseLeave(view.container.firstChild as Element)
    expect(button.getAttribute('title')).toBe('Signature added\n\nMe')
  })

  it('keeps an icon-only control named while its title is held', () => {
    const view = render(
      <HoverTips>
        <button title="Attach files">
          <svg />
        </button>
        <button title="Send now" aria-label="Send">
          <svg />
        </button>
      </HoverTips>,
    )
    const [attach, send] = view.getAllByRole('button')
    fireEvent.mouseOver(attach)
    expect(view.getByRole('button', { name: 'Attach files' })).toBe(attach)
    fireEvent.mouseOver(send)
    expect(attach.hasAttribute('aria-label')).toBe(false)
    expect(send.getAttribute('aria-label')).toBe('Send')
    // Named already, it keeps its title as a description.
    expect(send.getAttribute('aria-description')).toBe('Send now')
    fireEvent.mouseLeave(view.container.firstChild as Element)
    expect(send.hasAttribute('aria-description')).toBe(false)
    expect(send.getAttribute('title')).toBe('Send now')
  })

  it('leaves the name of a control with visible text to that text', () => {
    const view = render(
      <HoverTips>
        <button title="Send as another address">me@example.com</button>
      </HoverTips>,
    )
    const from = view.getByRole('button')
    fireEvent.mouseOver(from)
    expect(from.hasAttribute('aria-label')).toBe(false)
    expect(from.getAttribute('aria-description')).toBe('Send as another address')
  })

  it('hides the tip when a control is activated from the keyboard', async () => {
    const view = render(
      <HoverTips>
        <button title="More send options">
          <svg />
        </button>
      </HoverTips>,
    )
    const button = view.getByRole('button')
    fireEvent.mouseOver(button)
    await view.findByRole('tooltip')
    fireEvent.click(button)
    expect(view.queryByRole('tooltip')).toBeNull()
  })

  it('follows a title that changes under the pointer, and goes with its control', async () => {
    const tree = (status: string | null) => <HoverTips>{status && <span title={status}>icon</span>}</HoverTips>
    const view = render(tree('Saving draft'))
    fireEvent.mouseOver(view.getByText('icon'))
    expect((await view.findByRole('tooltip')).textContent).toBe('Saving draft')

    view.rerender(tree('Saved to server'))
    await waitFor(() => expect(view.getByRole('tooltip').textContent).toBe('Saved to server'))
    expect(view.getByText('icon').hasAttribute('title')).toBe(false)

    await act(async () => view.rerender(tree(null)))
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
  })

  it('drops the tip when the pointer leaves its control within the footer, or the window resizes', async () => {
    const view = render(
      <HoverTips>
        <button title="Attach files">
          <svg />
        </button>
        <button disabled>Send</button>
      </HoverTips>,
    )
    const [attach, send] = view.getAllByRole('button')
    fireEvent.mouseOver(attach)
    await view.findByRole('tooltip')
    fireEvent.mouseOut(attach, { relatedTarget: send })
    expect(view.queryByRole('tooltip')).toBeNull()
    expect(attach.getAttribute('title')).toBe('Attach files')

    fireEvent.mouseOver(attach)
    await view.findByRole('tooltip')
    fireEvent.mouseOut(attach.querySelector('svg')!, { relatedTarget: attach })
    expect(view.getByRole('tooltip')).toBeTruthy()
    fireEvent(window, new Event('resize'))
    await waitFor(() => expect(view.queryByRole('tooltip')).toBeNull())
  })

  it('leaves a description React sets while the title is held to React', async () => {
    const tree = (title: string, description?: string) => (
      <HoverTips>
        <button title={title} aria-description={description}>
          Signature
        </button>
      </HoverTips>
    )
    const view = render(tree('Choose a signature'))
    const button = view.getByRole('button')
    fireEvent.mouseOver(button)
    expect(button.getAttribute('aria-description')).toBe('Choose a signature')

    view.rerender(tree('Signature: Work', 'Me at work'))
    await waitFor(() => expect(button.hasAttribute('title')).toBe(false))
    expect(button.getAttribute('aria-description')).toBe('Me at work')
    fireEvent.mouseLeave(view.container.firstChild as Element)
    expect(button.getAttribute('aria-description')).toBe('Me at work')
  })

  it('leaves controls without a title alone', async () => {
    const view = render(
      <HoverTips>
        <button>Send</button>
      </HoverTips>,
    )
    fireEvent.mouseOver(view.getByRole('button'))
    await new Promise((resolve) => setTimeout(resolve, 200))
    expect(view.queryByRole('tooltip')).toBeNull()
  })
})
