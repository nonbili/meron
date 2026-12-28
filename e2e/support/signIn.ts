import { expect, test, type Page } from '@playwright/test'
import { imapPort } from './imap'
import { TEST_PASSWORD } from './mailServer'
import { ALICE } from './messages'
import { WEB_PASSWORD } from './meronWeb'

/** For `test.use`: starts signed out, for a test that ends or changes its session. */
export const signedOut = { storageState: { cookies: [], origins: [] } }

/** Fills in the gateway's sign-in page, which must be open, and sends it. */
export async function submitSignIn(page: Page, email: string, password: string) {
  await page.getByPlaceholder('Email').fill(email)
  await page.getByPlaceholder('Password').fill(password)
  await page.getByRole('button', { name: 'Sign in' }).click()
}

/** Signs in through the page: on the gateway as `email`, on the web version, which has one user, with its password. */
export async function signIn(page: Page, email = ALICE) {
  await page.goto('/')
  await page.waitForURL('**/sign-in')
  if (test.info().project.name === 'server') {
    await submitSignIn(page, email, TEST_PASSWORD)
  } else {
    await page.getByLabel('Password').fill(WEB_PASSWORD)
    await page.getByRole('button', { name: 'Sign in' }).click()
  }
  await page.waitForURL((url) => url.pathname === '/')
}

/** On the gateway with a provider, from its page or a link to it: signs in there as `account`. */
export async function signInAtProvider(page: Page, account: string, path = '/') {
  await page.goto(path)
  await page.waitForURL('**/sign-in')
  await expect(page.getByPlaceholder('Password')).toHaveCount(0)
  await page.getByRole('link', { name: 'Sign in' }).click()
  await page.getByLabel('Account').fill(account)
  await page.getByRole('button', { name: 'Allow' }).click()
  await page.waitForURL((url) => url.pathname === '/')
}

/** Connects `email` on the test mail server, from the screen of someone with no mailbox. */
export async function connectFirstMailbox(page: Page, email: string) {
  await page.getByRole('tab', { name: 'IMAP / SMTP' }).click()
  await page.getByLabel('Email Address').fill(email)
  await page.locator('input[type=password]').fill(TEST_PASSWORD)
  // No server can be found for this address: the app asks for them itself.
  await expect(page.getByLabel('IMAP Host')).toBeVisible({ timeout: 20_000 })
  await page.getByLabel('IMAP Host').fill('127.0.0.1')
  await page.getByLabel('Port', { exact: true }).first().fill(String(imapPort()))
  await page.getByLabel('IMAP security').selectOption('none')
  await page.getByLabel('SMTP Host').fill('127.0.0.1')
  await page.getByLabel('Port', { exact: true }).last().fill(process.env.MERON_E2E_SMTP_PORT ?? '')
  await page.getByLabel('SMTP security').selectOption('none')
  await page.getByLabel('Username').fill(email)
  await page.getByRole('button', { name: /^(Save|Connect)/ }).click()
}
