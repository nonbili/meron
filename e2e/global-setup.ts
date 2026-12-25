// Starts the mail server and the apps under test (the web app, the gateway) once
// for the whole run, seeds the mailbox, and signs in to them. Tests read their
// app's address from MERON_E2E_BASE_URL or MERON_E2E_SERVER_BASE_URL, which
// playwright.config.ts passes on as `baseURL`.
import { chromium, firefox, webkit, type FullConfig } from '@playwright/test'
import { invoke } from './support/app'
import { cleanupAll, cleanupAllNow } from './support/cleanup'
import { withImap } from './support/imap'
import { startImageServer } from './support/imageServer'
import { TEST_PASSWORD, startMailServer, type MailServer } from './support/mailServer'
import { ALICE } from './support/messages'
import { buildSeed } from './seed'
import path from 'node:path'
import { signInToServer, startMeronServer } from './support/meronServer'
import { WEB_PASSWORD, startMeronWeb } from './support/meronWeb'
import { projectSelected } from './support/projects'

export default async function globalSetup(config: FullConfig) {
  // An interrupted run cleans up synchronously, here: on Ctrl-C Playwright
  // exits without waiting for anything asynchronous, and before setup returns
  // it has no teardown to run at all. It does not handle SIGTERM (a cancelled
  // CI job) itself, so that one is passed on once everything is stopped.
  const onSigint = () => cleanupAllNow()
  const onSigterm = () => {
    cleanupAllNow()
    process.off('SIGTERM', onSigterm)
    process.kill(process.pid, 'SIGTERM')
  }
  const stopListening = () => {
    process.off('SIGINT', onSigint)
    process.off('SIGTERM', onSigterm)
  }
  process.on('SIGINT', onSigint)
  process.on('SIGTERM', onSigterm)
  try {
    const imageBase = await startImageServer()
    const mail = await startMailServer()
    process.env.MERON_E2E_IMAP_PORT = String(mail.imapPort)
    process.env.MERON_E2E_SMTP_PORT = String(mail.smtpPort)
    for (const message of buildSeed({ imageBase })) {
      await withImap(mail.imapPort, message.user, (imap) => imap.append(message.mailbox, message.raw, message.flags))
    }

    // Only the apps of the projects that run: `server` is the gateway's, any
    // other the web version's.
    if (config.projects.some(({ name }) => name !== 'server' && projectSelected(name))) await setUpWeb(mail)
    if (projectSelected('server')) await setUpServer(mail)
  } catch (error) {
    stopListening()
    await cleanupAll()
    throw error
  }

  return async () => {
    stopListening()
    await cleanupAll()
  }
}

/** Starts the web app, signs in to it and connects it to Alice's mailbox. */
async function setUpWeb(mail: MailServer) {
  const web = await startMeronWeb()
  process.env.MERON_E2E_BASE_URL = web.baseURL

  // The same remote browser the tests use, when there is one.
  const endpoint = process.env.PW_TEST_CONNECT_WS_ENDPOINT
  const type = { chromium, firefox, webkit }[process.env.MERON_E2E_BROWSER || 'webkit'] ?? webkit
  const browser = endpoint ? await type.connect(endpoint) : await type.launch()
  try {
    const context = await browser.newContext({ baseURL: web.baseURL })
    const page = await context.newPage()
    await page.goto('/')
    await page.getByLabel('Password').fill(WEB_PASSWORD)
    await page.getByRole('button', { name: 'Sign in' }).click()
    await page.waitForURL(`${web.baseURL}/`)
    // Tests start signed in, with this cookie.
    process.env.MERON_E2E_STORAGE_STATE = path.join(web.profile, 'signed-in.json')
    await context.storageState({ path: process.env.MERON_E2E_STORAGE_STATE })
    await invoke(page, 'account.addPassword', {
      email: ALICE,
      display_name: 'Alice',
      sender_name: 'Alice',
      imap_host: '127.0.0.1',
      imap_port: mail.imapPort,
      smtp_host: '127.0.0.1',
      smtp_port: mail.smtpPort,
      username: ALICE,
      password: TEST_PASSWORD,
      tls: false,
      starttls: false,
      smtp_tls: false,
      smtp_starttls: false,
      cert_pin: '',
      smtp_cert_pin: '',
    })
  } finally {
    await browser.close()
  }
}

/** Starts the gateway and signs in to it as Alice, which connects the mailbox. */
async function setUpServer(mail: MailServer) {
  const server = await startMeronServer(mail)
  process.env.MERON_E2E_SERVER_BASE_URL = server.baseURL
  process.env.MERON_E2E_SERVER_STORAGE_STATE = await signInToServer(server, ALICE)
}
