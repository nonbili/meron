// Every emoji the reaction picker offers, by category (scripts/emoji/generate.ts).

export interface Emoji {
  emoji: string
  /** Its English name. */
  name: string
  /** What a search looks at. */
  words: string[]
}

export interface EmojiCategory {
  id: string
  emoji: Emoji[]
}

let loaded: Promise<EmojiCategory[]> | undefined

/** Read when first asked for: most sessions never open the full picker. */
export function loadEmoji(): Promise<EmojiCategory[]> {
  loaded ??= import('../generated/emoji.json').then(({ default: data }) =>
    Object.entries(data).map(([id, entries]) => ({ id, emoji: entries.map(parseEmoji) })),
  )
  // A failed read (a web client offline) is tried again the next time.
  loaded.catch(() => (loaded = undefined))
  return loaded
}

/** The words of a name or a query, without case, accents or punctuation. "+1"
 * and "-1" are words: they name the thumbs. */
function wordsOf(text: string): string[] {
  const plain = text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
  return plain.match(/[+-]\d+|[\p{L}\p{N}]+/gu) ?? []
}

function parseEmoji(entry: string): Emoji {
  const space = entry.indexOf(' ')
  const semicolon = entry.lastIndexOf(';')
  const name = entry.slice(space + 1, semicolon)
  return {
    emoji: entry.slice(0, space),
    name,
    words: wordsOf(`${name} ${entry.slice(semicolon + 1)}`),
  }
}

/** The emoji with a word starting with each word of `query`, best first: the
 * one named so, names that start with it, then whole words over parts of one.
 * An emoji finds itself. */
export function searchEmoji(categories: EmojiCategory[], query: string): Emoji[] {
  const all = categories.flatMap((category) => category.emoji)
  const text = query.trim().toLowerCase()
  const same = all.find((item) => item.emoji === text)
  if (same) return [same]
  const terms = wordsOf(text)
  if (terms.length === 0) return []
  const rank = (item: Emoji) => {
    const name = item.name.toLowerCase()
    if (name === text) return 0
    if (name.startsWith(text)) return 1
    return terms.every((term) => item.words.includes(term)) ? 2 : 3
  }
  return all
    .filter((item) => terms.every((term) => item.words.some((word) => word.startsWith(term))))
    .map((item) => ({ item, rank: rank(item) }))
    .sort((a, b) => a.rank - b.rank)
    .map(({ item }) => item)
}
