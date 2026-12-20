// A long message in a chat bubble folds to its first lines, and unfolds in
// place so the conversation scrolls through it like a long page.
import { expect, test, type Locator } from '@playwright/test'
import { offsetInView, openThread, wheel } from '../support/app'
import { SUBJECTS } from '../seed'

/** How far the composer reaches up over the bottom of the conversation. */
function composerOverlap(scroller: Locator) {
  return scroller.evaluate((s) => parseFloat(getComputedStyle(s).getPropertyValue('--me-composer-overlap')) || 0)
}

test('folds a long message, unfolds it in place and folds it again', async ({ page }) => {
  const { scroller, messages } = await openThread(page, SUBJECTS.longMessage, {
    markAsReadAfter: 1,
    fullMessages: false,
  })
  const message = messages.first()
  const unfold = message.getByRole('button', { name: /more lines/ })
  await expect(unfold).toBeVisible()
  const folded = await offsetInView(scroller, message)
  expect(folded.bottom).toBeLessThan(folded.viewHeight)
  await page.screenshot({ path: 'test-results/long-message-1-folded.png' })

  // Unfolded, it grows past the view from where it was: its start stays put.
  await unfold.click()
  const showLess = message.getByRole('button', { name: 'Show less' })
  await expect(showLess).toBeVisible()
  await expect
    .poll(async () => {
      const { top, bottom, viewHeight } = await offsetInView(scroller, message)
      return Math.abs(top - folded.top) < 2 && bottom > viewHeight
    })
    .toBe(true)
  await page.screenshot({ path: 'test-results/long-message-2-unfolded.png' })

  // Partway through, folding it again is still at hand, just above the composer.
  await wheel(page, scroller, 900)
  await page.waitForTimeout(500)
  const { bottom: buttonBottom, viewHeight } = await offsetInView(scroller, showLess)
  const composerTop = viewHeight - (await composerOverlap(scroller))
  expect(buttonBottom).toBeLessThanOrEqual(composerTop)
  expect(buttonBottom).toBeGreaterThan(composerTop - 24)
  await page.screenshot({ path: 'test-results/long-message-3-scrolled.png' })

  // Folding it brings it back into view rather than leaving the reader below it.
  await showLess.click()
  await expect(unfold).toBeVisible()
  await expect(unfold).toBeInViewport()
  await page.screenshot({ path: 'test-results/long-message-4-refolded.png' })
})

test('folds a long HTML message and unfolds it in place', async ({ page }) => {
  const { scroller, messages } = await openThread(page, SUBJECTS.longNewsletter, {
    markAsReadAfter: 1,
    fullMessages: false,
  })
  const message = messages.first()
  const unfold = message.getByRole('button', { name: /more lines/ })
  await expect(unfold).toBeVisible()
  const folded = await offsetInView(scroller, message)
  await page.screenshot({ path: 'test-results/long-newsletter-1-folded.png' })

  await unfold.click()
  await expect(message.getByRole('button', { name: 'Show less' })).toBeVisible()
  await expect
    .poll(async () => {
      const { top, bottom, viewHeight } = await offsetInView(scroller, message)
      return Math.abs(top - folded.top) < 2 && bottom > viewHeight
    })
    .toBe(true)
  await page.screenshot({ path: 'test-results/long-newsletter-2-unfolded.png' })
})

test('unfolds a long message when a link below the fold takes keyboard focus', async ({ page }) => {
  const { scroller, messages } = await openThread(page, SUBJECTS.linkBelowFold, {
    markAsReadAfter: 1,
    fullMessages: false,
  })
  const message = messages.first()
  await expect(message.getByRole('button', { name: /more lines/ })).toBeVisible()

  // Focus lands on the hidden link: the mail opens to show it, from its start.
  await message.getByRole('link', { name: /books\.test/ }).focus()
  await expect(message.getByRole('button', { name: 'Show less' })).toBeVisible()
  const link = message.getByRole('link', { name: /books\.test/ })
  await expect
    .poll(async () => {
      const { top, bottom, viewHeight } = await offsetInView(scroller, link)
      return top >= 0 && bottom <= viewHeight
    })
    .toBe(true)
  // The body never scrolled inside itself, which would cut off its first lines.
  expect(await message.locator('.whitespace-pre-wrap').evaluate((box) => box.scrollTop)).toBe(0)
  await page.screenshot({ path: 'test-results/long-message-5-focus-below-fold.png' })
})
