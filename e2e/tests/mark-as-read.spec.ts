import { expect, test, type Locator, type Page } from '@playwright/test'
import { invoke } from '../support/app'
import { SUBJECTS } from '../seed'

const DELAY_SECONDS = 3

async function openWithSettings(page: Page, subject: string, fullMessages: boolean) {
  await page.goto('/')
  await invoke(page, 'app.prefsSet', { key: 'mark_as_read_after', value: DELAY_SECONDS })
  await invoke(page, 'app.prefsSet', { key: 'chat_full_messages', value: fullMessages })
  await page.reload()
  const thread = page.getByText(subject).first()
  await thread.waitFor()
  // Taken before the click, so the delay cannot have started earlier: no mark
  // can land sooner than this plus the delay.
  const openedAt = Date.now()
  await thread.click()
  const scroller = page.locator('.message-scroll')
  const bubble = scroller.locator('[data-message-id]').first()
  return { scroller, bubble, openedAt }
}

async function expectMarkedAfterDelay(bubble: Locator, openedAt: number) {
  await expect(bubble).toHaveAttribute('data-unread', 'true')
  await expect(bubble).not.toHaveAttribute('data-unread', 'true', { timeout: (DELAY_SECONDS + 5) * 1000 })
  // Not marked as soon as it opened: the delay applied. Timed from the click,
  // so a slow runner only makes this later, never a false failure.
  expect(Date.now() - openedAt).toBeGreaterThanOrEqual(DELAY_SECONDS * 1000)
}

// https://github.com/nonbili/meron/issues/253: with full messages, a message
// taller than the window opens at its top with its end below the view. With its
// remote pictures blocked, it has to be marked read once the delay is up,
// without the reader scrolling to its end.
test('full messages: marks a tall message read after the delay without scrolling to its end', async ({ page }) => {
  const { scroller, bubble, openedAt } = await openWithSettings(page, SUBJECTS.tallNewsletterFull, true)

  // The case the issue is about: the message's end is below the view.
  await expect
    .poll(async () => {
      const [message, view] = await Promise.all([bubble.boundingBox(), scroller.boundingBox()])
      return !!message && !!view && message.y + message.height > view.y + view.height
    })
    .toBe(true)

  await expectMarkedAfterDelay(bubble, openedAt)
})

test('capped bubbles: marks a tall message read after the delay', async ({ page }) => {
  const { bubble, openedAt } = await openWithSettings(page, SUBJECTS.tallNewsletterCapped, false)
  await expectMarkedAfterDelay(bubble, openedAt)
})
