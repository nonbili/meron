// Reading a conversation: where it opens, what gets marked read, and what the
// view does while mail changes under the reader.
import { expect, test } from '@playwright/test'
import { offsetInView, openThread, wheel } from '../support/app'
import { imapPort, withImap } from '../support/imap'
import { ALICE, message as rawMessage, paragraphs } from '../support/messages'
import { NEW_MAIL_THREAD, SUBJECTS } from '../seed'

test('opens on the first unread message and marks only what was read', async ({ page }) => {
  const { scroller, messages } = await openThread(page, SUBJECTS.firstUnread, { markAsReadAfter: 1, fullMessages: true })
  await expect(messages).toHaveCount(3)
  const [earlier, firstUnread, below] = [messages.nth(0), messages.nth(1), messages.nth(2)]

  // Anchored just below the top of the view, the read message above it.
  await expect
    .poll(async () => {
      const { top } = await offsetInView(scroller, firstUnread)
      return top >= 0 && top < 80 && (await offsetInView(scroller, earlier)).top < 0
    })
    .toBe(true)
  await expect(earlier).not.toHaveAttribute('data-unread', 'true')

  // The message on screen is marked once the delay is up; the one below it,
  // never scrolled to, stays unread.
  await expect(firstUnread).not.toHaveAttribute('data-unread', 'true', { timeout: 6000 })
  expect((await offsetInView(scroller, below)).top).toBeGreaterThan((await offsetInView(scroller, below)).viewHeight)
  await page.waitForTimeout(1500)
  await expect(below).toHaveAttribute('data-unread', 'true')
})

test('keeps a message marked unread while the reader is looking at it', async ({ page }) => {
  const subject = `SUBJECT "${SUBJECTS.heldUnread}"`
  const seenOnServer = () => withImap(imapPort(), ALICE, (imap) => imap.search('INBOX', `SEEN ${subject}`))
  // Marking at once: any check of the view would undo "mark as unread" straight away.
  const { messages } = await openThread(page, SUBJECTS.heldUnread, { markAsReadAfter: 0, fullMessages: true })
  const message = messages.first()
  await expect(message).not.toHaveAttribute('data-unread', 'true')
  // As a reader would, act once it has been marked read, not while that is still on its way.
  await expect.poll(seenOnServer, { timeout: 15_000 }).toHaveLength(1)

  await message.click({ button: 'right' })
  await page.getByText('Mark as unread', { exact: true }).click()
  await expect(message).toHaveAttribute('data-unread', 'true')
  await expect.poll(seenOnServer, { timeout: 15_000 }).toHaveLength(0)

  // Coming back to the window checks the view again, as scrolling would.
  await page.evaluate(() => window.dispatchEvent(new Event('focus')))
  await page.waitForTimeout(1000)
  await expect(message).toHaveAttribute('data-unread', 'true')
  expect(await seenOnServer()).toHaveLength(0)
})

test('keeps the reader in place when a reply arrives in the open thread', async ({ page }) => {
  const { scroller, messages } = await openThread(page, SUBJECTS.newMail, { markAsReadAfter: 1, fullMessages: true })
  await expect(messages).toHaveCount(NEW_MAIL_THREAD.length)

  // Partway up the thread, away from its newest message.
  await wheel(page, scroller, -1200)
  await page.waitForTimeout(500)
  const ids = await messages.evaluateAll((elements) => elements.map((element) => element.getAttribute('data-message-id')))
  let anchorId = ''
  for (const id of ids) {
    if ((await offsetInView(scroller, scroller.locator(`[data-message-id="${id}"]`))).bottom > 0) {
      anchorId = id!
      break
    }
  }
  const anchor = scroller.locator(`[data-message-id="${anchorId}"]`)
  const before = (await offsetInView(scroller, anchor)).top

  await withImap(imapPort(), ALICE, (imap) =>
    imap.append(
      'INBOX',
      rawMessage({
        subject: `Re: ${SUBJECTS.newMail}`,
        replyTo: NEW_MAIL_THREAD,
        text: paragraphs('A late garden note', 12),
      }),
    ),
  )

  // Synced while the thread is open, and added below where the reader is.
  await expect(messages).toHaveCount(NEW_MAIL_THREAD.length + 1, { timeout: 45_000 })
  const arrived = messages.last()
  await page.waitForTimeout(500)
  expect(Math.abs((await offsetInView(scroller, anchor)).top - before)).toBeLessThanOrEqual(2)

  // Out of view, the new message waits to be read.
  expect((await offsetInView(scroller, arrived)).top).toBeGreaterThan((await offsetInView(scroller, arrived)).viewHeight)
  await page.waitForTimeout(2000)
  await expect(arrived).toHaveAttribute('data-unread', 'true')
})

test('shows remote pictures without moving the message', async ({ page }) => {
  const { scroller, messages } = await openThread(page, SUBJECTS.remoteContent, { markAsReadAfter: -1, fullMessages: true })
  const message = messages.first()
  const blocked = message.getByRole('button', { name: 'Remote content blocked' })
  await expect(blocked).toBeVisible()
  await page.waitForTimeout(500)
  const before = await offsetInView(scroller, message)

  await blocked.click()
  await page.getByText(/^Show (remote content|images?|\d+ images)$/).click()
  await expect(blocked).toHaveCount(0)

  // Every picture loaded from the remote server.
  await expect
    .poll(async () => {
      const frame = await message.locator('iframe').elementHandle().then((handle) => handle?.contentFrame())
      if (!frame) return false
      // Showing the pictures reloads the frame, which can tear this down mid-call.
      return frame
        .evaluate(() => {
          const images = Array.from(document.images)
          return images.length === 4 && images.every((image) => image.complete && image.naturalWidth > 0)
        })
        .catch(() => false)
    }, { timeout: 15_000 })
    .toBe(true)

  // The message grew to fit them and stayed where it was.
  await expect.poll(async () => (await offsetInView(scroller, message)).height).toBeGreaterThan(before.height + 400)
  expect(Math.abs((await offsetInView(scroller, message)).top - before.top)).toBeLessThanOrEqual(2)
})
