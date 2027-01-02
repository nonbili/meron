// Composer input is more permissive than an RFC header. Keep this scanner in
// sync with mobile's recipientSeparatorIndices and SMTP's parse_addrs.
export function isBareEmail(value: string): boolean {
  return /^[^\s<>@,;"\\]+@[^\s<>@,;"\\]+$/.test(value)
}

export function recipientSeparatorIndices(value: string): number[] {
  const indices: number[] = []
  let quoted = false
  let depth = 0
  let start = 0
  for (let i = 0; i < value.length; i++) {
    const ch = value[i]
    // Spreadsheet cell boundaries recover even from an unfinished name/address.
    if (/[\t\r\n]/.test(ch)) {
      indices.push(i)
      start = i + 1
      quoted = false
      depth = 0
      continue
    }
    if (quoted) {
      if (ch === '\\') i++
      else if (ch === '"') quoted = false
      continue
    }
    if (ch === '"') quoted = true
    else if (ch === '<') depth++
    else if (ch === '>' && depth > 0) depth--
    else if (depth === 0) {
      const hard = ch === ',' || ch === ';'
      let space = false
      if (ch === ' ' && isBareEmail(value.slice(start, i).trim())) {
        const rest = value.slice(i + 1).trimStart()
        space = !rest || isBareEmail(rest.split(/[\s,;]/, 1)[0])
      }
      if (hard || space) {
        indices.push(i)
        start = i + 1
      }
    }
  }
  return indices
}

/** A field's finished entries, trimmed, and the token still being typed
 * after the last separator (leading space dropped). */
export function splitRecipients(value: string): { entries: string[]; tail: string } {
  const entries: string[] = []
  let start = 0
  for (const index of recipientSeparatorIndices(value)) {
    const entry = value.slice(start, index).trim()
    if (entry) entries.push(entry)
    start = index + 1
  }
  return { entries, tail: value.slice(start).trimStart() }
}

/** Entries and a tail back into a field's text, the way
 * [normalizeRecipientInput] writes it: `a, b, tail`, or tab-separated when an
 * entry would swallow a comma on the next parse. */
export function joinRecipients(entries: string[], tail = ''): string {
  if (!entries.length) return tail
  const hard = entries.some((entry) => !recipientSeparatorIndices(`${entry},`).includes(entry.length))
  return hard ? [...entries, tail].join('\t') : `${entries.join(', ')}, ${tail}`
}

/** Whether a token reads as a whole recipient, nothing more to type: a bare
 * address or one in angle brackets after a name. */
export function isCompleteRecipient(value: string): boolean {
  const token = value.trim()
  return isBareEmail(token) || /<[^\s<>@,;"\\]+@[^\s<>@,;"\\]+>$/.test(token)
}

/** A field as its chips show it at rest: a complete address left without a
 * separator after it (as a reply fills To) counts as an entry. */
export function settledRecipients(value: string): { entries: string[]; tail: string } {
  const { entries, tail } = splitRecipients(value)
  return isCompleteRecipient(tail) ? { entries: [...entries, tail.trim()], tail: '' } : { entries, tail }
}

/** The display name and address of one entry: `"Lee, Ann" <ann@x>` gives
 * `Lee, Ann` and `ann@x`; a bare address has no name. */
export function parseRecipient(entry: string): { name: string; addr: string } {
  const match = /^(.*?)<([^<>]*)>\s*$/.exec(entry.trim())
  if (!match) return { name: '', addr: entry.trim() }
  let name = match[1].trim()
  if (name.startsWith('"') && name.endsWith('"') && name.length >= 2) {
    name = name.slice(1, -1).replace(/\\(.)/g, '$1')
  }
  return { name: name.trim(), addr: match[2].trim() }
}

/** The recipients in these fields that have no @, so are no address at all. */
export function incompleteRecipients(...fields: (string | undefined)[]): string[] {
  return fields.flatMap((field) => {
    const { entries, tail } = splitRecipients(field ?? '')
    return [...entries, tail.trim()].filter((entry) => entry && !parseRecipient(entry).addr.includes('@'))
  })
}

/**
 * A rule's From or To with each `Name <address>` as its address alone, and the
 * parts of a name written `Lee, Ann <ann@x>` gone: a rule matches any one of
 * its comma-separated values, so `Lee` would take everyone with it in their name.
 */
export function ruleAddresses(value: string): string {
  const { entries, tail } = splitRecipients(value)
  const address = (entry: string) => (isCompleteRecipient(entry) ? parseRecipient(entry).addr : entry)
  const kept: string[] = []
  let changed = false
  for (const entry of [...entries, tail]) {
    const addr = address(entry)
    if (addr !== entry && entry.trim().endsWith('>')) {
      changed = true
      while (kept.length && !kept[kept.length - 1].includes('@')) kept.pop()
    }
    kept.push(addr)
  }
  return changed ? joinRecipients(kept.slice(0, -1), kept[kept.length - 1]) : value
}

/** `value` rewritten, and where its caret goes: still before the text that
 * followed it, or when that changed too, after what was before it. */
export function rewriteRecipients(
  value: string,
  caret: number,
  rewrite: (value: string) => string,
): { value: string; caret: number } {
  const rewritten = rewrite(value)
  if (rewritten === value) return { value, caret }
  const after = value.slice(caret)
  const at = rewritten.endsWith(after) ? rewritten.length - after.length : rewrite(value.slice(0, caret)).length
  return { value: rewritten, caret: Math.min(at, rewritten.length) }
}

/** Normalize separators without dropping unrecognized text or the active tail. */
export function normalizeRecipientInput(value: string): string {
  if (!recipientSeparatorIndices(value).length) return value
  // Hard cell boundaries (tabs) are kept if a malformed entry would swallow a
  // comma on the next parse. Tabs survive a single-line input, unlike CR/LF.
  const { entries, tail } = splitRecipients(value)
  return joinRecipients(entries, tail)
}

export function pasteRecipientInput(
  value: string,
  start: number,
  end: number,
  text: string,
): { value: string; caret: number } {
  const prefix = normalizeRecipientInput(value.slice(0, start) + text)
  const suffix = value.slice(end)
  // Map through the final normalization, which may change separators before
  // the caret if a malformed entry occurs in the suffix.
  let marker = '\uE000'
  while ((prefix + suffix).includes(marker)) marker += '\uE000'
  const marked = normalizeRecipientInput(prefix + marker + suffix)
  const caret = marked.indexOf(marker)
  return { value: marked.replace(marker, ''), caret }
}
