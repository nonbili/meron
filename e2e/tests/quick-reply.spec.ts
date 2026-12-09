import { expect, test } from '@playwright/test'
import { offsetInView, openThread } from '../support/app'
import { imapPort, withImap } from '../support/imap'
import { ALICE, BOB } from '../support/messages'
import { SUBJECTS } from '../seed'

test('sends a reply from quick reply and follows it into view', async ({ page }) => {
  const { scroller, messages } = await openThread(page, SUBJECTS.quickReply, { markAsReadAfter: 0, fullMessages: false })
  await expect(messages).toHaveCount(1)
  const token = `riverside-${Date.now()}`

  const composer = page.getByPlaceholder('Write a message...')
  await composer.fill(`Sounds good, see you at noon. ${token}`)
  await page.getByTitle(/^Send message/).click()

  // The reply joins the conversation, in view, and the composer is cleared.
  const sent = messages.filter({ hasText: token })
  await expect(sent).toHaveCount(1, { timeout: 30_000 })
  await expect(composer).toHaveValue('')
  await expect
    .poll(async () => {
      const { top, bottom, viewHeight } = await offsetInView(scroller, sent)
      return top >= 0 && bottom <= viewHeight
    })
    .toBe(true)

  // Delivered to Bob, and a copy kept in Alice's Sent folder.
  const search = `BODY "${token}"`
  await expect
    .poll(() => withImap(imapPort(), BOB, (imap) => imap.search('INBOX', search)), { timeout: 30_000 })
    .toHaveLength(1)
  await expect
    .poll(() => withImap(imapPort(), ALICE, (imap) => imap.search('Sent', search)), { timeout: 30_000 })
    .toHaveLength(1)
})
