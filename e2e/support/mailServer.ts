// A throwaway Postfix/Dovecot server in a container, the same image and config
// the Go integration tests use (desktop/mailserver_harness_test.go): plaintext
// IMAP and SMTP submission on loopback, with alice@mail.test and bob@mail.test.
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import net from 'node:net'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { onCleanup } from './cleanup'

export const MAIL_SERVER_IMAGE = 'ghcr.io/docker-mailserver/docker-mailserver:16.0.1'
export const MAIL_HOSTNAME = 'mail.test'
export const TEST_PASSWORD = 'testpass'

const DOVECOT_CONF = `auth_allow_cleartext = yes
ssl = no
namespace inbox {
    mailbox Archive {
        auto = subscribe
        special_use = \\Archive
    }
}
`

export interface MailServer {
  container: string
  imapPort: number
  smtpPort: number
}

function requireDocker() {
  try {
    execFileSync('docker', ['version'], { stdio: 'ignore' })
  } catch {
    throw new Error('e2e tests need Docker to run the mail server')
  }
}

export async function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = net.createServer()
    server.once('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address() as net.AddressInfo
      server.close(() => resolve(port))
    })
  })
}

export async function startMailServer(): Promise<MailServer> {
  requireDocker()
  const config = mkdtempSync(path.join(tmpdir(), 'meron-e2e-mail-'))
  onCleanup(() => rmSync(config, { recursive: true, force: true }))
  const files: Record<string, string> = {
    'postfix-accounts.cf': ['alice', 'bob'].map((user) => `${user}@${MAIL_HOSTNAME}|{PLAIN}${TEST_PASSWORD}\n`).join(''),
    'dovecot.cf': DOVECOT_CONF,
    'postfix-master.cf': 'submission/inet/smtpd_tls_security_level=none\nsubmission/inet/smtpd_tls_auth_only=no\n',
  }
  for (const [name, contents] of Object.entries(files)) writeFileSync(path.join(config, name), contents)

  const imapPort = await freePort()
  let smtpPort = await freePort()
  while (smtpPort === imapPort) smtpPort = await freePort()

  const disabled = [
    'AMAVIS',
    'SPAMASSASSIN',
    'CLAMAV',
    'RSPAMD',
    'OPENDKIM',
    'OPENDMARC',
    'POLICYD_SPF',
    'FAIL2BAN',
    'DNSBL',
    'MTA_STS',
    'UPDATE_CHECK',
  ].flatMap((name) => ['-e', `ENABLE_${name}=0`])
  const container = execFileSync(
    'docker',
    [
      'run',
      '-d',
      '--rm',
      '--hostname',
      `mail.${MAIL_HOSTNAME}`,
      // :Z relabels the bind mount for SELinux hosts; harmless elsewhere.
      '-v',
      `${config}:/tmp/docker-mailserver:Z`,
      '-p',
      `127.0.0.1:${imapPort}:143`,
      '-p',
      `127.0.0.1:${smtpPort}:587`,
      '-e',
      'SSL_TYPE=',
      '-e',
      'LOG_LEVEL=warn',
      ...disabled,
      MAIL_SERVER_IMAGE,
    ],
    { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] },
  ).trim()

  const server = { container, imapPort, smtpPort }
  onCleanup(() => stopMailServer(server))
  try {
    await waitForGreeting(imapPort, '* OK')
    await waitForGreeting(smtpPort, '220 ')
  } catch (error) {
    printMailServerLogs(server)
    throw error
  }
  return server
}

export function printMailServerLogs(server: MailServer) {
  try {
    console.error(execFileSync('docker', ['logs', server.container], { encoding: 'utf8' }))
  } catch {
    // The container may already be gone.
  }
}

/** Stops the container, which removes it (`--rm`). Safe to call twice. */
function stopMailServer(server: MailServer) {
  try {
    execFileSync('docker', ['stop', '-t', '1', server.container], { stdio: 'ignore' })
  } catch {
    // Already stopped.
  }
}

async function waitForGreeting(port: number, prefix: string, timeoutMs = 90_000) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    const greeting = await readGreeting(port).catch(() => '')
    if (greeting.startsWith(prefix)) return
    await new Promise((resolve) => setTimeout(resolve, 300))
  }
  throw new Error(`mail server did not become ready on port ${port}`)
}

function readGreeting(port: number): Promise<string> {
  return new Promise((resolve, reject) => {
    const socket = net.connect(port, '127.0.0.1')
    socket.setTimeout(2000, () => socket.destroy(new Error('timeout')))
    socket.once('data', (data) => {
      socket.destroy()
      resolve(data.toString())
    })
    socket.once('error', reject)
    // Docker's port forwarder accepts and hangs up until the server listens.
    socket.once('close', () => resolve(''))
  })
}

/** APPENDs a raw RFC 5322 message to a mailbox, unread unless flags say otherwise. */
export async function imapAppend(
  port: number,
  user: string,
  mailbox: string,
  raw: string,
  flags: string[] = [],
): Promise<void> {
  const message = Buffer.from(raw.replace(/\r?\n/g, '\r\n'))
  const socket = net.connect(port, '127.0.0.1')
  socket.setTimeout(30_000, () => socket.destroy(new Error('IMAP APPEND timed out')))
  let buffer = ''
  const waiters: Array<() => void> = []
  socket.on('data', (data) => {
    buffer += data.toString()
    for (const wake of waiters.splice(0)) wake()
  })
  const closed = new Promise<never>((_, reject) => {
    socket.once('error', reject)
    socket.once('close', () => reject(new Error(`IMAP connection closed:\n${buffer}`)))
  })
  closed.catch(() => {})
  // Resolves once a complete line starts with one of `prefixes`; a tagged NO
  // or BAD throws.
  const waitFor = async (...prefixes: string[]) => {
    for (;;) {
      // The last piece has no CRLF yet: it may be half of a line.
      const line = buffer
        .split('\r\n')
        .slice(0, -1)
        .find((candidate) => prefixes.some((prefix) => candidate.startsWith(prefix)))
      if (line !== undefined) {
        if (/^\S+ (NO|BAD)/.test(line)) throw new Error(`IMAP: ${line}`)
        return
      }
      await Promise.race([new Promise<void>((resolve) => waiters.push(resolve)), closed])
    }
  }
  try {
    await waitFor('* OK')
    socket.write(`a1 LOGIN "${user}" "${TEST_PASSWORD}"\r\n`)
    await waitFor('a1 ')
    const flagList = flags.length > 0 ? ` (${flags.join(' ')})` : ''
    socket.write(`a2 APPEND "${mailbox}"${flagList} {${message.length}}\r\n`)
    // The server refuses an APPEND (say, to a missing mailbox) in place of
    // asking for the message.
    await waitFor('+', 'a2 ')
    socket.write(message)
    socket.write('\r\n')
    await waitFor('a2 ')
    socket.write('a3 LOGOUT\r\n')
  } finally {
    socket.end()
  }
}
