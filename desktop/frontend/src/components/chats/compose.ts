/** What a change to the text of a message puts where, and what is selected
 *  after it. */
export type TextChange = { start: number; end: number; text: string; select: [number, number] }

export type Look = 'bold' | 'italic' | 'strikethrough' | 'spoiler' | 'code' | 'link' | 'quote'

const MARKS: Partial<Record<Look, string>> = {
  bold: '**',
  italic: '_',
  strikethrough: '~~',
  spoiler: '||',
  code: '`',
}
const URL_START = 'https://'

/** Give what is selected a look, or take it away again. */
export function format(text: string, from: number, to: number, look: Look): TextChange {
  if (look === 'quote') {
    // Looking back from -1 would find one right at the start.
    const start = from && text.lastIndexOf('\n', from - 1) + 1
    const next = text.indexOf('\n', to)
    const end = next < 0 ? text.length : next
    const lines = text.slice(start, end).split('\n')
    const quoted = lines.every((line) => line.startsWith('> '))
    const changed = lines.map((line) => (quoted ? line.slice(2) : `> ${line}`)).join('\n')
    return { start, end, text: changed, select: [start + changed.length, start + changed.length] }
  }
  // Marks go right next to the words.
  const selected = text.slice(from, to)
  const start = selected.trim() ? from + selected.length - selected.trimStart().length : from
  const end = selected.trim() ? to - (selected.length - selected.trimEnd().length) : to
  const words = text.slice(start, end)
  if (look === 'link') {
    const at = start + words.length + 3
    const url = words ? [at, at + URL_START.length] : [start + 1, start + 1]
    return { start, end, text: `[${words}](${URL_START})`, select: url as [number, number] }
  }
  if (look === 'code' && words.includes('\n')) {
    const block = `\`\`\`\n${words}\n\`\`\``
    return { start, end, text: block, select: [start + 4, start + 4 + words.length] }
  }
  const mark = MARKS[look]!
  const size = mark.length
  if (text.slice(start - size, start) === mark && text.slice(end, end + size) === mark && start >= size)
    return { start: start - size, end: end + size, text: words, select: [start - size, end - size] }
  if (words.length > 2 * size && words.startsWith(mark) && words.endsWith(mark)) {
    const bare = words.slice(size, -size)
    return { start, end, text: bare, select: [start, start + bare.length] }
  }
  return { start, end, text: mark + words + mark, select: [start + size, end + size] }
}

/** The name being typed at `caret`, and where its `@` is. */
export function mentionAt(text: string, caret: number): { start: number; typed: string } | null {
  const found = /(?:^|[\s([{<"'*_~|\u{2E80}-\u{10FFFF}])@([^\s@]{0,40})$/u.exec(text.slice(0, caret))
  return found && { start: caret - found[1].length - 1, typed: found[1] }
}
