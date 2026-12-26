// A mail server for trying the app by hand, with sample conversations:
//
//   bun run dev:mail start    start it (seeds an empty mailbox)
//   bun run dev:mail stop     stop it (the mail is kept)
//   bun run dev:mail reseed   empty every folder and seed again
//   bun run dev:mail clean    remove it with its mail and settings
//
// It is the e2e tests' mail server (support/mailServer.ts), but long-lived: it
// listens on fixed ports, comes back after a reboot, and keeps its mail in a
// Docker volume. In the app, add a password account with:
//
//   alice@mail.test / testpass, IMAP 127.0.0.1:1143, SMTP 127.0.0.1:1587,
//   no encryption
import { execFileSync } from 'node:child_process'
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import path from 'node:path'
import { withImap } from '../support/imap'
import {
  TEST_PASSWORD,
  requireDocker,
  runMailServer,
  waitForMailServer,
  writeMailServerConfig,
} from '../support/mailServer'
import { ALICE, message, paragraphs } from '../support/messages'

const CONTAINER = 'meron-dev-mail'
const IMAP_PORT = 1143
const SMTP_PORT = 1587
const FOLDERS = ['INBOX', 'Sent', 'Drafts', 'Archive', 'Junk', 'Trash']

const ALICE_FROM = `Alice Brooks <${ALICE}>`
const READ = ['\\Seen']

// Mail to any other domain is accepted and dropped: nothing sent while trying
// the app leaves the machine, and replies to the sample senders don't bounce.
const POSTFIX_MAIN = `default_transport = discard:
relay_transport = discard:
`

/** The container's state, or null when there is none. Throws if Docker fails. */
function containerState(): string | null {
  const state = execFileSync(
    'docker',
    ['ps', '-a', '--filter', `name=^/${CONTAINER}$`, '--format', '{{.State}}'],
    { encoding: 'utf8' },
  ).trim()
  return state || null
}

/** The settings stay where the container finds them after a reboot. */
const CONFIG_DIR = path.join(process.env.XDG_CACHE_HOME ?? path.join(homedir(), '.cache'), CONTAINER)

function writeConfig(): string {
  mkdirSync(CONFIG_DIR, { recursive: true })
  writeMailServerConfig(CONFIG_DIR)
  writeFileSync(path.join(CONFIG_DIR, 'postfix-main.cf'), POSTFIX_MAIN)
  return CONFIG_DIR
}

function start() {
  const state = containerState()
  if (state === 'running') return
  // Also for an existing container: it reads the settings at every start, and
  // the cache may have been cleared since the last one.
  const config = writeConfig()
  if (state !== null) {
    execFileSync('docker', ['start', CONTAINER], { stdio: 'ignore' })
    return
  }
  runMailServer(config, IMAP_PORT, SMTP_PORT, [
    '--name',
    CONTAINER,
    '--restart',
    'unless-stopped',
    '-v',
    `${CONTAINER}-data:/var/mail`,
  ])
}

/** Whether every seeded folder is empty: an inbox can be cleared by archiving. */
async function mailboxEmpty(): Promise<boolean> {
  return withImap(IMAP_PORT, ALICE, async (imap) => {
    for (const folder of FOLDERS) {
      if ((await imap.search(folder, 'ALL')).length > 0) return false
    }
    return true
  })
}

async function emptyFolders() {
  await withImap(IMAP_PORT, ALICE, async (imap) => {
    for (const folder of FOLDERS) {
      await imap.run(`SELECT "${folder}"`)
      await imap.run('STORE 1:* +FLAGS.SILENT (\\Deleted)').catch(() => {})
      await imap.run('EXPUNGE')
    }
  })
}

// ---------------------------------------------------------------- seed mail

function hoursAgo(hours: number) {
  return new Date(Date.now() - hours * 3600_000)
}

