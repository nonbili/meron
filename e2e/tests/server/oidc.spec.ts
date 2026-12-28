// A gateway whose users sign in at an OpenID Connect provider, on another site,
// and start with no mailbox.
import { expect, test } from '@playwright/test'
import { SUBJECTS } from '../../seed'
import { modKey } from '../../support/app'
import { imapPort, withImap } from '../../support/imap'
import { BOB, message } from '../../support/messages'
import { connectFirstMailbox, signInAtProvider, signedOut } from '../../support/signIn'

test.use({ ...signedOut, baseURL: process.env.MERON_E2E_OIDC_BASE_URL })

test('signs in at the provider, adds a mailbox, and finds it after signing in again', async ({ page }) => {
  const dana = `dana-${Date.now()}@example.com`
  await signInAtProvider(page, dana)
  // Nobody's mailbox but one they add.
  await expect(page.getByText('Connect a Mail Account')).toBeVisible()
  await connectFirstMailbox(page, BOB)
  await expect(page.getByText(SUBJECTS.bobs).first()).toBeVisible({ timeout: 20_000 })

  await page.keyboard.press(`${modKey()}+,`)
  await page.getByRole('button', { name: 'Sign out', exact: true }).click()
  await page.waitForURL('**/sign-in')

  // Someone else's account at the provider is someone else here.
  await signInAtProvider(page, 'erin@example.com')
  await expect(page.getByText('Connect a Mail Account')).toBeVisible()
  await expect(page.getByText(SUBJECTS.bobs)).toHaveCount(0)
  await page.getByRole('button', { name: 'Sign out', exact: true }).click()
  await page.waitForURL('**/sign-in')

  // The mailbox's password was kept, though the gateway was given none to
  // seal it with: mail that came since shows without asking for it.
  const subject = `Kiln rota ${Date.now()}`
  await withImap(imapPort(), BOB, (imap) => imap.append('INBOX', message({ subject, to: BOB, text: 'From Monday.' })))
  await signInAtProvider(page, dana)
  await expect(page.getByText(subject).first()).toBeVisible({ timeout: 25_000 })
})

test('says when the provider refused', async ({ context, page }) => {
  await page.goto('/sign-in')
  await page.getByRole('link', { name: 'Sign in' }).click()
  await page.getByRole('button', { name: 'Deny' }).click()
  await expect(page.getByRole('alert')).toHaveText('Signing in was cancelled or refused.')
  await expect(page.getByRole('link', { name: 'Sign in' })).toBeVisible()
  expect((await context.cookies()).map((cookie) => cookie.name)).toEqual([])
})
