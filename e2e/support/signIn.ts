import { test, type Page } from '@playwright/test'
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
