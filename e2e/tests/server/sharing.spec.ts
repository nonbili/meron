// Two people in one mailbox: its owner lets the other in with a link, each
// sees at once what the other does, and the other loses it when taken out.
import { expect, test, type Page } from '@playwright/test'
import { modKey } from '../../support/app'
import { imapPort, withImap } from '../../support/imap'
import { SUPPORT, message } from '../../support/messages'
import { connectFirstMailbox, signInAtProvider, signedOut } from '../../support/signIn'

test.use({ ...signedOut, baseURL: process.env.MERON_E2E_OIDC_BASE_URL })

async function openMailboxSettings(page: Page) {
  await page.keyboard.press(`${modKey()}+,`)
  const settings = page.getByRole('dialog', { name: 'Settings' })
  await settings.getByTitle(SUPPORT).click()
  return settings
}

test('shares a mailbox by a link, and takes it back', async ({ page, browser, baseURL }) => {
  // Two sign-ins and two first syncs.
  test.setTimeout(120_000)
  const run = Date.now()
  const [dana, erin] = [`dana-${run}@example.com`, `erin-${run}@example.com`]
  const [first, second] = [`Broken lamp ${run}`, `Late parcel ${run}`]
  await withImap(imapPort(), SUPPORT, async (imap) => {
    for (const subject of [first, second]) {
      await imap.append('INBOX', message({ subject, to: SUPPORT, text: 'Can you help?' }))
    }
  })
  await signInAtProvider(page, dana)
  await connectFirstMailbox(page, SUPPORT)
  await expect(page.getByText(first).first()).toBeVisible({ timeout: 20_000 })

  let settings = await openMailboxSettings(page)
  await settings.getByRole('button', { name: 'Share', exact: true }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Share', exact: true }).click()
  await settings.getByRole('button', { name: 'Create link' }).click()
  const link = await settings.getByLabel('Invite someone').inputValue()
  expect(link).toContain(`${baseURL}/join/`)
  await page.keyboard.press('Escape')

  // Opened signed out, the link is still there after signing in.
  const context = await browser.newContext({ ...signedOut, baseURL })
  const other = await context.newPage()
  await signInAtProvider(other, erin, link)
  const offer = other.getByRole('alertdialog', { name: `Join ${SUPPORT}?` })
  await expect(offer).toContainText(dana)
  await offer.getByRole('button', { name: 'Join' }).click()
  await expect(other.getByText(first).first()).toBeVisible({ timeout: 30_000 })
  expect(other.url()).not.toContain('join')

  // Read by one, read for the other: well before the page's next poll.
  const row = (on: Page, subject: string) => on.locator('[data-thread-row]').filter({ hasText: subject }).first()
  const unread = row(page, second).locator('.bg-unread-bg')
  await expect(unread).toHaveCount(1)
  await row(other, second).click()
  await expect(unread).toHaveCount(0, { timeout: 20_000 })
  await other.keyboard.press('e')
  await expect(page.getByText(second)).toHaveCount(0, { timeout: 20_000 })

  settings = await openMailboxSettings(other)
  await expect(settings.getByRole('button', { name: 'Leave mailbox' })).toBeVisible()
  await expect(settings.getByRole('button', { name: 'Create link' })).toHaveCount(0)
  await expect(settings.getByText('Server settings')).toHaveCount(0)
  await other.keyboard.press('Escape')

  settings = await openMailboxSettings(page)
  await expect(settings.getByText(erin)).toBeVisible()
  await settings.getByRole('button', { name: 'Remove', exact: true }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Remove' }).click()
  await expect(settings.getByText(erin)).toHaveCount(0)
  await expect(other.getByText(first)).toHaveCount(0, { timeout: 20_000 })
  await expect(other.getByText('Connect a Mail Account')).toBeVisible()
  await expect(page.getByText(first).first()).toBeAttached()
  await context.close()
})
