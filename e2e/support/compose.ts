import { expect, type Page } from '@playwright/test'

export const newMessage = (page: Page) => page.getByRole('button', { name: 'New message' }).first()

/** What the browser keeps of the messages being written. */
export const storedTabs = (page: Page) => page.evaluate(() => localStorage.getItem('meron-compose-tabs'))

/** Starts a message with `subject`, and waits until the browser keeps it. */
export async function startMessage(page: Page, subject: string) {
  await newMessage(page).click()
  await page.getByPlaceholder('Subject').fill(subject)
  await expect.poll(() => storedTabs(page)).toContain(subject)
}
