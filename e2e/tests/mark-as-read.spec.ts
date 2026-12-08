import { expect, test, type Locator } from '@playwright/test'
import { offsetInView, openThread } from '../support/app'
import { SUBJECTS } from '../seed'

const DELAY_SECONDS = 3

async function expectMarkedAfterDelay(message: Locator, openedAt: number) {
  await expect(message).toHaveAttribute('data-unread', 'true')
  await expect(message).not.toHaveAttribute('data-unread', 'true', { timeout: (DELAY_SECONDS + 5) * 1000 })
  // Not marked as soon as it opened: the delay applied. Timed from before the
  // click, so a slow runner only makes this later, never a false failure.
  expect(Date.now() - openedAt).toBeGreaterThanOrEqual(DELAY_SECONDS * 1000)
}

// https://github.com/nonbili/meron/issues/253: with full messages, a message
// taller than the window opens at its top with its end below the view. With its
// remote pictures blocked, it has to be marked read once the delay is up,
// without the reader scrolling to its end.
test('full messages: marks a tall message read after the delay without scrolling to its end', async ({ page }) => {
  const { scroller, messages, openedAt } = await openThread(page, SUBJECTS.tallNewsletterFull, {
    markAsReadAfter: DELAY_SECONDS,
    fullMessages: true,
  })
  const message = messages.first()

  // The case the issue is about: the message's end is below the view.
  await expect
    .poll(async () => {
      const { bottom, viewHeight } = await offsetInView(scroller, message)
      return bottom > viewHeight
    })
    .toBe(true)

  await expectMarkedAfterDelay(message, openedAt)
})

test('capped bubbles: marks a tall message read after the delay', async ({ page }) => {
  const { messages, openedAt } = await openThread(page, SUBJECTS.tallNewsletterCapped, {
    markAsReadAfter: DELAY_SECONDS,
    fullMessages: false,
  })
  await expectMarkedAfterDelay(messages.first(), openedAt)
})
