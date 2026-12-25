// Chats on a gateway that offers them, on a real Matrix server. Alice uses
// Meron, Bob another app.
import { expect, test } from '@playwright/test'
import { modKey } from '../../support/app'
import { cleanupAll, cleanupAllNow } from '../../support/cleanup'
import { newMessage } from '../../support/compose'
import { solidPng } from '../../support/imageServer'
import { TEST_PASSWORD } from '../../support/mailServer'
import { MATRIX_PASSWORD, MatrixUser, startMatrixServer } from '../../support/matrixServer'
import { startMeronServer, type MeronServer } from '../../support/meronServer'
import { ALICE } from '../../support/messages'
import { signedOut, submitSignIn } from '../../support/signIn'
import { giveMicrophone, sendVoiceMessage } from '../../support/voice'

test.use(signedOut)

let matrix: string
let meron: MeronServer

test.beforeAll(async () => {
  test.setTimeout(180_000)
  // Playwright ends an interrupted worker without waiting for afterAll.
  process.on('exit', cleanupAllNow)
  const mail = {
    imapPort: Number(process.env.MERON_E2E_IMAP_PORT),
    smtpPort: Number(process.env.MERON_E2E_SMTP_PORT),
  }
  ;[matrix, meron] = await Promise.all([
    startMatrixServer(['alice', 'bob']),
    // The Matrix server is on this machine.
    startMeronServer(mail, { MERON_SERVER_CHAT: 'on', MERON_SERVER_ALLOW_PRIVATE_HOSTS: '1' }),
  ])
})

test.afterAll(async () => {
  await cleanupAll()
})

test('signs in to a chat account once, and has it in every browser', async ({ browser, page }) => {
  const bob = await MatrixUser.signIn(matrix, 'bob')
  const alice = await MatrixUser.signIn(matrix, 'alice')
  const room = await bob.makeRoom('Rowing club', ['@alice:localhost'])
  await alice.call('POST', `/join/${encodeURIComponent(room)}`, {})

  await page.goto(`${meron.baseURL}/sign-in`)
  await submitSignIn(page, ALICE, TEST_PASSWORD)
  await page.waitForURL(`${meron.baseURL}/`)
  await newMessage(page).waitFor()
  await page.keyboard.press(`${modKey()}+,`)
  await page.getByRole('button', { name: 'Add account' }).first().click()
  await page.getByRole('tab', { name: 'Chat' }).click()
  const dialog = page.getByRole('dialog').filter({ has: page.getByRole('tab') })
  await expect(dialog.getByRole('button', { name: 'Telegram' })).toHaveCount(0)
  await dialog.getByRole('button', { name: 'Matrix' }).click()
  await expect(dialog.getByText('Whoever runs the server could read its messages')).toBeVisible()
  if (process.env.MERON_E2E_SHOT) await page.screenshot({ path: `${process.env.MERON_E2E_SHOT}-sign-in.png` })
  for (const answer of [matrix, 'alice', MATRIX_PASSWORD]) {
    const field = dialog.locator('form input')
    await expect(field).toHaveValue('')
    await field.fill(answer)
    await field.press('Enter')
    await expect(field.and(dialog.locator(`[value="${answer}"]`))).toHaveCount(0)
  }
  await expect(dialog).toBeHidden()

  // Another browser, where nobody signs in to Matrix.
  const context = await browser.newContext(signedOut)
  const other = await context.newPage()
  await giveMicrophone(other)
  await other.goto(`${meron.baseURL}/sign-in`)
  await submitSignIn(other, ALICE, TEST_PASSWORD)
  await other.waitForURL(`${meron.baseURL}/`)
  await other.getByRole('button', { name: 'alice (Matrix)' }).click()
  await other.getByRole('button', { name: /Rowing club/ }).click()
  const said = (text: string) => other.locator('[data-message]').filter({ hasText: text })

  await bob.say(room, 'The boats are back in the water.')
  await expect(said('The boats are back in the water.')).toBeVisible()
  const composer = other.getByRole('textbox', { name: 'Message', exact: true })
  await composer.fill('I will bring the oars.')
  await composer.press('Enter')
  await expect
    .poll(async () => (await bob.messages(room)).map(({ content }) => content.body))
    .toContain('I will bring the oars.')

  // Its file is the gateway's to serve.
  await bob.say(room, 'pier.png', {
    msgtype: 'm.image',
    url: await bob.upload(solidPng(200, 200)),
    info: { mimetype: 'image/png', w: 200, h: 200 },
  })
  const picture = other.getByRole('button', { name: 'pier.png' }).locator('img')
  await expect.poll(() => picture.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
  if (process.env.MERON_E2E_SHOT) await other.screenshot({ path: `${process.env.MERON_E2E_SHOT}-chat.png` })
  await sendVoiceMessage(other, bob, room)
  await context.close()
})
