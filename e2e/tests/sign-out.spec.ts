import { expect, test, type Page } from '@playwright/test'
import { imapPort, withImap } from '../support/imap'
import { ALICE } from '../support/messages'
import { WEB_PASSWORD } from '../support/meronWeb'

// Signing out ends the session, so these sign in for themselves rather than
// end the one the other tests share.
test.use({ storageState: { cookies: [], origins: [] } })

async function signIn(page: Page) {
  await page.goto('/')
  await page.getByLabel('Password').fill(WEB_PASSWORD)
  await page.getByRole('button', { name: 'Sign in' }).click()
  await page.waitForURL((url) => url.pathname === '/')
}

const newMessage = (page: Page) => page.getByRole('button', { name: 'New message' }).first()

const storedTabs = (page: Page) => page.evaluate(() => localStorage.getItem('meron-compose-tabs'))

test('saves the drafts of every tab, then signs them all out', async ({ context, page }) => {
  await signIn(page)
  await newMessage(page).waitFor()
  // The test browser passes for Safari on a Mac.
  await page.keyboard.press('Meta+,')
  const signOut = page.getByRole('button', { name: 'Sign out', exact: true })
  await signOut.waitFor()

  // Another tab, writing a message.
  const other = await context.newPage()
  await other.goto('/')
  await newMessage(other).click()
  const token = `harbour-${Date.now()}`
  await other.getByPlaceholder('Subject').fill(token)
  await expect.poll(() => storedTabs(other)).toContain(token)
  const [session] = await context.cookies()

  await signOut.click()
  await page.waitForURL('**/sign-in')
  await other.waitForURL('**/sign-in')

  // Nothing of the message stays in the browser; it is in Drafts.
  expect(await storedTabs(page)).toBeNull()
  await expect
    .poll(() => withImap(imapPort(), ALICE, (imap) => imap.search('Drafts', `SUBJECT "${token}"`)), {
      timeout: 30_000,
    })
    .toHaveLength(1)

  // Back doesn't bring the mail back, nor does a copy of the cookie.
  await page.goBack()
  await page.waitForURL('**/sign-in')
  await expect(page.getByLabel('Password')).toBeVisible()
  await context.addCookies([session])
  await page.goto('/')
  await page.waitForURL('**/sign-in')
})
