import { expect, test } from '@playwright/test'
import { modKey } from '../support/app'
import { newMessage, startMessage, storedTabs } from '../support/compose'
import { imapPort, withImap } from '../support/imap'
import { ALICE } from '../support/messages'
import { signIn, signedOut } from '../support/signIn'

// Signing out ends the session, so these sign in for themselves rather than
// end the one the other tests share.
test.use(signedOut)

test('saves the drafts of every tab, then signs them all out', async ({ context, page }) => {
  await signIn(page)
  await newMessage(page).waitFor()
  await page.keyboard.press(`${modKey()}+,`)
  const signOut = page.getByRole('button', { name: 'Sign out', exact: true })
  await signOut.waitFor()

  // Another tab, writing a message.
  const other = await context.newPage()
  await other.goto('/')
  const token = `harbour-${Date.now()}`
  await startMessage(other, token)
  const session = await context.cookies()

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
  await expect(page.locator('input[type=password]')).toBeVisible()
  await context.addCookies(session)
  await page.goto('/')
  await page.waitForURL('**/sign-in')
})
