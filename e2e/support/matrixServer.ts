// A throwaway Synapse, the usual Matrix homeserver, in a container: plain HTTP
// on loopback, connected to no other server. Everything it stores goes with the
// container. Needs nothing but Node or Bun, as the Rust tests use it too
// (scripts/with-matrix-server.ts).
import { execFileSync } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { onCleanup } from './cleanup'
import { freePort } from './mailServer'

export const MATRIX_SERVER_IMAGE = 'matrixdotorg/synapse:v1.167.1'
/** Of every account on it. */
export const MATRIX_PASSWORD = 'secret'

const secret = () => randomBytes(32).toString('base64').replace(/=+$/, '')

/** Tests sign in and make rooms faster than people do. */
const UNLIMITED = { per_second: 1000, burst_count: 1000 }

// JSON is YAML too.
const homeserver = () => ({
  server_name: 'localhost',
  listeners: [{ port: 8008, type: 'http', resources: [{ names: ['client'] }] }],
  database: { name: 'sqlite3', args: { database: '/tmp/homeserver.db' } },
  media_store_path: '/tmp/media',
  pid_file: '/tmp/homeserver.pid',
  signing_key: `ed25519 a_test ${secret()}`,
  macaroon_secret_key: secret(),
  form_secret: secret(),
  trusted_key_servers: [],
  federation_domain_whitelist: [],
  report_stats: false,
  enable_registration: true,
  enable_registration_without_verification: true,
  rc_message: UNLIMITED,
  rc_registration: UNLIMITED,
  rc_room_creation: UNLIMITED,
  rc_login: { address: UNLIMITED, account: UNLIMITED, failed_attempts: UNLIMITED },
  rc_joins: { local: UNLIMITED, remote: UNLIMITED },
  rc_invites: { per_room: UNLIMITED, per_user: UNLIMITED, per_issuer: UNLIMITED },
})

/** Starts it with accounts of these names. The address is where Meron and `MatrixUser` find it. */
export async function startMatrixServer(names: string[]): Promise<string> {
  const config = mkdtempSync(path.join(tmpdir(), 'meron-e2e-matrix-'))
  onCleanup(() => rmSync(config, { recursive: true, force: true }))
  writeFileSync(path.join(config, 'homeserver.yaml'), JSON.stringify(homeserver()))
  const port = await freePort()
  const container = execFileSync(
    'docker',
    [
      'run',
      '-d',
      '--rm',
      // Who can read the settings.
      '--user',
      `${process.getuid?.() ?? 0}:${process.getgid?.() ?? 0}`,
      // :Z relabels the bind mount for SELinux hosts; harmless elsewhere.
      '-v',
      `${config}:/conf:ro,Z`,
      '-e',
      'SYNAPSE_CONFIG_PATH=/conf/homeserver.yaml',
      '-p',
      `127.0.0.1:${port}:8008`,
      MATRIX_SERVER_IMAGE,
    ],
    { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] },
  ).trim()
  onCleanup(() => {
    try {
      execFileSync('docker', ['stop', '-t', '1', container], { stdio: 'ignore' })
    } catch {
      // Already stopped.
    }
  })
  const base = `http://127.0.0.1:${port}`
  try {
    await waitForServer(base)
    for (const name of names) {
      await request(base, 'POST', '/register', {
        username: name,
        password: MATRIX_PASSWORD,
        inhibit_login: true,
        auth: { type: 'm.login.dummy' },
      })
    }
  } catch (error) {
    try {
      console.error(execFileSync('docker', ['logs', '--tail', '50', container], { encoding: 'utf8' }))
    } catch {
      // The container may already be gone.
    }
    throw error
  }
  return base
}

async function waitForServer(base: string, timeoutMs = 90_000) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    const answer = await fetch(`${base}/_matrix/client/versions`).catch(() => null)
    if (answer?.ok) return
    await new Promise((resolve) => setTimeout(resolve, 300))
  }
  throw new Error(`the Matrix server did not become ready at ${base}`)
}

async function request(base: string, method: string, endpoint: string, body?: unknown, token?: string) {
  const answer = await fetch(`${base}/_matrix/client/v3${endpoint}`, {
    method,
    headers: token ? { authorization: `Bearer ${token}` } : {},
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  const json = (await answer.json()) as any
  if (!answer.ok) throw new Error(`${method} ${endpoint}: ${answer.status} ${JSON.stringify(json)}`)
  return json
}

export interface MatrixEvent {
  type: string
  event_id: string
  sender: string
  content: Record<string, any>
}

/** Somebody on the server who uses another app than Meron. */
export class MatrixUser {
  private constructor(
    private readonly base: string,
    private readonly token: string,
    readonly id: string,
  ) {}

  static async signIn(base: string, name: string): Promise<MatrixUser> {
    const session = await request(base, 'POST', '/login', {
      type: 'm.login.password',
      identifier: { type: 'm.id.user', user: name },
      password: MATRIX_PASSWORD,
    })
    return new MatrixUser(base, session.access_token, session.user_id)
  }

  call(method: string, endpoint: string, body?: unknown) {
    return request(this.base, method, endpoint, body, this.token)
  }

  /** A group without encryption, to which these people are invited. */
  async makeRoom(name: string, invite: string[]): Promise<string> {
    const room = await this.call('POST', '/createRoom', { preset: 'private_chat', name, invite })
    return room.room_id
  }

  /** Puts a picture on the server. Returns its address there. */
  async upload(png: Buffer): Promise<string> {
    const answer = await fetch(`${this.base}/_matrix/media/v3/upload`, {
      method: 'POST',
      headers: { authorization: `Bearer ${this.token}`, 'content-type': 'image/png' },
      body: new Uint8Array(png),
    })
    if (!answer.ok) throw new Error(`upload: ${answer.status}`)
    return ((await answer.json()) as { content_uri: string }).content_uri
  }

  /** What is at an address on the server. */
  async download(address: string): Promise<Buffer> {
    const place = address.replace(/^mxc:\/\//, '')
    const answer = await fetch(`${this.base}/_matrix/client/v1/media/download/${place}`, {
      headers: { authorization: `Bearer ${this.token}` },
    })
    if (!answer.ok) throw new Error(`download: ${answer.status}`)
    return Buffer.from(await answer.arrayBuffer())
  }

  async say(room: string, body: string, more: Record<string, unknown> = {}) {
    const txn = randomBytes(8).toString('hex')
    const to = `/rooms/${encodeURIComponent(room)}/send/m.room.message/${txn}`
    await this.call('PUT', to, { msgtype: 'm.text', body, ...more })
  }

  /** The messages in a room, the oldest first, edits as messages of their own. */
  async messages(room: string): Promise<MatrixEvent[]> {
    const page = await this.call('GET', `/rooms/${encodeURIComponent(room)}/messages?dir=b&limit=100`)
    return page.chunk.filter((event: MatrixEvent) => event.type === 'm.room.message').reverse()
  }

  /** Whether somebody is in a room: "join", "invite", "leave". */
  async membership(room: string, user: string): Promise<string> {
    const state = `/rooms/${encodeURIComponent(room)}/state/m.room.member/${encodeURIComponent(user)}`
    return (await this.call('GET', state)).membership
  }
}
