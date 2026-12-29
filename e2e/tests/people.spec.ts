import { expect, test } from '@playwright/test'
import { invoke } from '../support/app'
import { withImap } from '../support/imap'
import { ALICE, message, newMessageId } from '../support/messages'

// As in custom-view.spec.ts: the other tests must not start in this view.
test.afterEach(async ({ page }) => {
  await invoke(page, 'app.prefsSet', { key: 'session_account', value: 'unified' })
  await invoke(page, 'app.prefsSet', { key: 'custom_views', value: [] })
})

// https://github.com/nonbili/meron/issues/130: mail with a person read as one
// conversation, whatever its threads.
test('a smart folder grouped by person shows the mail with each as one conversation', async ({ page }) => {
  const imapPort = Number(process.env.MERON_E2E_IMAP_PORT)
  const maya = 'maya@example.net'
  const at = (hours: number) => new Date(Date.now() - hours * 3600_000)
  const seeds = newMessageId()
  const incoming = { from: `Maya Field <${maya}>`, to: ALICE }
  const outgoing = { from: `Alice <${ALICE}>`, to: `Maya Field <${maya}>` }

  await page.goto('/')
  // An app just started lists its folders as they come.
  let sent = ''
  await expect(async () => {
    const { folders } = await invoke<{ folders: { id: string; role: string }[] }>(page, 'mail.folderList', {
      account_id: ALICE,
      refresh: true,
    })
    sent = folders.find((folder) => folder.role === 'sent')?.id ?? ''
    expect(sent).not.toBe('')
  }).toPass({ timeout: 20_000 })
  // Not the inbox: everyone in it is listed, and marked read, and other tests
  // have mail there.
  const created = await invoke<{ folders: { id: string }[] }>(page, 'mail.folderCreate', {
    account_id: ALICE,
    name: 'Garden club',
  })
  const club = created.folders[0].id
  await withImap(imapPort, ALICE, async (imap) => {
    await imap.append(
      club,
      message({ ...incoming, subject: 'Sunflower seeds', text: 'Shall I keep some?', messageId: seeds, date: at(50) }),
      ['\\Seen'],
    )
    await imap.append(
      sent,
      message({ ...outgoing, subject: 'Re: Sunflower seeds', text: 'Yes please!', replyTo: [seeds], date: at(49) }),
      ['\\Seen'],
    )
    await imap.append(club, message({ ...incoming, subject: 'Sunday walk', text: 'By the lake?', date: at(2) }))
    await imap.append(
      club,
      message({ ...incoming, to: `${ALICE}, noor@example.net`, subject: 'Club dinner', text: 'Everyone is invited.' }),
    )
    await imap.append(
      club,
      message({
        from: 'Offers <offers@example.net>',
        subject: 'Spring sale',
        text: 'Buy now',
        headers: ['List-Unsubscribe: <https://example.net/out>'],
      }),
    )
    // Someone she never wrote to, writing to her.
    for (const [subject, hours] of [
      ['Greenhouse visit', 30],
      ['Greenhouse keys', 29],
    ] as const)
      await imap.append(
        club,
        message({ from: 'Dana Frost <dana@example.net>', subject, text: 'May I come by?', date: at(hours) }),
      )
  })
  for (const folder of [club, sent]) await invoke(page, 'mail.sync', { account_id: ALICE, folder })
  await page.reload()

  await page.getByTitle('More', { exact: true }).click()
  await page.getByText('Add smart folder', { exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'Add smart folder' })
  await dialog.getByLabel('Name', { exact: true }).fill('People')
  await dialog.getByRole('button', { name: 'People', exact: true }).click()
  await dialog.getByText('Garden club', { exact: true }).click()
  await page.screenshot({ path: test.info().outputPath('dialog.png') })
  await dialog.getByRole('button', { name: 'Done' }).click()

  // Not the inbox's rows, which are there until the smart folder is.
  const row = page.locator('button:not([data-thread-row])', { hasText: 'Maya Field' })
  await expect(row).toBeVisible({ timeout: 20_000 })
  await expect(page.getByText('Select a person')).toBeVisible()
  const stranger = page.locator('button:not([data-thread-row])', { hasText: 'Dana Frost' })
  await expect(stranger).toBeVisible()
  await expect(page.getByText('Offers')).toHaveCount(0)

  await row.click()
  const pane = page.locator('[data-person-messages]')
  await expect(pane.locator('[data-message-id]')).toHaveCount(3, { timeout: 20_000 })
  await expect(pane.getByText('Shall I keep some?')).toBeVisible()
  await expect(pane.getByText('Yes please!')).toBeVisible()
  await expect(pane.getByText('By the lake?')).toBeVisible()
  await expect(page.getByText('Everyone is invited.')).toHaveCount(0)
  await expect(pane.getByTitle(/Open this thread/)).toHaveText(['Sunflower seeds', 'Sunday walk'])
  await page.screenshot({ path: test.info().outputPath('timeline.png') })

  // Reading here marks nothing read.
  type People = { people: { addr: string; unread: number }[]; unread: number }
  const listed = async () => invoke<People>(page, 'mail.people', { account_id: await viewAccount(page) })
  const unread = async (addr = maya) => (await listed()).people.find((person) => person.addr === addr)?.unread
  expect(await unread()).toBe(1)
  expect(await unread('dana@example.net')).toBe(2)
  // A newsletter is nobody's.
  expect(await unread('offers@example.net')).toBeUndefined()

  // Its menus: of a message, and of a person.
  await pane.getByText('By the lake?').click({ button: 'right' })
  await page.screenshot({ path: test.info().outputPath('message-menu.png') })
  await page.getByText('Mark as read', { exact: true }).click()
  await expect.poll(() => unread(), { timeout: 20_000 }).toBe(0)
  await pane.getByText('By the lake?').click({ button: 'right' })
  await page.getByText('Mark as unread', { exact: true }).click()
  await expect.poll(() => unread(), { timeout: 20_000 }).toBe(1)
  await row.click({ button: 'right' })
  await expect(page.getByText('Mark as read', { exact: true })).toBeVisible()
  await page.screenshot({ path: test.info().outputPath('person-menu.png') })
  await page.keyboard.press('Escape')

  // Archiving, reporting and trashing someone's mail, and undoing it.
  const inClub = (subject: string) =>
    withImap(imapPort, ALICE, async (imap) => (await imap.search(club, `SUBJECT "${subject}"`)).length)
  const act = async (action: string) => {
    await stranger.click({ button: 'right' })
    await page.getByText(action, { exact: true }).click()
  }
  for (const [action, asks] of [
    ['Archive', false],
    ['Mark as spam', true],
    ['Move to Trash', true],
  ] as const) {
    await act(action)
    if (asks) {
      await expect(page.getByText(/Messages: 2\./)).toBeVisible()
      if (action === 'Move to Trash') await page.screenshot({ path: test.info().outputPath('move-confirm.png') })
      await page.getByRole('button', { name: action, exact: true }).click()
    }
    await expect(stranger).toHaveCount(0)
    await expect.poll(() => inClub('Greenhouse'), { timeout: 20_000 }).toBe(0)
    await page.getByRole('button', { name: 'Undo' }).click()
    await expect(stranger).toBeVisible({ timeout: 20_000 })
    await expect.poll(() => inClub('Greenhouse'), { timeout: 20_000 }).toBe(2)
  }
  await expect(row).toBeVisible()

  const menu = page.getByTitle('Thread actions', { exact: true })
  await menu.click()
  await page.screenshot({ path: test.info().outputPath('menu.png') })
  await page.getByText('Mark all as read', { exact: true }).click()
  await expect(async () => {
    const read = await invoke<{ unread: number }>(page, 'mail.people', { account_id: await viewAccount(page) })
    expect(read.unread).toBe(0)
  }).toPass({ timeout: 20_000 })
  // What isn't counted here is still unread on the server.
  await withImap(imapPort, ALICE, async (imap) => {
    expect(await imap.search(club, 'UNSEEN SUBJECT "Club dinner"')).toHaveLength(1)
    expect(await imap.search(club, 'UNSEEN SUBJECT "Spring sale"')).toHaveLength(1)
    expect(await imap.search(club, 'UNSEEN SUBJECT "Sunday walk"')).toHaveLength(0)
  })
  // Whom the pane shows stays in the list of those with unread mail.
  await menu.click()
  await page.getByText('Unread', { exact: true }).click()
  await expect(row).toBeVisible()
  await menu.click()
  await page.getByText('All', { exact: true }).click()

  await pane.getByTitle(/Open this thread/).first().click()
  await expect(pane).toHaveCount(0)
  await expect(page.getByText('Yes please!').first()).toBeVisible()
  await page.screenshot({ path: test.info().outputPath('thread.png'), animations: 'disabled' })
})

async function viewAccount(page: Parameters<typeof invoke>[0]) {
  const { prefs } = await invoke<{ prefs: { custom_views: { id: string }[] } }>(page, 'app.prefsGet', {
    keys: ['custom_views'],
  })
  return `view:${prefs.custom_views[0].id}`
}
