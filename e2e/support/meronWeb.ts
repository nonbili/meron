// The web version of Meron (web/, built with `bun run build:web`) against a
// throwaway profile and the debug core, so a run never touches real mail.
import { spawn, spawnSync, type ChildProcess } from 'node:child_process'
import { createWriteStream, existsSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { keepFiles, onCleanup } from './cleanup'
import { freePort } from './mailServer'

export const REPO_ROOT = path.resolve(import.meta.dirname, '../..')
const WEB_BINARY = path.join(REPO_ROOT, 'web/build/bin/meron-web')
const CORE_BINARY = path.join(REPO_ROOT, 'meron-core/target/debug/meron-core')

/** What the run signs in to meron-web with. */
export const WEB_PASSWORD = 'e2e-test-password'

export interface MeronWeb {
  process: ChildProcess
  baseURL: string
  profile: string
  log: string
}

export async function startMeronWeb(): Promise<MeronWeb> {
  const binary = process.env.MERON_E2E_WEB_BINARY || WEB_BINARY
  const core = process.env.MERON_E2E_CORE_BINARY || CORE_BINARY
  if (!existsSync(binary)) throw new Error(`${binary} is missing: run \`bun run build:web\` first`)
  if (!existsSync(core)) throw new Error(`${core} is missing: run \`bun run build:core\` first`)

  const profile = mkdtempSync(path.join(tmpdir(), 'meron-e2e-profile-'))
  onCleanup(() => {
    if (keepFiles) console.error(`e2e: kept the meron-web profile and log at ${profile}`)
    else rmSync(profile, { recursive: true, force: true })
  })
  const port = await freePort()
  const log = path.join(profile, 'meron-web.log')
  const output = createWriteStream(log)
  const env = {
    ...process.env,
    HOME: profile,
    XDG_CONFIG_HOME: path.join(profile, 'config'),
    XDG_CACHE_HOME: path.join(profile, 'cache'),
    XDG_DATA_HOME: path.join(profile, 'data'),
    // No keychain: passwords stay in the core's memory for the run.
    MERON_KEYRING: 'off',
    MERON_CORE_SERVER: core,
    WAILS_SERVER_HOST: '127.0.0.1',
    WAILS_SERVER_PORT: String(port),
  }
  const setPassword = spawnSync(binary, ['--set-password'], { cwd: profile, env, input: `${WEB_PASSWORD}\n` })
  if (setPassword.status !== 0) throw new Error(`meron-web --set-password failed: ${setPassword.stderr}`)
  const child = spawn(binary, [], {
    cwd: profile,
    env,
    stdio: ['ignore', 'pipe', 'pipe'],
    // Its own process group, so stopping it also stops the core it starts.
    detached: true,
  })
  child.stdout?.pipe(output)
  child.stderr?.pipe(output)

  const baseURL = `http://127.0.0.1:${port}`
  child.once('exit', () => output.end())
  const web = { process: child, baseURL, profile, log }
  // Registered after the profile, so it runs first: the app stops before its
  // files go.
  onCleanup(
    () => stopMeronWeb(web),
    () => signalGroup(child, 'SIGKILL'),
  )
  try {
    await waitForHttp(baseURL, child)
  } catch (error) {
    throw new Error(`${(error as Error).message}; rerun with MERON_E2E_KEEP=1 to keep its log`)
  }
  return web
}

/** Stops meron-web and the core it started, killing them if they do not quit in time. */
async function stopMeronWeb(web: MeronWeb, graceMs = 5000) {
  const child = web.process
  if (child.exitCode === null && child.signalCode === null) {
    const exited = new Promise<void>((resolve) => child.once('exit', () => resolve()))
    signalGroup(child, 'SIGTERM')
    const timer = setTimeout(() => signalGroup(child, 'SIGKILL'), graceMs)
    await exited
    clearTimeout(timer)
  }
  // The core can outlive meron-web, whether it was stopped or died on its own.
  signalGroup(child, 'SIGKILL')
}

/** Signals meron-web's process group: meron-web and the core it started. */
function signalGroup(child: ChildProcess, signal: NodeJS.Signals) {
  if (child.pid === undefined) return
  try {
    process.kill(-child.pid, signal)
  } catch {
    // Already gone.
  }
}

async function waitForHttp(url: string, child: ChildProcess, timeoutMs = 30_000) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    if (child.exitCode !== null || child.signalCode !== null) {
      throw new Error(`meron-web exited (${child.exitCode ?? child.signalCode})`)
    }
    try {
      if ((await fetch(`${url}/health`)).ok) return
    } catch {
      // Not listening yet.
    }
    await new Promise((resolve) => setTimeout(resolve, 200))
  }
  throw new Error(`meron-web did not answer at ${url}`)
}
