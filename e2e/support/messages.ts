// Raw messages the suite seeds into the mail server. Fictional people only.

export const ALICE = 'alice@mail.test'
export const BOB = 'bob@mail.test'
/** A second mailbox of Bob's, for tests to add and remove. */
export const STUDIO = 'studio@mail.test'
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
  /** More header lines. */
  headers?: string[]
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
  headers: extra = [],
}: MessageOptions) {
  const headers = [
    `From: ${from}`,
    `To: ${to}`,
    `Subject: ${subject}`,
    `Message-ID: ${messageId}`,
    `Date: ${date.toUTCString()}`,
    ...(replyTo.length > 0 ? [`In-Reply-To: ${replyTo.at(-1)}`, `References: ${replyTo.join(' ')}`] : []),
    ...extra,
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

/** A mail with what the app works on inside its frame: a picture of its own, a
 *  link, a code block, a table wider than any bubble and a quote. */
export function richMail(subject: string): string {
  const [headers] = message({ subject, html: '' }).split('\nContent-Type:')
  // 40x30, plain blue.
  const picture =
    'iVBORw0KGgoAAAANSUhEUgAAACgAAAAeCAIAAADRv8uKAAAAK0lEQVR42u3NMQ0AAAgDsMlBE4qRhQw4mvRvqudExGKxWCwWi8VisVj8N1682As7ByZKpAAAAABJRU5ErkJggg=='
  const html = `<html><body>
<p>The drawing, as promised:</p>
<img id="drawing" src="cid:drawing@mail.test" alt="Drawing" width="40" height="30">
<p>More at <a href="https://workshop.test/notes">the workshop</a>.</p>
<pre>make the-shelf --width 80</pre>
${paragraphs('A step in building the shelf', 60)
  .split('\n\n')
  .map((text) => `<p>${text}</p>`)
  .join('\n')}
<p>Mind the walnut offcut.</p>
<table width="1600"><tr><td width="1500">Wide</td><td>Far column</td></tr></table>
<blockquote type="cite"><p>Could you send the drawing?</p></blockquote>
</body></html>`
  return [
    headers,
    'Content-Type: multipart/related; boundary="rich"',
    '',
    '--rich',
    'Content-Type: text/html; charset=utf-8',
    '',
    html,
    '--rich',
    'Content-Type: image/png; name="drawing.png"',
    'Content-ID: <drawing@mail.test>',
    'Content-Disposition: inline; filename="drawing.png"',
    'Content-Transfer-Encoding: base64',
    '',
    picture,
    '--rich--',
    '',
  ].join('\n')
}
