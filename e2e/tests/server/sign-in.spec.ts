// The gateway's own sign-in page, and several people using one browser in turn.
import { expect, test, type Page } from '@playwright/test'
import { SUBJECTS } from '../../seed'
import { modKey } from '../../support/app'
import { newMessage, startMessage, storedTabs } from '../../support/compose'
import { TEST_PASSWORD } from '../../support/mailServer'
import { ALICE, BOB } from '../../support/messages'
import { signIn, signedOut, submitSignIn } from '../../support/signIn'

// The gateway lets one client try a name 10 times in 15 minutes: sign in only
// where the test is about it.
test.use(signedOut)

/** The page shows Bob's mail, and nothing Alice had: mail, open messages or anything stored. */
async function expectOnlyBobs(page: Page, draft: string) {
  await expect(page.getByText(SUBJECTS.bobs).first()).toBeVisible()
  await expect(page.getByText(SUBJECTS.richMail)).toHaveCount(0)
  await expect(page.getByPlaceholder('Subject')).toHaveCount(0)
  await expect(page.getByText(draft)).toHaveCount(0)
  const stored = await page.evaluate(() => JSON.stringify([{ ...localStorage }, { ...sessionStorage }]))
  expect(stored).not.toContain(draft)
  expect(stored).not.toContain(ALICE)
}

test('refuses a wrong password, then signs in with the right one', async ({ context, page }) => {
  await page.goto('/')
  await page.waitForURL('**/sign-in')
  await submitSignIn(page, ALICE, 'not the password')
  await expect(page.getByRole('alert')).toHaveText('Wrong email or password.')
  await expect(page.getByPlaceholder('Email')).toHaveValue(ALICE)
  await expect(page.getByPlaceholder('Password')).toHaveValue('')
  expect(await context.cookies()).toEqual([])
  await page.goto('/')
  await page.waitForURL('**/sign-in')

  await submitSignIn(page, ALICE, TEST_PASSWORD)
  await page.waitForURL((url) => url.pathname === '/')
  await expect(page.getByText(SUBJECTS.richMail).first()).toBeVisible()
  await expect(page.getByText(SUBJECTS.bobs)).toHaveCount(0)
})

test('shows the next user nothing of one who signed out', async ({ page }) => {
  await signIn(page, ALICE)
  await expect(page.getByText(SUBJECTS.richMail).first()).toBeVisible()
  const draft = `lantern-${Date.now()}`
  await startMessage(page, draft)
  await page.keyboard.press(`${modKey()}+,`)
  await page.getByRole('button', { name: 'Sign out', exact: true }).click()
  await page.waitForURL('**/sign-in')

  await signIn(page, BOB)
  await expectOnlyBobs(page, draft)
})

test('shows the next user nothing of one whose session ended with the browser', async ({ context, page }) => {
  await signIn(page, ALICE)
  const draft = `orchard-${Date.now()}`
  await startMessage(page, draft)
  // Closed without signing out: the session's cookie goes, what the browser
  // stored stays.
  await page.close()
  await context.clearCookies()

  const next = await context.newPage()
  await next.goto('/sign-in')
  expect(await storedTabs(next)).toContain(draft)
  await signIn(next, BOB)
  await newMessage(next).waitFor()
  await expectOnlyBobs(next, draft)
})
