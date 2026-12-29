import { expect, test, type Locator, type Page } from '@playwright/test'
import { invoke, modKey } from '../support/app'
import { cleanupAll, cleanupAllNow } from '../support/cleanup'
import { MATRIX_PASSWORD, MatrixUser, startMatrixServer } from '../support/matrixServer'
import { newMessage } from '../support/compose'
import { solidPng } from '../support/imageServer'
import { TEST_PASSWORD } from '../support/mailServer'
import { WEB_PASSWORD, startMeronWeb, type MeronWeb } from '../support/meronWeb'
import { signedOut } from '../support/signIn'
import { giveMicrophone, sendVoiceMessage } from '../support/voice'

// Chats, on a real Matrix server: Telegram and Signal have none that tests could
// use. Alice uses Meron, Bob another app. They have a Meron of their own, as
// chats need a keychain, and one of these restarts it.

test.use(signedOut)

const ALICE = '@alice:localhost'
/** Another mailbox than the one the other tests read. */
const MAILBOX = 'studio@mail.test'

let server: string
let meron: MeronWeb
let bob: MatrixUser

test.beforeAll(async () => {
  test.setTimeout(180_000)
  // Playwright ends an interrupted worker without waiting for afterAll.
  process.on('exit', cleanupAllNow)
  ;[server, meron] = await Promise.all([startMatrixServer(['alice', 'bob']), startMeronWeb({ keyring: 'file' })])
  bob = await MatrixUser.signIn(server, 'bob')
})

test.afterAll(async () => {
  await cleanupAll()
})

/** Opens Meron, with a mailbox: without one it shows how to connect one. */
async function open(page: Page) {
  await page.goto(meron.baseURL)
  const password = page.getByLabel('Password')
  await password.or(page.locator('#root > *')).first().waitFor()
  // Still signed in after a restart.
  if (new URL(page.url()).pathname === '/sign-in') {
    await password.fill(WEB_PASSWORD)
    await page.getByRole('button', { name: 'Sign in' }).click()
    await page.waitForURL(`${meron.baseURL}/`)
  }
  const { accounts } = await invoke<{ accounts: unknown[] }>(page, 'account.list')
  if (!accounts.length) await addMailbox(page)
  await newMessage(page).waitFor()
}

async function addMailbox(page: Page) {
  await invoke(page, 'account.addPassword', {
    email: MAILBOX,
    display_name: 'Studio',
    sender_name: 'Studio',
    imap_host: '127.0.0.1',
    imap_port: Number(process.env.MERON_E2E_IMAP_PORT),
    smtp_host: '127.0.0.1',
    smtp_port: Number(process.env.MERON_E2E_SMTP_PORT),
    username: MAILBOX,
    password: TEST_PASSWORD,
    tls: false,
    starttls: false,
    smtp_tls: false,
    smtp_starttls: false,
    cert_pin: '',
    smtp_cert_pin: '',
  })
  await page.reload()
}

interface SignInStep {
  attempt: string
  kind: string
}

/** Opens the chats, signed in to Matrix as Alice. */
async function openChats(page: Page) {
  await open(page)
  const { accounts } = await invoke<{ accounts: unknown[] }>(page, 'chat.accounts')
  if (!accounts.length) {
    const answers: Record<string, string> = { server, username: 'alice', password: MATRIX_PASSWORD }
    let step = await invoke<SignInStep>(page, 'chat.signIn', { input: 'start', service: 'matrix' })
    while (step.kind !== 'done') {
      const { kind, attempt } = step
      expect(Object.keys(answers)).toContain(kind)
      step = await invoke<SignInStep>(page, 'chat.signIn', { input: kind, attempt, value: answers[kind] })
    }
    await page.reload()
  }
  await accountTile(page).click()
}

const accountTile = (page: Page) => page.getByRole('button', { name: 'alice (Matrix)' })
const chatNamed = (page: Page, name: string) => page.getByRole('button', { name: new RegExp(name) })
const composer = (page: Page) => page.getByRole('textbox', { name: 'Message', exact: true })
const said = (page: Page, text: string) => page.locator('[data-message]').filter({ hasText: text })
const join = (page: Page) => page.getByRole('button', { name: 'Join', exact: true })

