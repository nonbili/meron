import { afterEach, expect, it, mock } from 'bun:test'
import { cleanup, fireEvent, render } from '@testing-library/react'
import { settings$ } from '../../states/settings'
import { RemoteContentButton } from './RemoteContentButton'
import { ConversationHoldContext } from './useConversationScroll'

afterEach(() => {
  cleanup()
  settings$.remoteImageSenders.set([])
})

it('adds the sender of an already-visible message and marks the sender as allowed', () => {
  const view = render(
    <RemoteContentButton blocked={false} allowed hiddenRemoteCount={0} senderAddress="News@Example.com" />,
  )
  fireEvent.click(view.getByRole('button', { name: 'Remote content allowed' }))
  fireEvent.click(view.getByRole('button', { name: /always allow from.*news@example.com/i }))

  expect(settings$.remoteImageSenders.peek()).toEqual(['news@example.com'])
  expect(view.getByRole('button', { name: 'Sender already allowed' }).hasAttribute('disabled')).toBe(true)
})

it('offers a one-time reveal even when blocked media was not detected', () => {
  const reveal = mock()
  const view = render(
    <RemoteContentButton blocked={false} canReveal hiddenRemoteCount={0} senderAddress="" onReveal={reveal} />,
  )
  fireEvent.click(view.getByRole('button', { name: 'No remote content detected' }))
  fireEvent.click(view.getByRole('button', { name: 'Show remote content' }))

  expect(reveal).toHaveBeenCalledTimes(1)
  expect(settings$.remoteImageSenders.peek()).toEqual([])
})

it('does not report remote content as allowed when there is nothing to reveal and the policy is off', () => {
  const view = render(<RemoteContentButton blocked={false} hiddenRemoteCount={0} senderAddress="news@example.com" />)
  expect(view.getByRole('button', { name: 'No remote content detected' })).toBeTruthy()
  expect(view.queryByRole('button', { name: 'Remote content allowed' })).toBeNull()
})

it('holds the message in place before showing its remote content or allowing its sender', () => {
  const hold = mock()
  const reveal = mock()
  const view = render(
    <ConversationHoldContext value={hold}>
      <RemoteContentButton
        messageId="m1"
        blocked
        hiddenRemoteCount={0}
        senderAddress="news@example.com"
        onReveal={() => {
          expect(hold).toHaveBeenCalledWith('m1')
          reveal()
        }}
      />
    </ConversationHoldContext>,
  )
  fireEvent.click(view.getByRole('button', { name: 'Remote content blocked' }))
  fireEvent.click(view.getByRole('button', { name: 'Show remote content' }))
  expect(reveal).toHaveBeenCalledTimes(1)

  fireEvent.click(view.getByRole('button', { name: 'Remote content blocked' }))
  fireEvent.click(view.getByRole('button', { name: /always allow from.*news@example.com/i }))
  expect(hold).toHaveBeenCalledTimes(2)
})
