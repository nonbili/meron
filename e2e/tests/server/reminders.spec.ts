// Reminders on the gateway: it plans them and tells the open page, which has
// its service worker show them.
import { expect, test } from '@playwright/test'

test('reminds an open page of a task as it falls due', async ({ page }) => {
  // Headless Chromium allows no notifications: the page takes them to be, and
  // what it hands its service worker is kept here.
  await page.addInitScript(() => {
    Object.defineProperty(Notification, 'permission', { get: () => 'granted' })
    const handed: unknown[] = ((window as any).handed = [])
    ServiceWorker.prototype.postMessage = (message: unknown) => void handed.push(message)
  })
  await page.goto('/')
  await expect(page.getByRole('button', { name: 'New message' }).first()).toBeVisible()
  const title = `Tide tables ${Date.now()}`
  await page.evaluate(async (title) => {
    const due_at = Math.floor(Date.now() / 1000) + 5
    await (window as any).go.main.App.Invoke('tasks.create', {
      title,
      due_at,
      due_has_time: true,
    })
  }, title)
  const reminded = () =>
    page.evaluate(() =>
      (window as any).handed.filter((m: any) => m.type === 'meron.reminder').map((m: any) => m.detail.title),
    )
  await expect.poll(reminded, { timeout: 30_000 }).toEqual([title])
})