/** Has Bob make a group, and Alice accept his invitation to it in Meron. */
async function joinRoom(page: Page, name: string): Promise<string> {
  const room = await bob.makeRoom(name, [ALICE])
  await page.getByRole('button', { name: /^Requests/ }).click()
  await chatNamed(page, name).click()
  await join(page).click()
  await expect(composer(page)).toBeEnabled()
  return room
}

const bodies = async (room: string) => (await bob.messages(room)).map(({ content }) => content.body)

test('signs in to Matrix, and shows a chat with its messages', async ({ page }) => {
  // Before Meron knows of the account: all of it is history.
  const alice = await MatrixUser.signIn(server, 'alice')
  const room = await bob.makeRoom('Rowing club', [ALICE])
  await alice.call('POST', `/join/${encodeURIComponent(room)}`, {})
  await bob.say(room, 'The boats are back in the water.')

  await open(page)
  await page.keyboard.press(`${modKey()}+,`)
  await page.getByRole('button', { name: 'Add account' }).first().click()
  await page.getByRole('tab', { name: 'Chat' }).click()
  const dialog = page.getByRole('dialog').filter({ has: page.getByRole('tab') })
  await dialog.getByRole('button', { name: 'Matrix' }).click()
  for (const answer of [server, 'alice', MATRIX_PASSWORD]) {
    const field = dialog.locator('form input')
    await expect(field).toHaveValue('')
    await field.fill(answer)
    await field.press('Enter')
    await expect(field.and(dialog.locator(`[value="${answer}"]`))).toHaveCount(0)
  }
  await expect(dialog).toBeHidden()

  await accountTile(page).click()
  await chatNamed(page, 'Rowing club').click()
  await expect(said(page, 'The boats are back in the water.')).toBeVisible()
})

test('searches the open chat, back to a message that is not loaded', async ({ page }) => {
  await openChats(page)
  const room = await joinRoom(page, 'Allotment')
  await bob.say(room, 'The shed key is under the blue pot.')
  for (let i = 1; i <= 70; i++) await bob.say(room, `Row ${i} is weeded.`)
  await bob.say(room, 'Who has the shed key now?')
  await expect(said(page, 'Who has the shed key now?')).toBeVisible()
  // Opened anew, it has the newest ones only.
  await page.reload()
  await accountTile(page).click()
  await chatNamed(page, 'Allotment').click()
  await expect(said(page, 'Who has the shed key now?')).toBeVisible()
  await expect(said(page, 'under the blue pot')).toHaveCount(0)

  await composer(page).click()
  await page.keyboard.press(`${modKey()}+f`)
  const search = page.getByRole('search')
  await expect(search.getByRole('textbox')).toBeFocused()
  await page.keyboard.type('shed key')
  await expect(search.getByRole('status')).toHaveText('1/2')
  await page.keyboard.press('Enter')
  await expect(search.getByRole('status')).toHaveText('2/2')
  await expect(said(page, 'under the blue pot')).toBeInViewport()
  await search.getByRole('button', { name: 'Next match' }).click()
  await expect(said(page, 'Who has the shed key now?')).toBeInViewport()
  await search.getByRole('textbox').press('Escape')
  await expect(search).toHaveCount(0)
})

test('sends messages, and shows the answers as they come', async ({ page }) => {
  await openChats(page)
  const room = await joinRoom(page, 'Seed swap')
  await composer(page).fill('I have too many tomatoes.')
  await composer(page).press('Enter')
  await expect(composer(page)).toHaveValue('')
  await expect.poll(() => bodies(room)).toEqual(['I have too many tomatoes.'])

  await bob.say(room, 'I will take six.')
  await expect(said(page, 'I will take six.')).toBeVisible()
})

test('records a voice message', async ({ page }) => {
  // Playwright's WebKit for Linux can't. Chromium does in tests/server/chat.spec.ts.
  test.skip(await page.evaluate(() => typeof MediaRecorder === 'undefined'), 'this browser has no recorder')
  await giveMicrophone(page)
  await openChats(page)
  await sendVoiceMessage(page, bob, await joinRoom(page, 'Bell ringers'))
})

