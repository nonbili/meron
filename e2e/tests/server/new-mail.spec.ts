// Mail between two users of the gateway, each with a page open. The gateway
// watches the mailboxes of open pages and tells them of new mail; a page also
// polls, but first a minute after it opens, which these tests don't wait for.
import { expect, test } from '@playwright/test'
import { SUBJECTS } from '../../seed'
import { newMessage } from '../../support/compose'
import { BOB } from '../../support/messages'
import { signIn, signedOut } from '../../support/signIn'

test('shows mail one user sends in the open page of the other', async ({ browser, page: alice }) => {
  const context = await browser.newContext(signedOut)
  try {
    const bob = await context.newPage()
    await signIn(bob, BOB)
    await expect(bob.getByText(SUBJECTS.bobs).first()).toBeVisible()
    await bob.evaluate(() => ((window as any).stillOpen = true))

    const token = `heron-${Date.now()}`
    await alice.goto('/')
    await newMessage(alice).click()
    await alice.getByPlaceholder('recipient@example.com').fill(BOB)
    await alice.keyboard.press('Enter')
    await alice.getByPlaceholder('Subject').fill(`Boat repairs ${token}`)
    await alice.locator('[contenteditable="true"]').first().fill(`The hull is dry again. ${token}`)
    await alice.getByRole('button', { name: 'Send', exact: true }).click()

    const arrived = bob.getByText(`Boat repairs ${token}`).first()
    await expect(arrived).toBeVisible({ timeout: 25_000 })
    await arrived.click()
    // Written as rich text, so shown in a frame.
    const message = bob.locator('.message-scroll [data-message-id]')
    await expect(message).toHaveCount(1)
    await expect(message.frameLocator('iframe').getByText(`The hull is dry again. ${token}`)).toBeVisible()
    // By itself: not by the page loading again.
    expect(await bob.evaluate(() => (window as any).stillOpen)).toBe(true)
  } finally {
    await context.close()
  }
})
