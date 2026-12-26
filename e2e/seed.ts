// Everything in the mailbox when the app first syncs. A test finds its own
// thread by subject, so each one owns a subject nobody else uses. Message-IDs
// are fixed, so a test can add a reply to a seeded thread.
import { ALICE, BOB, STUDIO, message, paragraphs, tallNewsletter, richMail } from './support/messages'

export const SUBJECTS = {
  tallNewsletterFull: 'Tall newsletter read in full messages',
  tallNewsletterCapped: 'Tall newsletter read in capped bubbles',
  firstUnread: 'Trip planning for the spring',
  heldUnread: 'Quarterly figures for review',
  newMail: 'Garden project updates',
  remoteContent: 'Photos from the workshop',
  quickReply: 'Lunch on Friday?',
  reaction: 'The rowing club has a new boat',
  forward: 'Seed list for the allotment',
  longMessage: 'Minutes of the annual meeting',
  longNewsletter: 'Tall newsletter folded in its bubble',
  linkBelowFold: 'Reading list with a link at the end',
  richMail: 'Workshop notes with a drawing',
  reminded: 'Permit for the harbour fair',
  /** In Bob's mailbox, not Alice's. */
  bobs: 'Rowing club timetable',
  /** In the studio's mailbox. */
  studio: 'Kiln booking for the studio',
}

/** The garden thread, oldest first: a test replies to it while it is open. */
export const NEW_MAIL_THREAD = Array.from({ length: 6 }, (_, index) => `<garden-${index + 1}@mail.test>`)

export interface SeedMessage {
  user: string
  mailbox: string
  raw: string
  flags?: string[]
}

const READ = ['\\Seen']

function hoursAgo(hours: number) {
  return new Date(Date.now() - hours * 3600_000)
}

export function buildSeed({ imageBase }: { imageBase: string }): SeedMessage[] {
  const inbox = (raw: string, flags?: string[]) => ({ user: ALICE, mailbox: 'INBOX', raw, flags })
  const trip = ['<trip-1@mail.test>', '<trip-2@mail.test>', '<trip-3@mail.test>']
  return [
    inbox(tallNewsletter(SUBJECTS.tallNewsletterFull)),
    inbox(tallNewsletter(SUBJECTS.tallNewsletterCapped)),
    inbox(tallNewsletter(SUBJECTS.longNewsletter)),
    inbox(message({ subject: SUBJECTS.longMessage, text: paragraphs('Item on the agenda', 80) })),
    inbox(
      message({
        subject: SUBJECTS.linkBelowFold,
        text: `${paragraphs('A book to read', 40)}\n\nThe full list: https://books.test/list`,
      }),
    ),

    inbox(richMail(SUBJECTS.richMail)),
    inbox(message({ subject: SUBJECTS.reminded, text: 'Please send the form back next week.' }), READ),

    {
      user: BOB,
      mailbox: 'INBOX',
      raw: message({ subject: SUBJECTS.bobs, from: `Alice Example <${ALICE}>`, to: BOB, text: 'We row on Tuesdays.' }),
    },
    {
      user: STUDIO,
      mailbox: 'INBOX',
      raw: message({ subject: SUBJECTS.studio, to: STUDIO, text: 'The kiln is yours on Thursday.' }),
    },

    // Read, then a tall unread message, then a short unread one below it.
    inbox(
      message({ subject: SUBJECTS.firstUnread, messageId: trip[0], date: hoursAgo(30), text: 'Where shall we go?' }),
      READ,
    ),
    inbox(
      message({
        subject: `Re: ${SUBJECTS.firstUnread}`,
        messageId: trip[1],
        replyTo: trip.slice(0, 1),
        date: hoursAgo(29),
        text: paragraphs('A long list of places', 60),
      }),
    ),
    inbox(
      message({
        subject: `Re: ${SUBJECTS.firstUnread}`,
        messageId: trip[2],
        replyTo: trip.slice(0, 2),
        date: hoursAgo(28),
        text: 'Also, the trains run late on Sundays.',
      }),
    ),

    inbox(message({ subject: SUBJECTS.heldUnread, date: hoursAgo(27), text: 'The figures are attached in spirit.' })),

    // Several screens of read mail, for a reply to arrive while the reader
    // is partway up.
    ...NEW_MAIL_THREAD.map((messageId, index) =>
      inbox(
        message({
          subject: index === 0 ? SUBJECTS.newMail : `Re: ${SUBJECTS.newMail}`,
          messageId,
          replyTo: NEW_MAIL_THREAD.slice(0, index),
          date: hoursAgo(26 - index * 0.1),
          text: paragraphs(`Garden note ${index + 1}`, 12),
        }),
        READ,
      ),
    ),

    // Pictures without a size: showing them changes the message's height.
    inbox(
      message({
        subject: SUBJECTS.remoteContent,
        date: hoursAgo(25),
        html: `<html><body>${Array.from(
          { length: 4 },
          (_, index) =>
            `<p>Photo ${index + 1} from the workshop.</p><img src="${imageBase}/560x${200 + index * 20}.png" alt="Photo ${index + 1}">`,
        ).join('\n')}</body></html>`,
      }),
    ),

    inbox(message({ subject: SUBJECTS.forward, date: hoursAgo(22), text: 'Beans, peas and marrows.' })),
    inbox(message({ subject: SUBJECTS.reaction, date: hoursAgo(23), text: 'She is called the Heron.' })),

    inbox(
      message({ subject: SUBJECTS.quickReply, date: hoursAgo(24), text: 'Shall we try the new place by the river?' }),
    ),
  ]
}
