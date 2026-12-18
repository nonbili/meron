import { expect, test } from '@playwright/test'
import { invoke } from '../support/app'
import { withImap } from '../support/imap'
import { ALICE, message } from '../support/messages'

// The app reopens where it was left: a failure half way must not start the
// other tests in this view.
test.afterEach(async ({ page }, info) => {
  if (info.status === info.expectedStatus) return
  await invoke(page, 'app.prefsSet', { key: 'session_account', value: 'unified' })
  await invoke(page, 'app.prefsSet', { key: 'custom_views', value: [] })
})

// https://github.com/nonbili/meron/issues/328: one mailbox collecting mail for
// several addresses, each filed in a folder of its own, read as one list.
test('a smart folder lists chosen folders together and follows new mail', async ({ page }) => {
  const imapPort = Number(process.env.MERON_E2E_IMAP_PORT)
  const deliver = (folder: string, subject: string) =>
    withImap(imapPort, ALICE, (imap) => imap.append(folder, message({ subject, text: 'Hello' })))

  await page.goto('/')
  const ids: string[] = []
  for (const name of ['Shop address', 'Club address', 'Unrelated']) {
    const created = await invoke<{ folders: { id: string }[] }>(page, 'mail.folderCreate', { account_id: ALICE, name })
    ids.push(created.folders[0].id)
  }
  await deliver(ids[0], 'Order has shipped')
  await deliver(ids[1], 'Club meets on Tuesday')
  await deliver(ids[2], 'Not in the view')
  await page.reload()

  // Make the view the way a user does.
  await page.getByTitle('More', { exact: true }).click()
  await page.getByText('Add smart folder', { exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'Add smart folder' })
  await expect(dialog.getByLabel('Name', { exact: true })).toHaveValue('Smart folder')
  await dialog.getByLabel('Name', { exact: true }).fill('My addresses')
  await dialog.getByText('Shop address', { exact: true }).click()
  await dialog.getByText('Club address', { exact: true }).click()
  await dialog.getByRole('button', { name: 'Done' }).click()

  await expect(page.getByText('Order has shipped').first()).toBeVisible({ timeout: 20_000 })
  await expect(page.getByText('Club meets on Tuesday').first()).toBeVisible({ timeout: 20_000 })
  await expect(page.getByText('Not in the view')).toHaveCount(0)
  await page.screenshot({ path: test.info().outputPath('view.png') })

  // It is still there, and still the list on screen, after a restart.
  await page.reload()
  await expect(page.getByText('Order has shipped').first()).toBeVisible({ timeout: 20_000 })

  // Renaming a folder elsewhere keeps it in the view.
  await invoke(page, 'mail.folderRename', { account_id: ALICE, folder_id: ids[0], name: 'Store address' })
  await page.reload()
  await expect(page.getByText('Order has shipped').first()).toBeVisible({ timeout: 20_000 })

  // Editing the view on screen shows its new folders at once, and drops a
  // selection that could reach into a folder no longer listed.
  await page.getByText('Order has shipped').first().click({ modifiers: ['Shift'] })
  await expect(page.getByRole('button', { name: 'Select all', exact: true })).toBeVisible()
  await page.getByTitle(/^My addresses/).click({ button: 'right' })
  await page.getByText('Edit smart folder', { exact: true }).click()
  const editor = page.getByRole('dialog', { name: 'Edit smart folder' })
  await editor.getByText('Unrelated', { exact: true }).click()
  await editor.getByRole('button', { name: 'Done' }).click()
  await expect(page.getByText('Not in the view').first()).toBeVisible({ timeout: 20_000 })
  await expect(page.getByRole('button', { name: 'Select all', exact: true })).toHaveCount(0)

  // Mail filed in one of its folders turns up by the periodic sync alone.
  await page.clock.install()
  await page.reload()
  await expect(page.getByText('Order has shipped').first()).toBeVisible({ timeout: 20_000 })
  await deliver(ids[1], 'Club moved to Thursday')
  // A round can join a sync that began before the delivery; the next one finds it.
  await expect(async () => {
    await page.clock.fastForward('02:01')
    await expect(page.getByText('Club moved to Thursday').first()).toBeVisible({ timeout: 5_000 })
  }).toPass({ timeout: 30_000 })

  await page.getByTitle(/^My addresses/).click({ button: 'right' })
  await page.getByText('Mark all as read', { exact: true }).click()
  await expect
    .poll(async () => {
      const list = await invoke<{ threads: { unread: boolean }[] }>(page, 'mail.threadList', {
        account_id: await viewAccount(page),
        filter: 'unread',
      })
      return list.threads.length
    })
    .toBe(0)

  // Deleting it returns to the unified inbox, where the other tests start.
  await page.getByTitle(/^My addresses/).click({ button: 'right' })
  await page.getByText('Delete smart folder', { exact: true }).click()
  await page.getByRole('button', { name: 'Delete', exact: true }).click()
  await expect(page.getByTitle(/^My addresses/)).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Unified inbox', exact: true })).toBeVisible()
  // The selection is saved in the background; let it land before closing.
  await expect
    .poll(async () => {
      const { prefs } = await invoke<{ prefs: Record<string, unknown> }>(page, 'app.prefsGet', {
        keys: ['session_account'],
      })
      return prefs.session_account
    })
    .toBe('unified')
})

async function viewAccount(page: Parameters<typeof invoke>[0]) {
  const { prefs } = await invoke<{ prefs: { custom_views: { id: string }[] } }>(page, 'app.prefsGet', {
    keys: ['custom_views'],
  })
  return `view:${prefs.custom_views[0].id}`
}
