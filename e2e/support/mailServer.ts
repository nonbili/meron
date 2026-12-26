// A throwaway Postfix/Dovecot server in a container, the same image and config
// the Go integration tests use (desktop/mailserver_harness_test.go): plaintext
// IMAP and SMTP submission on loopback, with alice@mail.test, bob@mail.test
// and studio@mail.test.
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import net from 'node:net'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { onCleanup } from './cleanup'

export const MAIL_SERVER_IMAGE = 'ghcr.io/docker-mailserver/docker-mailserver:16.0.1'
export const MAIL_HOSTNAME = 'mail.test'
export const TEST_PASSWORD = 'testpass'

// Each app holds a few connections, and up to three of them have Alice's
// mailbox at once: more than the ten Dovecot allows an address by default.
const DOVECOT_CONF = `auth_allow_cleartext = yes
ssl = no
protocol imap {
    mail_max_userip_connections = 100
}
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

export function requireDocker() {
  try {
    execFileSync('docker', ['version'], { stdio: 'ignore' })
  } catch {
    throw new Error('Docker is needed to run the mail server, and it is not reachable')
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

/** Writes the server's accounts and settings into `dir`, which the container
 *  reads at every start. */
export function writeMailServerConfig(dir: string) {
  const files: Record<string, string> = {
    'postfix-accounts.cf': ['alice', 'bob', 'studio'].map((user) => `${user}@${MAIL_HOSTNAME}|{PLAIN}${TEST_PASSWORD}\n`).join(''),
    'dovecot.cf': DOVECOT_CONF,
    'postfix-master.cf': 'submission/inet/smtpd_tls_security_level=none\nsubmission/inet/smtpd_tls_auth_only=no\n',
  }
  for (const [name, contents] of Object.entries(files)) writeFileSync(path.join(dir, name), contents)
}

/** Starts a container with the settings in `config`, and returns its ID.
 *  `options` go to `docker run` as they are, say a name or a volume. */
export function runMailServer(config: string, imapPort: number, smtpPort: number, options: string[]): string {
  requireDocker()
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
  return execFileSync(
    'docker',
    [
      'run',
      '-d',
      ...options,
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
}

/** Waits until both IMAP and SMTP answer. */
export async function waitForMailServer(imapPort: number, smtpPort: number) {
  await waitForGreeting(imapPort, '* OK')
  await waitForGreeting(smtpPort, '220 ')
}

export async function startMailServer(): Promise<MailServer> {
  const config = mkdtempSync(path.join(tmpdir(), 'meron-e2e-mail-'))
  onCleanup(() => rmSync(config, { recursive: true, force: true }))
  writeMailServerConfig(config)

  const imapPort = await freePort()
  let smtpPort = await freePort()
  while (smtpPort === imapPort) smtpPort = await freePort()

  const container = runMailServer(config, imapPort, smtpPort, ['--rm'])
  const server = { container, imapPort, smtpPort }
  onCleanup(() => stopMailServer(server))
  try {
    await waitForMailServer(imapPort, smtpPort)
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