test('shows pictures of people and chats, and what a link leads to', async ({ page }) => {
  const loaded = (picture: Locator) =>
    expect.poll(() => picture.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)
  await openChats(page)
  const room = await joinRoom(page, 'Orchard')
  await bob.say(room, 'The pears are ripe.')
  await expect(said(page, 'The pears are ripe.')).toBeVisible()
  await expect(said(page, 'The pears are ripe.').locator('img')).toHaveCount(0)

  // It shows without opening the chat again.
  await bob.call('PUT', `/profile/${encodeURIComponent(bob.id)}/avatar_url`, {
    avatar_url: await bob.upload(solidPng(200, 200)),
  })
  await bob.call('PUT', `/rooms/${encodeURIComponent(room)}/state/m.room.avatar`, {
    url: await bob.upload(solidPng(300, 200)),
  })
  // In the list, not its tab.
  await loaded(chatNamed(page, 'Orchard').first().locator('img'))
  await loaded(said(page, 'The pears are ripe.').locator('img'))

  const url = 'https://example.org/pears'
  await bob.say(room, `Look: ${url}`, {
    'com.beeper.linkpreviews': [
      {
        matched_url: url,
        'og:title': 'Keeping pears',
        'og:description': 'In a cool place, not touching.',
        'og:image': await bob.upload(solidPng(400, 200)),
        'og:image:type': 'image/png',
        'og:image:width': 400,
        'og:image:height': 200,
      },
    ],
  })
  const message = said(page, 'Look:')
  await expect(message.getByRole('link', { name: /Keeping pears/ })).toBeVisible()
  await loaded(message.getByRole('button', { name: 'Photo' }).locator('img'))
  if (process.env.MERON_E2E_SHOT) await page.screenshot({ path: process.env.MERON_E2E_SHOT })
})

