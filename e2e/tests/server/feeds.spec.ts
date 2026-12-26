// Feed accounts on a server: kept by the user's worker, which fetches the
// feeds, so they are there in every browser they sign in from.
import http from 'node:http'
import type { AddressInfo } from 'node:net'
import { expect, test, type Page } from '@playwright/test'
import { modKey } from '../../support/app'
import { cleanupAll, cleanupAllNow } from '../../support/cleanup'
import { TEST_PASSWORD } from '../../support/mailServer'
import { startMeronServer, type MeronServer } from '../../support/meronServer'
import { ALICE } from '../../support/messages'
import { signedOut, submitSignIn } from '../../support/signIn'

test.use(signedOut)

let meron: MeronServer
let feeds: http.Server
let feedBase: string

/** What a feed account's row in Settings says it is. */
const FEEDS = 'RSS / Atom Feeds'

const feed = (title: string, item: string) => `<?xml version="1.0"?><rss version="2.0"><channel>
<title>${title}</title><link>https://example.com</link>
<item><title>${item}</title><guid>${item}</guid><description>Springs all week.</description></item>
</channel></rss>`

test.beforeAll(async () => {
  test.setTimeout(120_000)
  // Playwright ends an interrupted worker without waiting for afterAll.
  process.on('exit', cleanupAllNow)
  feeds = http.createServer((request, response) => {
    response.writeHead(200, { 'Content-Type': 'application/rss+xml' })
    response.end(
      request.url === '/log' ? feed('Harbour log', 'Lock gates serviced') : feed('Tide tables', 'High water at noon'),
    )
  })
  await new Promise<void>((resolve) => feeds.listen(0, '127.0.0.1', resolve))
  feedBase = `http://127.0.0.1:${(feeds.address() as AddressInfo).port}`
  meron = await startMeronServer(
    { imapPort: Number(process.env.MERON_E2E_IMAP_PORT), smtpPort: Number(process.env.MERON_E2E_SMTP_PORT) },
    // The feeds are on this machine.
    { MERON_SERVER_ALLOW_PRIVATE_HOSTS: '1' },
  )
})

test.afterAll(async () => {
  feeds?.closeAllConnections()
  feeds?.close()
  await cleanupAll()
})

async function openApp(page: Page) {
  await page.goto(`${meron.baseURL}/sign-in`)
  await submitSignIn(page, ALICE, TEST_PASSWORD)
  await page.waitForURL((url) => url.pathname === '/')
  // The app has loaded, and takes its shortcuts.
  await expect(page.getByRole('button', { name: /^Show unified inbox/ })).toBeVisible({ timeout: 20_000 })
}

async function openSettings(page: Page) {
  await page.keyboard.press(`${modKey()}+,`)
  const settings = page.getByRole('dialog', { name: 'Settings' })
  await expect(settings).toBeVisible()
  return settings
}

test('adds a feed account, imports and exports its feeds, and removes it', async ({ browser, page }) => {
  await openApp(page)
  const settings = await openSettings(page)
  await settings.getByTitle('Add account').first().click()
  const dialog = page.getByRole('dialog', { name: 'Add Account' })
  await dialog.getByRole('tab', { name: 'RSS' }).click()
  await dialog.getByLabel('Account Name').fill('Harbour')
  await dialog.getByLabel('First Feed URL (optional)').fill(`${feedBase}/tides`)
  await dialog.getByRole('button', { name: 'Save Account' }).click()
  await expect(dialog).toHaveCount(0)

  // Settings opens on it. OPML goes through the browser: a chosen file, and
  // a download.
  await expect(settings.getByTitle(FEEDS)).toHaveText(/Harbour/)
  const chooser = page.waitForEvent('filechooser')
  await settings.getByRole('button', { name: 'Import' }).click()
  await (await chooser).setFiles({
    name: 'feeds.opml',
    mimeType: 'text/x-opml',
    buffer: Buffer.from(
      `<opml version="2.0"><body><outline type="rss" text="Harbour log" xmlUrl="${feedBase}/log"/></body></opml>`,
    ),
  })
  // Not the toast that says so, which the one of its new items may replace.
  await expect(page.getByText('Harbour log').first()).toBeVisible({ timeout: 20_000 })
  const download = page.waitForEvent('download')
  await settings.getByRole('button', { name: 'Export' }).click()
  expect((await download).suggestedFilename()).toBe('meron-feeds.opml')

  // The same feeds, fetched, in another browser.
  const other = await browser.newContext(signedOut)
  const second = await other.newPage()
  await openApp(second)
  const account = second.getByRole('button', { name: /Harbour/ })
  await account.first().click()
  await expect(second.getByText('Tide tables').first()).toBeVisible({ timeout: 20_000 })
  await expect(second.getByText('Lock gates serviced').first()).toBeVisible({ timeout: 20_000 })

  // A feed removed in one browser goes from the other's open list too.
  await page.evaluate(async () => {
    const call = async (method: string, params: object) => {
      const response = await fetch('/api/call', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-Meron-Request': '1' },
        body: JSON.stringify({ method, params }),
      })
      const { result, error } = await response.json()
      if (!response.ok) throw new Error(`${method}: ${error}`)
      return result
    }
    const listed = await call('account.list', {})
    const accounts = (listed.accounts ?? listed) as { id: string }[]
    const account_id = accounts.find(({ id }) => id.startsWith('rss-'))!.id
    const { threads } = await call('mail.threadList', { account_id, folder_id: 'inbox' })
    const log = (threads as { subject: string; thread_id: string }[]).find(({ subject }) => subject === 'Harbour log')!
    await call('rss.removeFeed', { thread_id: log.thread_id })
  })
  await expect(second.getByText('Lock gates serviced')).toHaveCount(0, { timeout: 20_000 })
  await expect(second.getByText('Tide tables').first()).toBeVisible()

  await settings.getByRole('button', { name: 'Remove account' }).click()
  await page.getByRole('button', { name: 'Remove', exact: true }).click()
  await expect(settings.getByTitle(FEEDS)).toHaveCount(0)
  // The other browser hears of it.
  await expect(account).toHaveCount(0, { timeout: 20_000 })
  await other.close()
})
