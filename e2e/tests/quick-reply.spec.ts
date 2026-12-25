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

test('schedules a reply from the + menu', async ({ page }) => {
  const { messages } = await openThread(page, SUBJECTS.quickReply, { markAsReadAfter: 0, fullMessages: false })
  const before = await messages.count()
  const token = `later-${Date.now()}`

  const composer = page.getByPlaceholder('Write a message...')
  await composer.fill(`See you next week. ${token}`)
  const footer = page.locator('footer').filter({ has: composer })
  await footer.getByTitle('More actions').click()
  await page.getByRole('button', { name: 'Send later' }).click()
  await page.getByRole('button', { name: /^Tomorrow morning/ }).click()

  // It waits under Scheduled, not in the conversation, and nothing is sent.
  await expect(page.getByText('Message scheduled')).toBeVisible()
  await expect(composer).toHaveValue('')
  await expect(messages).toHaveCount(before)
  expect(await withImap(imapPort(), BOB, (imap) => imap.search('INBOX', `BODY "${token}"`))).toHaveLength(0)
  await page.getByRole('button', { name: /^Scheduled/ }).click()
  await expect(page.getByText(`Re: ${SUBJECTS.quickReply}`).first()).toBeVisible()
})
