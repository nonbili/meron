// The web version of Meron (web/, built with `bun run build:web`) against a
// throwaway profile and the debug core, so a run never touches real mail.
import { spawnSync } from 'node:child_process'
import path from 'node:path'
import { REPO_ROOT, coreBinary, makeProfile, requireBuilt, startApp } from './appProcess'
import { freePort } from './mailServer'

const WEB_BINARY = path.join(REPO_ROOT, 'web/build/bin/meron-web')

/** What the run signs in to meron-web with. */
export const WEB_PASSWORD = 'e2e-test-password'

export interface MeronWeb {
  baseURL: string
  profile: string
  /** Before starting it again with the same profile. A run stops it by itself. */
  stop: () => Promise<void>
}

interface WebOptions {
  /** `off` keeps passwords in the core's memory, `file` in the profile, which chats need. */
  keyring?: 'off' | 'file'
  /** One that was stopped, to go on with. */
  after?: MeronWeb
}

export async function startMeronWeb({ keyring = 'off', after }: WebOptions = {}): Promise<MeronWeb> {
  const binary = requireBuilt(process.env.MERON_E2E_WEB_BINARY || WEB_BINARY, 'build:web')
  const core = coreBinary()
  const profile = after?.profile ?? makeProfile('meron-web')
  const port = after ? Number(new URL(after.baseURL).port) : await freePort()
  const env = {
    ...process.env,
    HOME: profile,
    XDG_CONFIG_HOME: path.join(profile, 'config'),
    XDG_CACHE_HOME: path.join(profile, 'cache'),
    XDG_DATA_HOME: path.join(profile, 'data'),
    // Never the real keychain.
    MERON_KEYRING: keyring,
    MERON_CORE_SERVER: core,
    WAILS_SERVER_HOST: '127.0.0.1',
    WAILS_SERVER_PORT: String(port),
  }
  if (!after) {
    const setPassword = spawnSync(binary, ['--set-password'], { cwd: profile, env, input: `${WEB_PASSWORD}\n` })
    if (setPassword.status !== 0) throw new Error(`meron-web --set-password failed: ${setPassword.stderr}`)
  }
  const baseURL = `http://127.0.0.1:${port}`
  const stop = await startApp({ name: 'meron-web', binary, profile, env, healthURL: `${baseURL}/health` })
  return { baseURL, profile, stop }
}
