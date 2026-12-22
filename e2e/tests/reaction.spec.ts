import { expect, test } from '@playwright/test'
import { openThread } from '../support/app'
import { imapPort, withImap } from '../support/imap'
import { ALICE, BOB } from '../support/messages'
import { SUBJECTS } from '../seed'

test('reacts to a message, unless undone, and shows it on that message', async ({ page }) => {
  const { messages } = await openThread(page, SUBJECTS.reaction, { markAsReadAfter: 0, fullMessages: false })
  await expect(messages).toHaveCount(1)
  const react = async (emoji: string) => {
    await messages.first().hover()
    await messages.first().getByRole('button', { name: 'React' }).click()
    await page.getByRole('button', { name: `React ${emoji}` }).click()
  }
  const chip = (emoji: string) => messages.first().getByRole('img', { name: `${emoji} You` })

  await react('🎉')
  await expect(chip('🎉')).toBeVisible()
  await page.getByRole('button', { name: 'Undo' }).click()
  await expect(chip('🎉')).toHaveCount(0)

  await react('👍')
  await expect(chip('👍')).toBeVisible()

  // Delivered to Bob as a reaction, and a copy kept in Alice's Sent folder.
  const search = `SUBJECT "Re: ${SUBJECTS.reaction}"`
  await expect
    .poll(() => withImap(imapPort(), BOB, (imap) => imap.search('INBOX', search)), { timeout: 30_000 })
    .toHaveLength(1)
  await expect
    .poll(() => withImap(imapPort(), ALICE, (imap) => imap.search('Sent', search)), { timeout: 30_000 })
    .toHaveLength(1)

  // Read back from Sent, it stays on its message rather than joining the
  // conversation as one.
  await openThread(page, SUBJECTS.reaction, { markAsReadAfter: 0, fullMessages: false })
  await expect(chip('👍')).toBeVisible()
  await expect(messages).toHaveCount(1)

  // Any other emoji is a search away.
  await messages.first().hover()
  await messages.first().getByRole('button', { name: 'React' }).click()
  await page.getByRole('button', { name: 'More emoji' }).click()
  await page.getByRole('textbox', { name: 'Search emoji' }).fill('rowing')
  await page.getByRole('button', { name: 'React 🚣', exact: true }).click()
  await expect(chip('🚣')).toBeVisible()
  await page.getByRole('button', { name: 'Undo' }).click()

  // Archived before the undo has passed, it is sent all the same.
  await react('🎉')
  await page.locator('.message-scroll').hover()
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Archive' }).first().click()
  await expect
    .poll(() => withImap(imapPort(), ALICE, (imap) => imap.search('Archive', `SUBJECT "${SUBJECTS.reaction}"`)))
    .not.toHaveLength(0)
  await expect
    .poll(() => withImap(imapPort(), BOB, (imap) => imap.search('INBOX', search)), { timeout: 30_000 })
    .toHaveLength(2)
})
