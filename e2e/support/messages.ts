// Raw messages the suite seeds into the mail server. Fictional people only.

export const ALICE = 'alice@mail.test'

let sequence = 0

interface MessageOptions {
  subject: string
  from?: string
  to?: string
  html: string
}

export function htmlMessage({ subject, from = 'Weekly Digest <digest@news.test>', to = ALICE, html }: MessageOptions) {
  sequence += 1
  return [
    `From: ${from}`,
    `To: ${to}`,
    `Subject: ${subject}`,
    `Message-ID: <e2e-${Date.now()}-${sequence}@news.test>`,
    `Date: ${new Date().toUTCString()}`,
    'MIME-Version: 1.0',
    'Content-Type: text/html; charset=utf-8',
    '',
    html,
  ].join('\n')
}

/** A newsletter far taller than any window, with remote pictures left blocked. */
export function tallNewsletter(subject: string) {
  const sections = Array.from(
    { length: 40 },
    (_, index) => `<h2>Story ${index + 1}</h2>
<img src="https://images.news.test/story-${index + 1}.png" width="560" height="120" alt="Story ${index + 1}">
<p>Paragraph ${index + 1}: the quick brown fox jumps over the lazy dog, again and again, so this
section takes up a few lines of the message on any reasonable window width.</p>`,
  ).join('\n')
  return htmlMessage({ subject, html: `<html><body>${sections}</body></html>` })
}
