// What starting meron-web and meron-server have in common: a throwaway profile,
// a process group of their own, a log, and stopping with the run.
import { spawn, type ChildProcess } from 'node:child_process'
import { createWriteStream, existsSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { keepFiles, onCleanup } from './cleanup'

export const REPO_ROOT = path.resolve(import.meta.dirname, '../..')

/** The full path of a built file the run needs, or an error saying which script builds it. */
export function requireBuilt(file: string, script: string): string {
  if (!existsSync(file)) throw new Error(`${file} is missing: run \`bun run ${script}\` first`)
  // The apps run in their profiles, where a relative path leads elsewhere.
  return path.resolve(file)
}

export function coreBinary(): string {
  const debugCore = path.join(REPO_ROOT, 'meron-core/target/debug/meron-core')
  return requireBuilt(process.env.MERON_E2E_CORE_BINARY || debugCore, 'build:core')
}

/** A temporary folder for `name`'s files, removed after the run unless it keeps them. */
export function makeProfile(name: string): string {
  const profile = mkdtempSync(path.join(tmpdir(), `meron-e2e-${name}-`))
  onCleanup(() => {
    if (keepFiles) console.error(`e2e: kept the ${name} profile and log at ${profile}`)
    else rmSync(profile, { recursive: true, force: true })
  })
  return profile
}

interface AppOptions {
  name: string
  binary: string
  /** From makeProfile. The app runs in it and logs to `<name>.log` there. */
  profile: string
  env: NodeJS.ProcessEnv
  /** Answers 200 once the app is up. */
  healthURL: string
}

/** Starts an app, waits until it answers, and returns what stops it. It stops before its profile is removed anyway. */
export async function startApp({ name, binary, profile, env, healthURL }: AppOptions): Promise<() => Promise<void>> {
  const output = createWriteStream(path.join(profile, `${name}.log`), { flags: 'a' })
  const child = spawn(binary, [], {
    cwd: profile,
    env,
    stdio: ['ignore', 'pipe', 'pipe'],
    // Its own process group, so stopping it also stops the cores it starts.
    detached: true,
  })
  child.stdout?.pipe(output)
  child.stderr?.pipe(output)
  child.once('exit', () => output.end())
  // It couldn't be run at all: unhandled, this would end the run without its
  // cleanup.
  let spawnError: Error | undefined
  child.once('error', (error) => {
    spawnError = error
    output.end()
  })
  // Registered after the profile, so it runs first: the app stops before its
  // files go.
  let stopped = false
  const stop = async () => {
    if (stopped) return
    await stopApp(child)
    stopped = true
  }
  onCleanup(stop, () => {
    if (!stopped) signalGroup(child, 'SIGKILL')
  })
  try {
    await waitForHttp(name, healthURL, child)
  } catch (error) {
    if (spawnError) throw spawnError
    throw new Error(`${(error as Error).message}; rerun with MERON_E2E_KEEP=1 to keep its log`)
  }
  return stop
}

/** Stops the app and the cores it started, killing them if they do not quit in time. */
async function stopApp(child: ChildProcess, graceMs = 5000) {
  if (child.exitCode === null && child.signalCode === null) {
    const exited = new Promise<void>((resolve) => child.once('exit', () => resolve()))
    signalGroup(child, 'SIGTERM')
    const timer = setTimeout(() => signalGroup(child, 'SIGKILL'), graceMs)
    await exited
    clearTimeout(timer)
  }
  // A core can outlive the app, whether it was stopped or died on its own.
  signalGroup(child, 'SIGKILL')
}

/** Signals the app's process group: the app and the cores it started. */
function signalGroup(child: ChildProcess, signal: NodeJS.Signals) {
  if (child.pid === undefined) return
  try {
    process.kill(-child.pid, signal)
  } catch {
    // Already gone.
  }
}

async function waitForHttp(name: string, url: string, child: ChildProcess, timeoutMs = 30_000) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    if (child.exitCode !== null || child.signalCode !== null) {
      throw new Error(`${name} exited (${child.exitCode ?? child.signalCode})`)
    }
    try {
      if ((await fetch(url)).ok) return
    } catch {
      // Not listening yet.
    }
    await new Promise((resolve) => setTimeout(resolve, 200))
  }
  throw new Error(`${name} did not answer at ${url}`)
}
