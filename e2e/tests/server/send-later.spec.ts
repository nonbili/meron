// Mail to send later on the gateway: it goes when it is due, its sender
// signed out by then.
import { expect, test } from '@playwright/test'
import { newMessage } from '../../support/compose'
import { BOB } from '../../support/messages'
import { signIn, signedOut } from '../../support/signIn'

test.use(signedOut)

test('sends scheduled mail once its sender has signed out', async ({ browser, page: alice }) => {
  // Times are picked to the minute, so it waits for up to two.
  test.setTimeout(240_000)
  alice.setDefaultTimeout(20_000)
  const token = `osprey-${Date.now()}`
  await signIn(alice)
  await newMessage(alice).click()
  await alice.getByPlaceholder('recipient@example.com').fill(BOB)
  await alice.keyboard.press('Enter')
  await alice.getByPlaceholder('Subject').fill(`Tide tables ${token}`)
  await alice.locator('[contenteditable="true"]').first().fill(`High water at noon. ${token}`)
  await alice.getByRole('button', { name: 'More send options' }).click()
  await alice.getByText('Pick date and time…').click()

  const dialog = alice.getByRole('dialog')
  // The browser's time zone, which the dialog reads the time in.
  const due = await alice.evaluate(() => {
    const at = new Date(Date.now() + 75_000)
    at.setSeconds(0, 0)
    const two = (n: number) => `${n}`.padStart(2, '0')
    return {
      at: at.getTime(),
      date: `${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}`,
      time: `${two(at.getHours())}:${two(at.getMinutes())}`,
    }
  })
  await dialog.getByLabel('Date').fill(due.date)
  await dialog.getByLabel('Time').fill(due.time)
  await dialog.getByRole('button', { name: 'Send later' }).click()
  await expect(alice.getByRole('button', { name: 'Scheduled', exact: true }).first()).toBeVisible()

  const signedOutAt = await alice.request.post('/sign-out', { headers: { Origin: new URL(alice.url()).origin }, maxRedirects: 0 })
  expect(signedOutAt.status()).toBe(303)

  const context = await browser.newContext(signedOut)
  try {
    const bob = await context.newPage()
    await signIn(bob, BOB)
    const arrived = bob.getByText(`Tide tables ${token}`).first()
    await expect(arrived).toBeVisible({ timeout: 180_000 })
    expect(Date.now()).toBeGreaterThanOrEqual(due.at)
  } finally {
    await context.close()
  }

  // Gone from Scheduled.
  await signIn(alice)
  await expect(alice.getByRole('button', { name: 'New message' }).first()).toBeVisible()
  const items = await alice.evaluate(async () => (await (window as any).go.main.App.Invoke('scheduled.list', {})).items)
  expect(items).toEqual([])
})
