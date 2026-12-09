#!/usr/bin/env bun
// Builds docs/features.md, the table of which front-end supports which feature.
//
// The features and the core commands each one needs are listed in
// docs/features.yml. A front-end supports a feature when its source code uses
// all of that feature's commands. "Partly" means it uses only some of them.
// Where front-ends name the same command differently, the catalog lists the
// names as alternatives: "mail.markRead | messages.markRead". A front-end that
// does a feature's work without a command claims it with a `feature: <id>`
// comment.
//
//   bun scripts/features/features.ts validate   fail when docs/features.md is
//                                               out of date
//   bun scripts/features/features.ts generate   rewrite docs/features.md
//
// Commands a front-end uses that the catalog doesn't name yet are listed in a
// section of their own, so using one never blocks anyone. The pre-commit hook
// regenerates the page (`bun run hooks:install`).
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
const catalogPath = path.join(root, 'docs', 'features.yml')
const pagePath = path.join(root, 'docs', 'features.md')

type Frontend = { key: string; title: string; dirs: string[]; extensions: string[] }

// Each UI that talks to the core. The web version is the desktop app served to
// a browser, so it shares the desktop column.
export const frontends: Frontend[] = [
  { key: 'desktop', title: 'Desktop & Web', dirs: ['desktop/frontend/src'], extensions: ['.ts', '.tsx'] },
  { key: 'gnome', title: 'GNOME', dirs: ['gnome/src'], extensions: ['.rs'] },
  {
    key: 'mobile',
    title: 'Mobile',
    dirs: ['mobile/ui/src', 'mobile/shared/src', 'mobile/android/src/main', 'mobile/ios/Meron'],
    extensions: ['.kt', '.swift'],
  },
]

type Feature = { id: string; title: string; commands: string[] }
type Section = { title: string; features: Feature[] }
type Catalog = { sections: Section[]; infrastructure: string[] }

// A command name as the protocol spells it: `account.list`, `rss.markAllRead`.
const commandPattern = String.raw`[a-z][a-zA-Z]*\.[a-z][a-zA-Z_.]*[a-zA-Z]`
const quotedCommand = new RegExp(String.raw`["'](${commandPattern})["']`, 'g')

/** Alternatives for one command a feature needs. */
function alternatives(entry: string): string[] {
  return entry.split('|').map((name) => name.trim())
}

// Go also matches on mail server names, which look like commands.
function isHostName(name: string): boolean {
  return /\.(com|net|org|io)$/.test(name)
}

// Real test locations only: a name that merely contains "test"
// (latestValueUpdater.ts) is app code.
function isTestPath(file: string): boolean {
  return (
    /\.test\.[jt]sx?$|_test\.go$|Tests?\.swift$|TestFixture\.ts$/.test(file) ||
    /(^|\/)(test|commonTest|androidTest|androidHostTest|androidUnitTest|jvmTest|iosTest)\//.test(file)
  )
}

function sourceFiles(dir: string, extensions: string[]): string[] {
  const absolute = path.join(root, dir)
  if (!fs.existsSync(absolute)) return []
  return fs
    .readdirSync(absolute, { recursive: true, encoding: 'utf8' })
    .map((file) => path.join(dir, file))
    .filter((file) => extensions.includes(path.extname(file)) && !isTestPath(file))
}

function read(file: string): string {
  return fs.readFileSync(path.join(root, file), 'utf8')
}

/** The commands the core answers, read from its `match` arms and `==` tests. */
function coreCommands(): Set<string> {
  const commands = new Set<string>()
  const arm = new RegExp(String.raw`^\s*(?:\|\s*)?"(${commandPattern})"\s*(?:\||=>|if\b|$)|==\s*"(${commandPattern})"`)
  for (const file of sourceFiles('meron-core/src', ['.rs'])) {
    for (const line of read(file).split('\n')) {
      // One arm may list several commands: "a.b" | "a.c" => …
      if (!arm.test(line)) continue
      for (const match of line.matchAll(quotedCommand)) if (!isHostName(match[1])) commands.add(match[1])
    }
  }
  return commands
}

