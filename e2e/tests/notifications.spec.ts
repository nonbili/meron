import { expect, test, type Page } from '@playwright/test'
import { invoke } from '../support/app'
import { imapPort, withImap } from '../support/imap'
import { ALICE, message } from '../support/messages'
import { SUBJECTS } from '../seed'

// The web version's notifications (#259): new mail goes from the server to a
// browser tab that signed up, which shows it as a browser notification.
// `Notification` is replaced with a stand-in that records what the page shows,
// so the tests do not depend on the test browser showing real notifications.

interface Shown {
  title: string
  body: string
  tag: string
  closed: boolean
}

async function installFakeNotifications(page: Page) {
  await page.addInitScript(() => {
    const shown: Array<{ title: string; body: string; tag: string; closed: boolean }> = []
    const instances = new Map<string, any>()
    // The server counts a tab as open only while its event socket is
    // connected, and drops a notification that has no open tab to go to.
    const NativeWebSocket = window.WebSocket
    ;(window as any).__eventsConnected = false
    ;(window as any).WebSocket = class extends NativeWebSocket {
      constructor(url: string | URL, protocols?: string | string[]) {
        super(url, protocols)
        if (!String(url).includes('/wails/events')) return
        this.addEventListener('open', () => ((window as any).__eventsConnected = true))
        this.addEventListener('close', () => ((window as any).__eventsConnected = false))
      }
    }
    class FakeNotification {
      static permission = 'granted'
      static requestPermission = async () => 'granted'
      onclick: (() => void) | null = null
      onclose: (() => void) | null = null
      private record: (typeof shown)[number]
      constructor(title: string, options: { body?: string; tag?: string } = {}) {
        this.record = { title, body: options.body ?? '', tag: options.tag ?? '', closed: false }
        shown.push(this.record)
        instances.set(this.record.tag, this)
      }
      close() {
        if (this.record.closed) return
        this.record.closed = true
        this.onclose?.()
      }
    }
    ;(window as any).Notification = FakeNotification
    ;(window as any).__shownNotifications = shown
    ;(window as any).__clickNotification = (tag: string) => instances.get(tag)?.onclick?.()
  })
}

/** The notifications the page showed whose body mentions `text`. */
function shownMentioning(page: Page, text: string) {
  return page.evaluate(
    (text) => ((window as any).__shownNotifications as Shown[]).filter((n) => n.body.includes(text)),
    text,
  )
}

/** Opens the app as a tab that may show notifications, once it has signed up for them. */
async function openSignedUp(page: Page, settings: { markAsReadAfter: number }) {
  await page.goto('/')
  // Browsers show notifications only on a secure page; without one the tab
  // signs off instead, and the wait below would only time out.
  expect(await page.evaluate(() => window.isSecureContext)).toBe(true)
  await invoke(page, 'app.prefsSet', { key: 'mark_as_read_after', value: settings.markAsReadAfter })
  // Only the reloaded tab may show notifications: this one, unable to, signs
  // off, so the sign-up waited for below can only be the reloaded tab's.
  await installFakeNotifications(page)
  // The tab signs up as it loads: wait until the server has it, and the tab's
  // event socket is open, so new mail has a tab to go to.
  const signedUp = page.waitForResponse(
    (response) => response.request().postData()?.includes('notification.webSubscribe') ?? false,
  )
  await page.reload()
  expect((await signedUp).ok()).toBe(true)
  await page.waitForFunction(() => (window as any).__eventsConnected === true)
  // Past the first sync: mail appended from here on arrives as new.
  await page.getByText(SUBJECTS.quickReply, { exact: false }).first().waitFor()
}

async function deliver(subject: string, text: string) {
  await withImap(imapPort(), ALICE, (imap) => imap.append('INBOX', message({ subject, text })))
}

async function waitForNotification(page: Page, subject: string): Promise<Shown> {
  await expect.poll(() => shownMentioning(page, subject), { timeout: 45_000 }).toHaveLength(1)
  return (await shownMentioning(page, subject))[0]
}

