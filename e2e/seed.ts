// Everything in the mailbox when the app first syncs. A test finds its own
// message by subject, so each one owns a subject nobody else uses.
import { ALICE, tallNewsletter } from './support/messages'

export const SUBJECTS = {
  tallNewsletterFull: 'Tall newsletter read in full messages',
  tallNewsletterCapped: 'Tall newsletter read in capped bubbles',
}

export const SEED: Array<{ user: string; mailbox: string; raw: string; flags?: string[] }> = [
  { user: ALICE, mailbox: 'INBOX', raw: tallNewsletter(SUBJECTS.tallNewsletterFull) },
  { user: ALICE, mailbox: 'INBOX', raw: tallNewsletter(SUBJECTS.tallNewsletterCapped) },
]
