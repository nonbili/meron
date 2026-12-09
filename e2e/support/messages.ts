// Raw messages the suite seeds into the mail server. Fictional people only.

export const ALICE = 'alice@mail.test'
export const BOB = 'bob@mail.test'
const BOB_FROM = `Bob Example <${BOB}>`

let sequence = 0

interface MessageOptions {
  subject: string
  from?: string
  to?: string
  /** Defaults to a fresh one. */
  messageId?: string
  /** The thread so far, oldest first: sets In-Reply-To and References. */
  replyTo?: string[]
  date?: Date
  html?: string
  text?: string
}

export function newMessageId() {
  sequence += 1
  return `<e2e-${Date.now()}-${sequence}@mail.test>`
}

export function message({
  subject,
  from = BOB_FROM,
  to = ALICE,
  messageId = newMessageId(),
  replyTo = [],
  date = new Date(),
  html,
  text,
}: MessageOptions) {
  const headers = [
    `From: ${from}`,
    `To: ${to}`,
    `Subject: ${subject}`,
    `Message-ID: ${messageId}`,
    `Date: ${date.toUTCString()}`,
    ...(replyTo.length > 0 ? [`In-Reply-To: ${replyTo.at(-1)}`, `References: ${replyTo.join(' ')}`] : []),
    'MIME-Version: 1.0',
    `Content-Type: text/${html === undefined ? 'plain' : 'html'}; charset=utf-8`,
  ]
  return [...headers, '', html ?? text ?? ''].join('\n')
}

/** HTML a few screens tall: `sections` stories, each a picture and a paragraph. */
export function tallHtml(sections: number, pictureUrl: (index: number) => string) {
  const body = Array.from(
    { length: sections },
    (_, index) => `<h2>Story ${index + 1}</h2>
<img src="${pictureUrl(index)}" width="560" height="120" alt="Story ${index + 1}">
<p>Paragraph ${index + 1}: the quick brown fox jumps over the lazy dog, again and again, so this
section takes up a few lines of the message on any reasonable window width.</p>`,
  ).join('\n')
  return `<html><body>${body}</body></html>`
}

/** A newsletter far taller than any window, with remote pictures that never load. */
export function tallNewsletter(subject: string) {
  return message({
    subject,
    from: 'Weekly Digest <digest@news.test>',
    html: tallHtml(40, (index) => `https://images.news.test/story-${index + 1}.png`),
  })
}

/** Plain text of about `lines` lines, so a message has a predictable height. */
export function paragraphs(label: string, lines: number) {
  return Array.from({ length: lines }, (_, index) => `${label}, line ${index + 1}.`).join('\n\n')
}