/** "> "-quotes a plain body under an attribution line, as mail clients do. */
function cite(who: string, date: Date, body: string) {
  const quoted = body
    .split('\n')
    .map((line) => (line.startsWith('>') ? `>${line}` : line === '' ? '>' : `> ${line}`))
    .join('\n')
  return `On ${date.toUTCString()}, ${who} wrote:\n${quoted}`
}

const SENTENCES = [
  'The contractor came by on Tuesday and walked through every room with us.',
  'Most of the plaster in the back hall needs replacing, which we had expected.',
  'The windows on the north side are older than we thought and let in a lot of cold air.',
  'We asked for two quotes, one for repairs and one for full replacement.',
  'The roof itself is in good shape, but the gutters need cleaning before winter.',
  'Electricity in the kitchen still runs on the old fuse box, and that has to go.',
  'Several neighbors offered to help with painting on the weekends.',
  'The library corner could move to the room with the big window.',
  'We should keep the wooden floor in the main hall; it only needs sanding.',
  'Heating costs last year were almost twice what we had budgeted.',
  'A new boiler would pay for itself in about six years.',
  'The town offers a grant for energy upgrades, but the deadline is in March.',
  'Accessibility matters too: the side entrance needs a ramp.',
  'The toilets should be redone at the same time, since the pipes are open anyway.',
  'Storage for chairs and tables is a constant problem during events.',
  'If we start in January, the hall could reopen by early summer.',
]

/** A few paragraphs of readable prose, `count` sentences long. */
function prose(count: number, offset = 0) {
  const sentences = Array.from({ length: count }, (_, index) => SENTENCES[(index + offset) % SENTENCES.length])
  const paragraphs: string[] = []
  for (let index = 0; index < sentences.length; index += 3) paragraphs.push(sentences.slice(index, index + 3).join(' '))
  return paragraphs.join('\n\n')
}

interface Seed {
  mailbox: string
  raw: string
  flags?: string[]
}

interface Turn {
  from: string
  to: string
  date: Date
  text: string
}

/** A plain-text thread where every reply quotes everything before it. */
function quotingThread(subject: string, id: string, turns: Turn[], lastUnread = true): Seed[] {
  const ids = turns.map((_, index) => `<${id}-${index + 1}@mail.test>`)
  const bodies: string[] = []
  return turns.map((turn, index) => {
    const previous = turns[index - 1]
    const body = previous ? `${turn.text}\n\n${cite(previous.from, previous.date, bodies[index - 1])}` : turn.text
    bodies.push(body)
    const mine = turn.from === ALICE_FROM
    return {
      mailbox: mine ? 'Sent' : 'INBOX',
      flags: mine || !lastUnread || index < turns.length - 1 ? READ : [],
      raw: message({
        subject: index === 0 ? subject : `Re: ${subject}`,
        from: turn.from,
        to: turn.to,
        messageId: ids[index],
        replyTo: ids.slice(0, index),
        date: turn.date,
        text: body,
      }),
    }
  })
}

/** A long answer that folds on its own, with the mail it answers quoted
 *  below the fold. */
export function lisbonThread(): Seed[] {
  const sam = 'Sam Okafor <sam@workshop.test>'
  return quotingThread('Trip report from the Lisbon workshop', 'lisbon', [
    {
      from: ALICE_FROM,
      to: sam,
      date: hoursAgo(26),
      text: `Hi Sam,\n\nHow was Lisbon? I would love a short summary of the workshop before Thursday's team meeting. Mainly:\n\n- What did people think of the new sync design?\n- Anything we should change before the beta?\n- Who should we follow up with?\n\n${prose(6, 2)}\n\nThanks!\nAlice`,
    },
    {
      from: sam,
      to: ALICE_FROM,
      date: hoursAgo(0.5),
      text: `Hi Alice,\n\nHere is the report, a bit longer than planned.\n\nThe sync design\n\n${prose(12, 0)}\n\nBefore the beta\n\n${prose(9, 4)}\n\nFollow-ups\n\n${prose(9, 8)}\n\nSee you Thursday,\nSam`,
    },
  ])
}