/** The commands the desktop app answers in Go without asking the core. */
function desktopCommands(): Set<string> {
  const commands = new Set<string>()
  for (const file of sourceFiles('desktop', ['.go'])) {
    if (path.dirname(file) !== 'desktop') continue
    for (const line of read(file).split('\n')) {
      if (!/^\s*case "/.test(line)) continue
      for (const match of line.matchAll(quotedCommand)) if (!isHostName(match[1])) commands.add(match[1])
    }
  }
  return commands
}

/** The known commands a front-end's code mentions. Kotlin constants count only
 *  where the constant itself is used. */
function frontendCommands(frontend: Frontend, known: Set<string>): Set<string> {
  const files = frontend.dirs.flatMap((dir) => sourceFiles(dir, frontend.extensions))
  const texts = files.map(read)
  const used = new Set<string>()
  const constant = new RegExp(String.raw`const val (\w+) = "(${commandPattern})"`, 'g')
  for (const text of texts) {
    const constants = new Map([...text.matchAll(constant)].map((match) => [match[2], match[1]]))
    for (const match of text.matchAll(quotedCommand)) {
      const command = match[1]
      if (!known.has(command)) continue
      const name = constants.get(command)
      if (name && !texts.some((other) => new RegExp(String.raw`\.${name}\b`).test(other))) continue
      used.add(command)
    }
  }
  return used
}

/** The features a front-end's code claims with a `feature: <id>` comment. */
function frontendClaims(frontend: Frontend): Set<string> {
  const files = frontend.dirs.flatMap((dir) => sourceFiles(dir, frontend.extensions))
  return new Set(files.flatMap((file) => [...read(file).matchAll(/\/\/\s*feature: ([a-z][\w.-]*)/g)].map((match) => match[1])))
}

function loadCatalog(): Catalog {
  const catalog = Bun.YAML.parse(fs.readFileSync(catalogPath, 'utf8')) as Catalog
  catalog.infrastructure ??= []
  return catalog
}

type Report = { page: string; problems: string[]; summary: string }

export function build(): Report {
  const catalog = loadCatalog()
  const core = coreCommands()
  const desktop = desktopCommands()
  const known = new Set([...core, ...desktop])
  const used = new Map(frontends.map((frontend) => [frontend.key, frontendCommands(frontend, known)]))
  const claims = new Map(frontends.map((frontend) => [frontend.key, frontendClaims(frontend)]))
  const problems: string[] = []

  const catalogued = new Set(catalog.infrastructure)
  for (const command of catalog.infrastructure) {
    if (!known.has(command)) problems.push(`infrastructure lists ${command}, which nothing answers`)
  }
  const ids = new Set<string>()
  for (const feature of catalog.sections.flatMap((section) => section.features)) {
    if (ids.has(feature.id)) problems.push(`feature ${feature.id} is listed twice`)
    ids.add(feature.id)
    for (const command of feature.commands.flatMap(alternatives)) {
      catalogued.add(command)
      if (!known.has(command)) problems.push(`feature ${feature.id} needs ${command}, which nothing answers`)
    }
  }
  // Used, but not in the catalog yet: shown in a section of their own.
  const unlisted = new Map<string, Set<string>>()
  for (const frontend of frontends) {
    for (const command of used.get(frontend.key)!) {
      if (catalogued.has(command)) continue
      if (!unlisted.has(command)) unlisted.set(command, new Set())
      unlisted.get(command)!.add(frontend.key)
    }
    for (const id of claims.get(frontend.key)!) {
      if (!ids.has(id)) problems.push(`${frontend.title} claims feature ${id}, which docs/features.yml doesn't list`)
    }
  }

  const lines = [
    '# Features by front-end',
    '',
    '<!-- Generated by `bun run features:generate` from docs/features.yml. Do not edit. -->',
    '',
    "Which of Meron's front-ends offer which feature. A front-end counts as",
    'supporting a feature when its code uses every core command the feature',
    'needs, so the table follows the code. The web version is the desktop app',
    'served to a browser, so the two share a column.',
    '',
    '✓ supported · ◐ partly · – not yet · ⚙ handled in the desktop app rather',
    "than the core, so other front-ends can't use it as it is",
    '',
  ]
  const header = `| Feature | ${frontends.map((frontend) => frontend.title).join(' | ')} |`
  const rule = `|---|${frontends.map(() => ':---:').join('|')}|`
  const totals = new Map(frontends.map((frontend) => [frontend.key, 0]))
  let count = 0
  for (const section of catalog.sections) {
    lines.push(`## ${section.title}`, '', header, rule)
    for (const feature of section.features) {
      count++
      const marks = frontends.map((frontend) => {
        const uses = used.get(frontend.key)!
        const have = claims.get(frontend.key)!.has(feature.id)
          ? feature.commands.length
          : feature.commands.filter((entry) => alternatives(entry).some((command) => uses.has(command))).length
        if (have === feature.commands.length) totals.set(frontend.key, totals.get(frontend.key)! + 1)
        return have === feature.commands.length ? '✓' : have > 0 ? '◐' : '–'
      })
      const desktopOnly = feature.commands.some((entry) => !alternatives(entry).some((command) => core.has(command)))
      lines.push(`| ${feature.title}${desktopOnly ? ' ⚙' : ''} | ${marks.join(' | ')} |`)
    }
    lines.push('')
  }
  if (unlisted.size > 0) {
    lines.push(
      '## Not yet listed',
      '',
      "Core commands front-ends use that docs/features.yml doesn't name yet. Each",
      'belongs to a feature there, or under `infrastructure`.',
      '',
      `| Command | ${frontends.map((frontend) => frontend.title).join(' | ')} |`,
      rule,
    )
    for (const command of [...unlisted.keys()].sort()) {
      const marks = frontends.map((frontend) => (unlisted.get(command)!.has(frontend.key) ? '✓' : '–'))
      lines.push(`| \`${command}\` | ${marks.join(' | ')} |`)
    }
    lines.push('')
  }
  lines.push(
    '## Totals',
    '',
    `| | ${frontends.map((frontend) => frontend.title).join(' | ')} |`,
    rule,
    `| Features supported | ${frontends.map((frontend) => `${totals.get(frontend.key)} of ${count}`).join(' | ')} |`,
    '',
  )
  const supported = frontends.map((frontend) => `${frontend.title} ${totals.get(frontend.key)}`).join(', ')
  return { page: lines.join('\n'), problems, summary: `${count} features: ${supported}` }
}

if (import.meta.main) {
  const command = process.argv[2]
  if (!command || !['validate', 'generate'].includes(command)) {
    console.error('Usage: bun scripts/features/features.ts <validate|generate>')
    process.exit(2)
  }
  const { page, problems, summary } = build()
  for (const problem of problems) console.error(`features: ${problem}`)
  if (command === 'generate') {
    fs.writeFileSync(pagePath, page)
    console.log(`features: wrote docs/features.md (${summary})`)
  } else {
    const current = fs.existsSync(pagePath) ? fs.readFileSync(pagePath, 'utf8') : ''
    if (current !== page) {
      const advice =
        'docs/features.md is out of date. Run `bun run features:generate`, or `bun run hooks:install` once to have commits update it.'
      console.error(`features: ${advice}`)
      // In GitHub Actions, also as an error on the pull request itself.
      if (process.env.GITHUB_ACTIONS) console.log(`::error file=docs/features.md::${advice}`)
      process.exit(1)
    }
    if (problems.length === 0) console.log(`features: docs/features.md is up to date (${summary})`)
  }
  if (problems.length > 0) process.exit(1)
}