test('shows new mail as a browser notification that opens its conversation', async ({ page }) => {
  await openSignedUp(page, { markAsReadAfter: -1 })
  const subject = `Bird count this weekend ${Date.now()}`
  await deliver(subject, 'Bring binoculars and a flask of tea.')

  const shown = await waitForNotification(page, subject)
  expect(shown.title).toContain('Bob Example')
  expect(shown.closed).toBe(false)

  await page.evaluate((tag) => (window as any).__clickNotification(tag), shown.tag)
  await expect(page.locator('.message-scroll [data-message-id]').filter({ hasText: 'Bring binoculars' })).toBeVisible()
})

test('closes the notification once its mail is read', async ({ page }) => {
  await openSignedUp(page, { markAsReadAfter: 0 })
  const subject = `Library books due ${Date.now()}`
  await deliver(subject, 'Three books go back on Thursday.')

  const shown = await waitForNotification(page, subject)
  expect(shown.closed).toBe(false)

  // Read in the app, not from the notification: the server withdraws it.
  await page.getByText(subject, { exact: false }).first().click()
  const opened = page.locator('.message-scroll [data-message-id]').filter({ hasText: 'Three books' })
  await expect(opened).toBeVisible()
  await expect(opened).not.toHaveAttribute('data-unread', 'true', { timeout: 15_000 })
  await expect.poll(async () => (await shownMentioning(page, subject))[0]?.closed, { timeout: 30_000 }).toBe(true)
})

test('reminds of mail at a time chosen in its menu, and opens it', async ({ page }) => {
  test.setTimeout(120_000)
  await openSignedUp(page, { markAsReadAfter: 0 })
  const row = page.getByText(SUBJECTS.reminded, { exact: true }).first()
  await row.click({ button: 'right' })
  await page.getByRole('button', { name: 'Add task or reminder' }).hover()
  await page.getByRole('button', { name: /^Tomorrow morning/ }).click()
  await expect(page.getByText(/^Reminder set for/)).toBeVisible()

  // Tomorrow comes early, but after the first look for reminders, every 30
  // seconds: a new profile isn't reminded of what was due before it.
  type Tasks = { tasks: { id: string; list_id: string; title: string; due_has_time: boolean }[] }
  const { default_list_id: list } = await invoke<{ default_list_id: string }>(page, 'tasks.lists')
  const { tasks } = await invoke<Tasks>(page, 'tasks.items', { list_id: list })
  const task = tasks.find(({ title }) => title === SUBJECTS.reminded)
  expect(task?.due_has_time).toBe(true)
  await invoke(page, 'tasks.update', { task_id: task!.id, due_at: Math.floor(Date.now() / 1000) + 31 })

  const reminder = () =>
    page.evaluate(
      (title) => ((window as any).__shownNotifications as Shown[]).find((n) => n.title === title),
      SUBJECTS.reminded,
    )
  await expect.poll(reminder, { timeout: 80_000 }).toBeTruthy()
  await page.evaluate((tag) => (window as any).__clickNotification(tag), (await reminder())!.tag)
  await expect(page.locator('.message-scroll').getByText('Please send the form back next week.')).toBeVisible()
})

test('keeps new mail in a muted conversation quiet', async ({ page }) => {
  await openSignedUp(page, { markAsReadAfter: -1 })
  const subject = `Allotment rota ${Date.now()}`
  const root = `<rota-${Date.now()}@example.test>`
  await withImap(imapPort(), ALICE, (imap) =>
    imap.append('INBOX', message({ subject, text: 'Who can water on Friday?', messageId: root })),
  )
  await waitForNotification(page, subject)

  const row = page.getByText(subject, { exact: true }).first()
  await row.click({ button: 'right' })
  await page.getByRole('button', { name: 'Mute', exact: true }).click()
  await expect(page.getByLabel('Muted')).toBeVisible()
  await row.click()
  await page.getByRole('button', { name: 'More actions' }).first().click()
  await expect(page.getByRole('button', { name: 'Unmute', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'More actions' }).first().click()

  await withImap(imapPort(), ALICE, (imap) =>
    imap.append('INBOX', message({ subject: `Re: ${subject}`, text: 'I can do Friday.', replyTo: [root] })),
  )
  // The reply arrives, and what comes after it notifies, but it never did.
  await expect(page.locator('.message-scroll').getByText('I can do Friday.')).toBeVisible({ timeout: 45_000 })
  const later = `Seed swap ${Date.now()}`
  await deliver(later, 'Bring your spare tomatoes.')
  await waitForNotification(page, later)
  expect(await shownMentioning(page, subject)).toHaveLength(1)
})