test('accepts an invitation, and leaves the chat', async ({ page }) => {
  await openChats(page)
  const room = await joinRoom(page, 'Kite flyers')
  await expect.poll(() => bob.membership(room, ALICE)).toBe('join')

  await chatNamed(page, 'Kite flyers').first().click({ button: 'right' })
  await page.getByRole('button', { name: 'Leave', exact: true }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Leave' }).click()
  await expect(chatNamed(page, 'Kite flyers')).toHaveCount(0)
  await expect.poll(() => bob.membership(room, ALICE)).toBe('leave')
})

test('mentions somebody and formats a message, and edits it as it was typed', async ({ page }) => {
  await openChats(page)
  const room = await joinRoom(page, 'Choir')
  const input = composer(page)
  await input.click()
  await input.pressSequentially('Thanks @bo', { delay: 40 })
  await page.getByRole('option').filter({ hasText: 'bob' }).click()
  await expect(input).toHaveValue(/^Thanks @\S+ $/)
  const typed = `${await input.inputValue()}**very** much`
  await input.pressSequentially('**very** much')
  await input.press('Enter')

  await expect.poll(async () => (await bob.messages(room)).length).toBe(1)
  const [sent] = await bob.messages(room)
  expect(sent.content['m.mentions']).toEqual({ user_ids: [bob.id] })
  expect(sent.content.formatted_body).toContain('<strong>very</strong> much')

  await said(page, 'very much').locator('article').click({ button: 'right' })
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  await expect(input).toHaveValue(typed)
  await input.press('End')
  await input.pressSequentially(' indeed')
  await input.press('Enter')
  await expect(said(page, 'very much indeed')).toBeVisible()
  await expect
    .poll(async () => (await bob.messages(room)).at(-1)?.content['m.new_content']?.formatted_body)
    .toContain('<strong>very</strong> much indeed')
})

test('writes and reacts with any emoji', async ({ page }) => {
  const shot = (name: string) => page.screenshot({ path: test.info().outputPath(`${name}.png`) })
  await openChats(page)
  const room = await joinRoom(page, 'Lake house')
  const input = composer(page)
  await input.fill('Who is in?')
  await input.press('Home')
  const emoji = page.getByRole('button', { name: 'Emoji', exact: true })
  const search = page.getByRole('textbox', { name: 'Search emoji' })
  await emoji.click()
  await expect(page.getByRole('button', { name: 'Emoji 😀', exact: true })).toBeInViewport()
  await page.waitForTimeout(500)
  await shot('picker')
  await search.fill('rowing')
  const boat = page.getByRole('button', { name: 'Emoji 🚣', exact: true })
  await boat.click()
  await expect(input).toHaveValue('🚣Who is in?')
  // What is typed next looks for another, rather than going into the message.
  // Not only at once: the caret is put back a moment later.
  await page.waitForTimeout(500)
  await expect(search).toBeFocused()
  await page.keyboard.type(' ')
  await expect(search).toHaveValue('rowing ')
  await expect(input).toHaveValue('🚣Who is in?')
  await boat.click()
  await expect(input).toHaveValue('🚣🚣Who is in?')
  await shot('picked')
  await page.keyboard.press('Escape')
  await expect(search).toHaveCount(0)
  await expect(input).toBeFocused()
  await input.press('Enter')
  await expect.poll(() => bodies(room)).toEqual(['🚣🚣Who is in?'])

  await expect(page.getByRole('button', { name: 'Attach files' })).toBeVisible()
  await page.getByRole('button', { name: 'Text formatting' }).click()
  await page.getByRole('button', { name: 'Bold' }).waitFor()
  await shot('menu')
  await page.keyboard.press('Escape')
  await page.setViewportSize({ width: 400, height: 700 })
  await page.waitForTimeout(500)
  await shot('narrow')
  await expect(input).toBeInViewport()
  await page.setViewportSize({ width: 1280, height: 800 })

  await said(page, 'Who is in?').locator('article').click({ button: 'right' })
  await shot('message-menu')
  await page.getByRole('button', { name: 'More emoji' }).click()
  await search.fill('pumpkin')
  await shot('react')
  await page.getByRole('button', { name: 'React 🎃', exact: true }).click()
  await expect(said(page, 'Who is in?').getByRole('button', { name: '🎃 1' })).toBeVisible()
})

test('shows a draft in the list, also after a restart', async ({ page }) => {
  await openChats(page)
  const room = await joinRoom(page, 'Allotment')
  await bob.say(room, 'Beans or peas?')
  await composer(page).fill('Both, if')
  const row = chatNamed(page, 'Allotment').first()
  await expect(row).toContainText('Beans or peas?')
  await chatNamed(page, 'Choir').first().click()
  await expect(row).toContainText('Draft Both, if')
  await page.waitForTimeout(1_000)
  // Nothing of it is left in the page.
  await openChats(page)
  await expect(row).toContainText('Draft Both, if')
  await page.screenshot({ path: test.info().outputPath('draft.png') })
  await row.click()
  await expect(composer(page)).toHaveValue('Both, if')
})

test('scrolls the messages on behind the bar and the message box, and ends above it', async ({ page }) => {
  await openChats(page)
  const room = await joinRoom(page, 'Tide tables')
  // The full stop keeps the day apart from the time shown after it: "day 2" at 4:19 is no "day 24".
  for (let day = 1; day <= 24; day++) await bob.say(room, `High water on day ${day}.`)
  const last = said(page, 'High water on day 24.')
  await expect(last).toBeInViewport()
  const box = composer(page)
  const gap = async () =>
    (await box.boundingBox())!.y - (await last.boundingBox())!.y - (await last.boundingBox())!.height
  expect(await gap()).toBeGreaterThan(0)
  // The box grows upwards, and the messages with it.
  await box.fill('One\nTwo\nThree\nFour')
  await expect.poll(gap).toBeGreaterThan(0)
  await last.hover()
  await page.mouse.wheel(0, -260)
  await page.screenshot({ path: test.info().outputPath('behind.png') })
  await box.fill('')
})

test('shows who is in a group, and writes to one of them', async ({ page }) => {
  const shot = (name: string) => page.screenshot({ path: test.info().outputPath(`${name}.png`) })
  await openChats(page)
  const room = await joinRoom(page, 'Map makers')
  await bob.say(room, 'Ink or pencil?')
  await expect(said(page, 'Ink or pencil?')).toBeVisible()
  await page.getByTitle('Members').click()
  const members = page.getByRole('complementary', { name: 'Members' })
  await expect(members.getByRole('listitem')).toHaveCount(2)
  await expect(members.getByRole('listitem').first()).toContainText('You')
  await shot('members')
  await members.getByRole('listitem').filter({ hasText: 'bob' }).click()
  await shot('person')
  await page.getByRole('button', { name: 'Send a message' }).click()
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await expect(page.getByRole('heading', { level: 2, name: /bob/ })).toBeVisible()
  await expect(said(page, 'Ink or pencil?')).toHaveCount(0)
})

test('lists chats on a board and in a smart folder', async ({ page }) => {
  const shot = (name: string) => page.screenshot({ path: test.info().outputPath(`${name}.png`) })
  await openChats(page)
  const room = await joinRoom(page, 'Bird watchers')
  await bob.say(room, 'A kingfisher by the bridge.')
  await expect(said(page, 'A kingfisher by the bridge.')).toBeVisible()

  await invoke(page, 'app.prefsSet', {
    key: 'kanban_boards',
    value: [{ id: 'kb-1', name: 'Week', columns: [{ accountId: MAILBOX, folderId: 'INBOX' }] }],
  })
  await page.reload()
  await page.getByTitle(/^Week/).click()
  await page.getByRole('button', { name: 'Add column', exact: true }).click()
  const picker = page.getByRole('dialog', { name: 'Add columns' })
  await picker.getByText('All', { exact: true }).click()
  await shot('picker')
  await picker.getByRole('button', { name: /^(Add|Done)/ }).last().click()
  const column = page.getByRole('region', { name: /Matrix/ })
  await column.getByText('Bird watchers').click()
  await expect(said(page, 'A kingfisher by the bridge.')).toBeVisible()
  await expect(column).toBeVisible()
  await bob.say(room, 'And a heron.')
  await expect(said(page, 'And a heron.')).toBeVisible()
  await shot('board')

  await page.getByTitle('More', { exact: true }).first().click()
  await page.getByText('Add smart folder', { exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'Add smart folder' })
  await dialog.getByLabel('Name', { exact: true }).fill('Outdoors')
  await dialog.getByText('Inbox', { exact: true }).first().click()
  await dialog.getByText('Bird watchers', { exact: true }).click()
  await shot('smart-folder-dialog')
  await dialog.getByRole('button', { name: 'Done' }).click()
  const list = page.locator('[data-thread-list]')
  await list.getByText('Bird watchers').click()
  await expect(said(page, 'And a heron.')).toBeVisible()
  await expect(list).toBeVisible()
  await shot('smart-folder')
  // A mail opened from the list takes the chat's place.
  await list.locator('button').filter({ hasNotText: 'Bird watchers' }).last().click()
  await expect(said(page, 'And a heron.')).toHaveCount(0)
})

test('pauses the account, and catches up once it is resumed', async ({ page }) => {
  await openChats(page)
  const room = await joinRoom(page, 'Book club')
  await bob.say(room, 'Chapter four, then.')
  await expect(said(page, 'Chapter four, then.')).toBeVisible()
  await composer(page).fill('I have not')

  await accountTile(page).click({ button: 'right' })
  await page.getByRole('button', { name: 'Pause account' }).click()
  await expect(page.getByText('This account is paused')).toBeVisible()
  await expect(composer(page)).toHaveCount(0)
  await bob.say(room, 'Or five?')
  // Long enough for it to come, if it did.
  await page.waitForTimeout(3_000)
  await expect(said(page, 'Or five?')).toHaveCount(0)
  await expect(said(page, 'Chapter four, then.')).toBeVisible()

  await page.getByRole('button', { name: 'Resume', exact: true }).click()
  await expect(said(page, 'Or five?')).toBeVisible()
  await expect(composer(page)).toHaveValue('I have not')
  await composer(page).press('Enter')
  await expect.poll(() => bodies(room)).toEqual(['Chapter four, then.', 'Or five?', 'I have not'])
})

test('has the chats after a restart, and sends nothing twice', async ({ page }) => {
  await openChats(page)
  const room = await joinRoom(page, 'Night sky')
  for (const text of ['Clear tonight.', 'Bring the telescope.']) {
    await composer(page).fill(text)
    await composer(page).press('Enter')
  }
  await expect.poll(() => bodies(room)).toEqual(['Clear tonight.', 'Bring the telescope.'])

  await page.goto('about:blank')
  await meron.stop()
  await bob.say(room, 'On my way.')
  meron = await startMeronWeb({ keyring: 'file', after: meron })

  await openChats(page)
  await chatNamed(page, 'Night sky').click()
  await expect(said(page, 'On my way.')).toBeVisible()
  await expect(page.locator('[data-message] article')).toHaveCount(3)
  await composer(page).fill('See you there.')
  await composer(page).press('Enter')
  await expect
    .poll(() => bodies(room))
    .toEqual(['Clear tonight.', 'Bring the telescope.', 'On my way.', 'See you there.'])
})
