// Writes the emoji the reaction picker offers, by category, from emojibase-data
// (MIT, https://emojibase.dev), which orders them as Unicode does and names
// them in English.
//
//   bun scripts/emoji/generate.ts
//
// Each entry is `<emoji> <name>;<search words>`. The app bundles the result, so
// this only runs again to take in newer emoji.
import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

const SOURCE = 'https://cdn.jsdelivr.net/npm/emojibase-data@18.0.0/en/data.json'
const root = join(import.meta.dir, '../..')
/** The same list for the desktop and web frontend, and for mobile. */
export const outputs = [
  join(root, 'desktop/frontend/src/generated/emoji.json'),
  join(root, 'mobile/ui/src/commonMain/composeResources/files/emoji.json'),
]

/** Newer emoji are empty boxes on systems a few years old. */
const NEWEST = 15.1

/** Our categories, by emojibase's group number. Group 2 holds skin tones and
 *  hair, which are no emoji of their own. */
const CATEGORIES: Record<number, string> = {
  0: 'smileys',
  1: 'smileys',
  3: 'animals',
  4: 'food',
  5: 'travel',
  6: 'activities',
  7: 'objects',
  8: 'symbols',
  9: 'flags',
}

export interface SourceEmoji {
  emoji: string
  label: string
  tags?: string[]
  group?: number
  order?: number
  version: number
}

export function categorize(source: SourceEmoji[]): Record<string, string[]> {
  const categories: Record<string, string[]> = {}
  for (const name of Object.values(CATEGORIES)) categories[name] = []
  for (const item of [...source].sort((a, b) => (a.order ?? 0) - (b.order ?? 0))) {
    const category = item.group === undefined ? undefined : CATEGORIES[item.group]
    if (!category || item.version > NEWEST) continue
    categories[category].push(`${item.emoji} ${item.label};${(item.tags ?? []).join(' ')}`)
  }
  return categories
}

if (import.meta.main) {
  const response = await fetch(SOURCE)
  if (!response.ok) throw new Error(`${SOURCE}: ${response.status}`)
  const list = `${JSON.stringify(categorize((await response.json()) as SourceEmoji[]), null, 2)}\n`
  for (const out of outputs) {
    mkdirSync(dirname(out), { recursive: true })
    writeFileSync(out, list)
  }
}