function buildSeed(): Seed[] {
  const noah = 'Noah Reed <noah@studio.test>'
  const mira = 'Mira Chen <mira@design.test>'
  const marcus = 'Marcus Vance <marcus@phoenix.test>'
  const greta = 'Greta Lindqvist <greta@hall.test>'
  const inbox = (raw: string, flags?: string[]) => ({
    mailbox: 'INBOX',
    raw,
    flags,
  })

  // Short replies under long quotes: the reply alone fits, the quote does not.
  const hall = quotingThread('Renovation of the community hall', 'hall', [
    {
      from: greta,
      to: ALICE_FROM,
      date: hoursAgo(80),
      text: `Hi Alice,\n\n${prose(24)}\n\nGreta`,
    },
    {
      from: ALICE_FROM,
      to: greta,
      date: hoursAgo(76),
      text: 'Thanks, Greta, that is a thorough summary. Could you send me the two quotes once they are in?\n\nAlice',
    },
    {
      from: greta,
      to: ALICE_FROM,
      date: hoursAgo(50),
      text: `Both quotes are in. Short version:\n\n${prose(9, 5)}\n\nThe full documents are in the shared folder.\n\nGreta`,
    },
    {
      from: ALICE_FROM,
      to: greta,
      date: hoursAgo(49),
      text: 'Let us go with replacement then. I will bring it up at the board meeting.\n\nAlice',
    },
    {
      from: greta,
      to: ALICE_FROM,
      date: hoursAgo(4),
      text: `Good news: the board agreed. ${prose(6, 10)}\n\nI will set up a call with the contractor next week.\n\nGreta`,
    },
  ])

  // A long reply above a long quote: both parts are taller than the fold.
  const budget = quotingThread('Budget proposal for next year', 'budget', [
    {
      from: marcus,
      to: ALICE_FROM,
      date: hoursAgo(60),
      text: `Hi Alice,\n\n${paragraphs('Budget line', 40)}\n\nMarcus`,
    },
    {
      from: ALICE_FROM,
      to: marcus,
      date: hoursAgo(55),
      text: `Hi Marcus,\n\nMy comments, line by line:\n\n${paragraphs('Comment', 35)}\n\nAlice`,
    },
    {
      from: marcus,
      to: ALICE_FROM,
      date: hoursAgo(6),
      text: `Thanks! Updated where you suggested.\n\n${paragraphs('Change', 30)}\n\nMarcus`,
    },
  ])

  // HTML: a one-line answer above a tall Gmail-style quote.
  const programId = ['<program-1@mail.test>', '<program-2@mail.test>']
  const programDate = hoursAgo(30)
  const programHtml = `<h2>Conference program, first draft</h2>${Array.from(
    { length: 14 },
    (_, index) =>
      `<h3>Session ${index + 1}</h3><p>${prose(3, index)}</p><p><a href="https://conference.test/session/${index + 1}">Session details</a></p>`,
  ).join('')}<p>Mira</p>`
  const program = [
    inbox(
      message({
        subject: 'Conference program draft',
        from: mira,
        messageId: programId[0],
        date: programDate,
        html: `<html><body>${programHtml}</body></html>`,
      }),
      READ,
    ),
    inbox(
      message({
        subject: 'Re: Conference program draft',
        from: mira,
        messageId: programId[1],
        replyTo: programId.slice(0, 1),
        date: hoursAgo(2),
        html: `<html><body><div dir="ltr">Small fix: session 9 moves to the afternoon. Everything else stays.<br><br>Mira</div><br>
<div class="gmail_quote"><div dir="ltr" class="gmail_attr">On ${programDate.toUTCString()}, Mira Chen &lt;mira@design.test&gt; wrote:<br></div>
<blockquote class="gmail_quote" style="margin:0 0 0 .8ex;border-left:1px solid #ccc;padding-left:1ex">${programHtml}</blockquote></div></body></html>`,
      }),
    ),
  ]

  // HTML: a long answer above a long Thunderbird-style quote, with links far
  // down in both parts.
  const officeId = ['<office-1@mail.test>', '<office-2@mail.test>']
  const officeDate = hoursAgo(20)
  const officeFirst = `<p>Hi Alice,</p>${Array.from({ length: 10 }, (_, index) => `<p>${prose(3, index * 2)}</p>`).join(
    '',
  )}<p>Floor plan: <a href="https://office.test/plan">office.test/plan</a></p><p>Noah</p>`
  const office = [
    inbox(
      message({
        subject: 'Moving the office in spring',
        from: noah,
        messageId: officeId[0],
        date: officeDate,
        html: `<html><body>${officeFirst}</body></html>`,
      }),
      READ,
    ),
    inbox(
      message({
        subject: 'Re: Moving the office in spring',
        from: noah,
        messageId: officeId[1],
        replyTo: officeId.slice(0, 1),
        date: hoursAgo(1),
        html: `<html><body><p>Some more thoughts after talking to the landlord:</p>${Array.from(
          { length: 8 },
          (_, index) => `<p>${prose(3, index * 2 + 1)}</p>`,
        ).join('')}<p>Moving checklist: <a href="https://office.test/checklist">office.test/checklist</a></p><p>Noah</p>
<div class="moz-cite-prefix">On ${officeDate.toUTCString()}, Noah Reed wrote:<br></div>
<blockquote type="cite">${officeFirst}</blockquote></body></html>`,
      }),
    ),
  ]

  // Outlook-style: the earlier mail below a "-----Original Message-----" line.
  const minutesDate = hoursAgo(12)
  const minutes = [
    inbox(
      message({
        subject: 'RE: Minutes of the annual meeting',
        from: marcus,
        date: minutesDate,
        text: `Two corrections to item 3, otherwise fine.\n\nMarcus\n\n-----Original Message-----\nFrom: Greta Lindqvist <greta@hall.test>\nSent: ${hoursAgo(40).toUTCString()}\nTo: Marcus Vance <marcus@phoenix.test>; Alice Brooks <alice@mail.test>\nSubject: Minutes of the annual meeting\n\n${paragraphs('Item on the agenda', 50)}\n\nGreta`,
      }),
    ),
  ]

  // A long mail with one rare word far down, to search for: "kumquat".
  const search = [
    inbox(
      message({
        subject: 'Notes from the garden club',
        from: greta,
        date: hoursAgo(9),
        text: `${prose(30, 3)}\n\nOne more thing: the kumquat tree survived the frost after all.\n\n${prose(12, 7)}\n\nGreta`,
      }),
      READ,
    ),
  ]

  // Everyday short mail, so the long conversations sit among ordinary ones.
  const lunchId = ['<lunch-1@mail.test>', '<lunch-2@mail.test>', '<lunch-3@mail.test>']
  const everyday: Seed[] = [
    inbox(
      message({
        subject: 'Friday lunch at the studio',
        from: noah,
        messageId: lunchId[0],
        date: hoursAgo(30),
        text: 'Hi Alice,\n\nWe are doing a team lunch at the studio on Friday at 12:30. Can you make it?\n\nNoah',
      }),
      READ,
    ),
    {
      mailbox: 'Sent',
      flags: READ,
      raw: message({
        subject: 'Re: Friday lunch at the studio',
        from: ALICE_FROM,
        to: noah,
        messageId: lunchId[1],
        replyTo: lunchId.slice(0, 1),
        date: hoursAgo(28),
        text: 'Count me in! Vegetarian, please.\n\nAlice',
      }),
    },
    inbox(
      message({
        subject: 'Re: Friday lunch at the studio',
        from: noah,
        messageId: lunchId[2],
        replyTo: lunchId.slice(0, 2),
        date: hoursAgo(3),
        text: 'Great, noted. See you Friday!\n\nNoah',
      }),
      ['\\Flagged'],
    ),
    inbox(
      message({
        subject: 'Can you review my pull request?',
        date: hoursAgo(1.5),
        text: 'Hey Alice,\n\nI have opened the pull request for the new sync settings. It is small. Would you have time today?\n\nBob',
      }),
    ),
    inbox(
      message({
        subject: 'Your weekend flight confirmation: SFO → SEA',
        from: 'Airways Booking <no-reply@airways.test>',
        date: hoursAgo(72),
        text: 'Your booking is confirmed.\n\nSat 09:40 SFO → SEA, seat 14A\nSun 18:15 SEA → SFO, seat 12C\n\nBooking reference: K7Q2XP',
      }),
      READ,
    ),
    {
      mailbox: 'Drafts',
      flags: ['\\Seen', '\\Draft'],
      raw: message({
        subject: 'Notes for Monday',
        from: ALICE_FROM,
        to: mira,
        date: hoursAgo(2),
        text: '- Onboarding: keep it to three steps\n- ',
      }),
    },
    {
      mailbox: 'Archive',
      flags: READ,
      raw: message({
        subject: 'Your receipt from Spoke & Chain',
        from: 'Spoke & Chain <shop@bikes.test>',
        date: hoursAgo(240),
        text: 'Thanks for your visit! Service: annual tune-up, 89.00 EUR.',
      }),
    },
    {
      mailbox: 'Junk',
      raw: message({
        subject: 'You have won a cruise!!!',
        from: 'Prize Desk <winner@prizes.test>',
        date: hoursAgo(20),
        text: 'Claim your free cruise now by confirming your details.',
      }),
    },
  ]

  return [...hall, ...budget, ...program, ...office, ...minutes, ...search, ...lisbonThread(), ...everyday]
}

