// A minimal IMAP client for seeding and checking the test mail server: plain
// text on loopback, one command at a time, complete lines only.
import net from 'node:net'
import { TEST_PASSWORD } from './mailServer'

export class ImapSession {
  private buffer = ''
  private tag = 0
  private waiters: Array<() => void> = []
  private closed: Promise<never>

  private constructor(private socket: net.Socket) {
    socket.setTimeout(30_000, () => socket.destroy(new Error('IMAP command timed out')))
    socket.on('data', (data) => {
      this.buffer += data.toString()
      for (const wake of this.waiters.splice(0)) wake()
    })
    this.closed = new Promise<never>((_, reject) => {
      socket.once('error', reject)
      socket.once('close', () => reject(new Error(`IMAP connection closed:\n${this.buffer}`)))
    })
    this.closed.catch(() => {})
  }

  static async open(port: number, user: string): Promise<ImapSession> {
    const session = new ImapSession(net.connect(port, '127.0.0.1'))
    try {
      await session.waitFor('* OK')
      await session.run(`LOGIN "${user}" "${TEST_PASSWORD}"`)
    } catch (error) {
      session.socket.destroy()
      throw error
    }
    return session
  }

  /** Runs one command and returns its untagged response lines; NO or BAD throws. */
  async run(command: string): Promise<string[]> {
    const tag = this.nextTag()
    this.socket.write(`${tag} ${command}\r\n`)
    return this.untaggedUntil(`${tag} `)
  }

  /** APPENDs a raw RFC 5322 message, unread unless `flags` say otherwise. */
  async append(mailbox: string, raw: string, flags: string[] = []) {
    const message = Buffer.from(raw.replace(/\r?\n/g, '\r\n'))
    const tag = this.nextTag()
    const flagList = flags.length > 0 ? ` (${flags.join(' ')})` : ''
    this.socket.write(`${tag} APPEND "${mailbox}"${flagList} {${message.length}}\r\n`)
    // The server refuses an APPEND (say, to a missing mailbox) in place of
    // asking for the message.
    const line = await this.waitFor('+', `${tag} `)
    if (line.startsWith(`${tag} `)) return
    this.socket.write(message)
    this.socket.write('\r\n')
    await this.untaggedUntil(`${tag} `)
  }

  /** UIDs in `mailbox` matching a SEARCH `criteria`, such as `BODY "token"`. */
  async search(mailbox: string, criteria: string): Promise<number[]> {
    await this.run(`EXAMINE "${mailbox}"`)
    const lines = await this.run(`UID SEARCH ${criteria}`)
    return lines
      .filter((line) => line.startsWith('* SEARCH'))
      .flatMap((line) => line.slice('* SEARCH'.length).trim().split(/\s+/).filter(Boolean).map(Number))
  }

  /** Sets or clears \Seen on the messages in `mailbox` matching `criteria`; returns their UIDs. */
  async setSeen(mailbox: string, criteria: string, seen: boolean): Promise<number[]> {
    await this.run(`SELECT "${mailbox}"`)
    const lines = await this.run(`UID SEARCH ${criteria}`)
    const uids = lines
      .filter((line) => line.startsWith('* SEARCH'))
      .flatMap((line) => line.slice('* SEARCH'.length).trim().split(/\s+/).filter(Boolean))
    if (uids.length > 0) await this.run(`UID STORE ${uids.join(',')} ${seen ? '+' : '-'}FLAGS.SILENT (\\Seen)`)
    return uids.map(Number)
  }

  async close() {
    try {
      await this.run('LOGOUT')
    } catch {
      // The server hangs up on LOGOUT.
    } finally {
      this.socket.end()
    }
  }

  private nextTag() {
    this.tag += 1
    return `a${this.tag}`
  }

  // The untagged lines before the line starting with `done`, consumed.
  private async untaggedUntil(done: string): Promise<string[]> {
    await this.waitFor(done)
    const lines = this.buffer.split('\r\n')
    const end = lines.findIndex((line) => line.startsWith(done))
    this.buffer = lines.slice(end + 1).join('\r\n')
    return lines.slice(0, end).filter((line) => line.startsWith('* '))
  }

  // The first complete line starting with one of `prefixes`; a tagged NO or
  // BAD throws.
  private async waitFor(...prefixes: string[]): Promise<string> {
    for (;;) {
      // The last piece has no CRLF yet: it may be half of a line.
      const line = this.buffer
        .split('\r\n')
        .slice(0, -1)
        .find((candidate) => prefixes.some((prefix) => candidate.startsWith(prefix)))
      if (line !== undefined) {
        if (/^\S+ (NO|BAD)/.test(line)) throw new Error(`IMAP: ${line}`)
        return line
      }
      await Promise.race([new Promise<void>((resolve) => this.waiters.push(resolve)), this.closed])
    }
  }
}

/** Opens a session as `user`, runs `body`, and logs out. */
export async function withImap<T>(port: number, user: string, body: (imap: ImapSession) => Promise<T>): Promise<T> {
  const imap = await ImapSession.open(port, user)
  try {
    return await body(imap)
  } finally {
    await imap.close()
  }
}

/** The test mail server's IMAP port, set by global-setup.ts. */
export function imapPort(): number {
  const port = Number(process.env.MERON_E2E_IMAP_PORT)
  if (!port) throw new Error('MERON_E2E_IMAP_PORT is not set: global setup has not run')
  return port
}
