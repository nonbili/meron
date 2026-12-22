import { expect, it } from 'bun:test'
import { outputs } from '../../../../scripts/emoji/generate'
import { REACTION_EMOJI } from '../states/reactions'
import { loadEmoji, searchEmoji } from './emoji'

it('has the usual reactions, spelled the same, and no emoji twice', async () => {
  const all = (await loadEmoji()).flatMap((category) => category.emoji.map((item) => item.emoji))
  expect(all.length).toBeGreaterThan(1500)
  expect(new Set(all).size).toBe(all.length)
  for (const emoji of REACTION_EMOJI) expect(all).toContain(emoji)
})

it('is the list mobile has', async () => {
  const [frontend, mobile] = await Promise.all(outputs.map((path) => Bun.file(path).text()))
  expect(mobile === frontend).toBe(true)
})

it('finds emoji by the start of any of their words, best names first', async () => {
  const categories = await loadEmoji()
  const find = (query: string) => searchEmoji(categories, query).map((item) => item.emoji)
  expect(find('  Rowing ')[0]).toBe('🚣')
  expect(find('thumbs up')[0]).toBe('👍')
  expect(find('japan')).toContain('🇯🇵')
  expect(find('🎉')).toEqual(['🎉'])
  expect(find('1️⃣')).toEqual(['1️⃣'])
  expect(find('T-Rex')).toEqual(['🦖'])
  expect(find('jack-o-lantern')).toEqual(['🎃'])
  expect(find('pinata')).toEqual(['🪅'])
  expect(find('+1')).toEqual(['👍'])
  expect(find('-1')).toEqual(['👎'])
  // Enter picks the first, so the emoji named so comes before its relatives.
  expect(find('fire')[0]).toBe('🔥')
  expect(find('cat')[0]).toBe('🐈')
  expect(find('zzzz')).toEqual([])
  expect(find('-')).toEqual([])
})
