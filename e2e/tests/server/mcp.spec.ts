// An AI assistant on the gateway: the user gives it access in Settings, it
// reaches their mail from elsewhere, and what it sends waits for them.
import { expect, test } from '@playwright/test'
import { modKey } from '../../support/app'
import { BOB } from '../../support/messages'

test('an assistant given access sends once its user approves', async ({ page, playwright }) => {
  await page.goto('/')
  await expect(page.getByRole('button', { name: 'New message' }).first()).toBeVisible()
  await page.keyboard.press(`${modKey()}+,`)
  const settings = page.getByRole('dialog', { name: 'Settings' })
  await settings.getByRole('button', { name: 'Advanced' }).click()
  await settings.getByRole('button', { name: 'MCP access' }).click()
  await settings.getByRole('button', { name: 'Add a client' }).click()
  await settings.getByLabel('Client name').fill('Helper')
  await settings.getByRole('button', { name: 'Select all current accounts' }).click()
  await settings.getByRole('switch', { name: /^Send/ }).click()
  await settings.getByRole('button', { name: 'Create credential' }).click()
  const given = JSON.parse(await settings.getByRole('textbox', { name: 'Client configuration' }).inputValue())
  const { url, headers } = given.mcpServers.meron
  expect(url).toBe(new URL('/mcp', page.url()).href)
  await page.keyboard.press('Escape')

  // From elsewhere: none of the page's cookies.
  const assistant = await playwright.request.newContext()
  const use = async (name: string, args: Record<string, unknown> = {}) => {
    const response = await assistant.post(url, {
      headers,
      data: { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: args } },
    })
    const { result } = await response.json()
    expect(result.isError, result.content[0].text).toBe(false)
    return JSON.parse(result.content[0].text)
  }
  try {
    const [account] = (await use('list_accounts')).accounts
    const { threads } = (await use('search_messages', { account_id: account.id })).results
    const { messages } = await use('read_thread', { thread_id: threads[0].id })
    expect(messages.length).toBeGreaterThan(0)

    const subject = `Tide tables ${Date.now()}`
    const sent = await use('send_message', {
      account_id: account.id,
      to: BOB,
      subject,
      body: 'High water at noon.',
      request_id: subject,
    })
    expect(sent.status).toBe('pending_approval')
    const asked = page.getByRole('alertdialog')
    await expect(asked).toContainText(subject)
    await expect(asked).toContainText('High water at noon.')
    await asked.getByRole('button', { name: 'Send message' }).click()
    await expect(asked).toBeHidden()
    await expect
      .poll(async () => (await use('operation_status', { operation_id: sent.operation_id })).status)
      .toBe('completed')
    await expect
      .poll(async () => {
        const found = await use('search_messages', { account_id: account.id, folder_id: 'Sent' })
        return found.results.threads.some((thread: { subject: string }) => thread.subject === subject)
      })
      .toBe(true)
  } finally {
    await assistant.dispose()
  }
})
