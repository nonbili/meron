// The multi-user gateway (server/, built with `bun run build:server`), serving
// the web app `bun run build:web` built, to users of the test mail server.
import { request } from '@playwright/test'
import path from 'node:path'
import { REPO_ROOT, coreBinary, makeProfile, requireBuilt, startApp } from './appProcess'
import { TEST_PASSWORD, freePort, type MailServer } from './mailServer'

const SERVER_BINARY = path.join(REPO_ROOT, 'server/meron-server')
const STATIC = path.join(REPO_ROOT, 'desktop/frontend/dist')

export interface MeronServer {
  baseURL: string
  profile: string
}

/** `settings` are added to the gateway's own, given its address; an undefined one is left out. */
export async function startMeronServer(
  mail: MailServer,
  settings: (baseURL: string) => NodeJS.ProcessEnv = () => ({}),
): Promise<MeronServer> {
  const binary = requireBuilt(process.env.MERON_E2E_SERVER_BINARY || SERVER_BINARY, 'build:server')
  const core = coreBinary()
  requireBuilt(path.join(STATIC, 'index.html'), 'build:web')
  const profile = makeProfile('meron-server')
  const port = await freePort()
  // None of the settings of a gateway the developer runs.
  const baseURL = `http://127.0.0.1:${port}`
  const inherited = Object.entries(process.env).filter(([name]) => !name.startsWith('MERON_SERVER_'))
  const env = {
    ...Object.fromEntries(inherited),
    HOME: profile,
    MERON_SERVER_LISTEN: `127.0.0.1:${port}`,
    MERON_SERVER_DATA: path.join(profile, 'data'),
    // In the profile, to go with it, rather than in /dev/shm.
    MERON_SERVER_CACHE: path.join(profile, 'cache'),
    MERON_SERVER_CORE: core,
    MERON_SERVER_STATIC: STATIC,
    MERON_SERVER_IMAP: `127.0.0.1:${mail.imapPort}:none`,
    MERON_SERVER_SMTP: `127.0.0.1:${mail.smtpPort}:none`,
    // The run is over plain HTTP.
    MERON_SERVER_INSECURE_COOKIES: '1',
    ...settings(baseURL),
  }
  await startApp({ name: 'meron-server', binary, profile, env, healthURL: `${baseURL}/healthz` })
  return { baseURL, profile }
}

/** Signs `email` in with their mailbox's password; returns the session's storage state file. */
export async function signInToServer(server: MeronServer, email: string): Promise<string> {
  const context = await request.newContext({ baseURL: server.baseURL, extraHTTPHeaders: { Origin: server.baseURL } })
  try {
    const response = await context.post('/sign-in', { form: { email, password: TEST_PASSWORD }, maxRedirects: 0 })
    if (response.status() !== 303) throw new Error(`meron-server sign-in: ${response.status()} ${await response.text()}`)
    const file = path.join(server.profile, 'signed-in.json')
    await context.storageState({ path: file })
    return file
  } finally {
    await context.dispose()
  }
}