async function seed() {
  await withImap(IMAP_PORT, ALICE, async (imap) => {
    for (const item of buildSeed()) await imap.append(item.mailbox, item.raw, item.flags)
  })
}

// ---------------------------------------------------------------- main

const USAGE = `Usage: bun run dev:mail COMMAND

  start    start the mail server, with sample mail when it is empty
  stop     stop it; the mail is kept
  reseed   put the sample mail back as it was
  clean    remove the server with its mail; start makes a new one`

const command = process.argv[2]
if (!import.meta.main) {
  // Imported for its seed.
} else if (command === undefined) {
  console.log(USAGE)
} else if (command === 'stop') {
  requireDocker()
  if (containerState() !== null) execFileSync('docker', ['stop', CONTAINER], { stdio: 'ignore' })
  console.log('Stopped. The mail is kept; `bun run dev:mail start` starts it again.')
} else if (command === 'clean') {
  requireDocker()
  if (containerState() !== null) execFileSync('docker', ['rm', '-f', CONTAINER], { stdio: 'ignore' })
  // -f: no error when there is no volume yet.
  execFileSync('docker', ['volume', 'rm', '-f', `${CONTAINER}-data`], { stdio: 'ignore' })
  rmSync(CONFIG_DIR, { recursive: true, force: true })
  console.log('Removed the mail server with its mail. `bun run dev:mail start` makes a new one.')
} else if (command === 'start' || command === 'reseed') {
  requireDocker()
  start()
  await waitForMailServer(IMAP_PORT, SMTP_PORT)
  if (command === 'reseed') await emptyFolders()
  if (await mailboxEmpty()) {
    await seed()
    console.log('Seeded sample mail.')
  }
  console.log(`Mail server running. In the app, add a password account:

  ${ALICE} / ${TEST_PASSWORD}
  IMAP 127.0.0.1:${IMAP_PORT}, SMTP 127.0.0.1:${SMTP_PORT}, no encryption

\`bun run dev:mail stop\` stops it, \`bun run dev:mail reseed\` puts the sample mail back.`)
} else {
  console.error(USAGE)
  process.exit(1)
}
