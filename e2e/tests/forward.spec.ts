import { expect, test } from '@playwright/test'
import { openThread } from '../support/app'
import { imapPort, withImap } from '../support/imap'
import { ALICE, BOB } from '../support/messages'
import { SUBJECTS } from '../seed'

test('marks a message once it is forwarded, here and on the server', async ({ page }) => {
  const settings = { markAsReadAfter: 0, fullMessages: false }
  const { messages } = await openThread(page, SUBJECTS.forward, settings)
  const mark = messages.first().getByRole('img', { name: 'Forwarded' })
  await expect(mark).toHaveCount(0)

  await messages.first().hover()
  await messages.first().getByRole('button', { name: 'More message actions' }).click()
  await page.getByText('Forward', { exact: true }).last().click()
  await page.getByPlaceholder('recipient@example.com').first().fill(BOB)
  await page.getByTitle(/^Send \(/).click()
  await expect(mark).toBeVisible({ timeout: 30_000 })

  // The forward reached Bob, without saying which message it was made from.
  const forward = `SUBJECT "Fwd: ${SUBJECTS.forward}"`
  await expect
    .poll(() => withImap(imapPort(), BOB, (imap) => imap.search('INBOX', forward)), { timeout: 30_000 })
    .toHaveLength(1)
  expect(
    await withImap(imapPort(), BOB, (imap) => imap.search('INBOX', `${forward} HEADER X-Meron-Forwards ""`)),
  ).toHaveLength(0)
  // Other mail clients see the mark too.
  await expect
    .poll(() => withImap(imapPort(), ALICE, (imap) => imap.search('INBOX', 'KEYWORD $Forwarded')), { timeout: 30_000 })
    .toHaveLength(1)

  await openThread(page, SUBJECTS.forward, settings)
  await expect(mark).toBeVisible()
})
