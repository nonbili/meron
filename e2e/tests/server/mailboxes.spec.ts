// Mailboxes a user adds to the one they sign in with. The gateway checks and
// keeps their passwords, and runs the user's worker anew with the new list.
import { expect, test, type Page } from '@playwright/test'
import { SUBJECTS } from '../../seed'
import { modKey } from '../../support/app'
import { imapPort, withImap } from '../../support/imap'
import { TEST_PASSWORD } from '../../support/mailServer'
import { BOB, STUDIO, message } from '../../support/messages'
import { signIn, signedOut } from '../../support/signIn'

test.use(signedOut)

async function openSettings(page: Page) {
  await page.keyboard.press(`${modKey()}+,`)
  const settings = page.getByRole('dialog', { name: 'Settings' })
  await expect(settings).toBeVisible()
  return settings
}

test('adds a second mailbox, shows its mail and removes it', async ({ page }) => {
  await signIn(page, BOB)
  await expect(page.getByText(SUBJECTS.bobs).first()).toBeVisible()
  await expect(page.getByText(SUBJECTS.studio)).toHaveCount(0)

  let settings = await openSettings(page)
  await settings.getByTitle('Add account').first().click()
  const dialog = page.getByRole('dialog', { name: 'Add Account' })
  await dialog.getByLabel('Email Address').fill(STUDIO)
  const password = dialog.locator('input[type=password]')
  await password.fill('not the password')
  await dialog.getByRole('button', { name: 'Save Account' }).click()
  await expect(dialog.getByText('Wrong email or password.')).toBeVisible()
  await password.fill(TEST_PASSWORD)
  await dialog.getByRole('button', { name: 'Save Account' }).click()
  await expect(dialog).toHaveCount(0)
  await expect(settings.getByTitle(STUDIO)).toBeVisible()

  // Both mailboxes' mail, also in a page opened afresh, from one list.
  await page.reload()
  await page.getByRole('button', { name: /^Show unified inbox/ }).click()
  await expect(page.getByText(SUBJECTS.studio).first()).toBeVisible({ timeout: 20_000 })
  await expect(page.getByText(SUBJECTS.bobs).first()).toBeVisible()

  // The gateway watches the new mailbox too: before the page's first poll, a
  // minute after it opened.
  const subject = `Glaze delivery ${Date.now()}`
  await withImap(imapPort(), STUDIO, (imap) => imap.append('INBOX', message({ subject, to: STUDIO, text: 'By noon.' })))
  await expect(page.getByText(subject).first()).toBeVisible({ timeout: 25_000 })

  settings = await openSettings(page)
  await settings.getByTitle(STUDIO).click()
  await settings.getByRole('button', { name: 'Remove account' }).click()
  await page.getByRole('button', { name: 'Remove', exact: true }).click()
  await expect(settings.getByTitle(STUDIO)).toHaveCount(0)

  await page.reload()
  await expect(page.getByText(SUBJECTS.bobs).first()).toBeVisible({ timeout: 20_000 })
  await expect(page.getByText(SUBJECTS.studio)).toHaveCount(0)
  await expect(page.getByText(subject)).toHaveCount(0)
  // Only from Meron: the mail is still on its server.
  expect(await withImap(imapPort(), STUDIO, (imap) => imap.search('INBOX', 'ALL'))).toHaveLength(2)
})
