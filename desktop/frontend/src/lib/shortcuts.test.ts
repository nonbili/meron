import { afterEach, describe, expect, it } from 'bun:test'
import {
  chordBindable,
  chordFromEvent,
  DEFAULT_SHORTCUTS,
  formatShortcut,
  formatShortcutAliases,
  isBareKeystroke,
  isMac,
  isThreadListDeleteKey,
  isShortcutCustomized,
  matchComposerShortcut,
  matchShortcut,
  sanitizeShortcutOverrides,
  SHORTCUT_GROUPS,
  setShortcutOverrides,
  shortcutChord,
  shortcutConflict,
  shortcutBindingConflict,
  shortcutForChord,
  SHORTCUT_IDS,
  spaceActivatesTarget,
} from './shortcuts'

const keydown = (key: string, mods: Partial<KeyboardEvent> = {}): KeyboardEvent =>
  ({
    key,
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    altKey: false,
    ...mods,
  }) as KeyboardEvent

const modKey = isMac ? { metaKey: true } : { ctrlKey: true }
const otherModKey = isMac ? { ctrlKey: true } : { metaKey: true }
const modLabel = isMac ? '⌘' : 'Ctrl'
const shiftLabel = isMac ? '⇧' : 'Shift'

describe('matchShortcut', () => {
  it('matches a mod chord', () => {
    expect(matchShortcut(keydown('k', modKey))).toBe('palette.open')
  })

  it('matches a mod+shift chord', () => {
    expect(matchShortcut(keydown('R', { ...modKey, shiftKey: true }))).toBe('mail.sync')
  })

  it('matches bare single-key shortcuts', () => {
    expect(matchShortcut(keydown('j'))).toBe('thread.next')
    expect(matchShortcut(keydown('#', { shiftKey: true }))).toBe('thread.delete')
  })

  it('does not fire when the other command key is held', () => {
    expect(matchShortcut(keydown('k', { ...modKey, ...otherModKey }))).toBeNull()
  })

  it('returns null when nothing matches', () => {
    expect(matchShortcut(keydown('q'))).toBeNull()
    expect(matchShortcut(keydown('j', modKey))).toBeNull()
  })

  it('matches ⌘/Ctrl+Q as quit, a chord no other default uses', () => {
    expect(matchShortcut(keydown('q', modKey))).toBe('app.quit')
    expect(shortcutConflict('app.quit', DEFAULT_SHORTCUTS['app.quit'])).toBeNull()
  })

  it('matches bare H as the HTML / plain text switch, a key no other default uses', () => {
    expect(matchShortcut(keydown('h'))).toBe('thread.viewMode')
    expect(shortcutConflict('thread.viewMode', DEFAULT_SHORTCUTS['thread.viewMode'])).toBeNull()
    expect(SHORTCUT_GROUPS.find((group) => group.title === 'shortcuts.threads')?.ids).toContain('thread.viewMode')
  })
})

describe('reply all', () => {
  it('matches bare A as Reply all, a key no other default uses, listed beside Reply', () => {
    expect(matchShortcut(keydown('a'))).toBe('reply.all')
    expect(shortcutConflict('reply.all', DEFAULT_SHORTCUTS['reply.all'])).toBeNull()
    const mail = SHORTCUT_GROUPS.find((group) => group.title === 'mobile.tabs.mail')?.ids ?? []
    expect(mail.indexOf('reply.all')).toBe(mail.indexOf('reply.focus') + 1)
  })
})

describe('message paging', () => {
  it('pages the open message with Space and Shift+Space, keys no other default uses', () => {
    expect(matchShortcut(keydown(' '))).toBe('message.pageDown')
    expect(matchShortcut(keydown(' ', { shiftKey: true }))).toBe('message.pageUp')
    expect(shortcutConflict('message.pageDown', DEFAULT_SHORTCUTS['message.pageDown'])).toBeNull()
    expect(shortcutConflict('message.pageUp', DEFAULT_SHORTCUTS['message.pageUp'])).toBeNull()
    expect(formatShortcut('message.pageUp')).toEqual([shiftLabel, 'Space'])
  })
})

describe('spaceActivatesTarget', () => {
  const el = (html: string) => {
    const host = document.createElement('div')
    host.innerHTML = html
    return host.firstElementChild!
  }

  it('leaves Space to a focused control, but not to a plain thread row', () => {
    expect(spaceActivatesTarget(' ', el('<button>ok</button>'))).toBe(true)
    expect(spaceActivatesTarget(' ', el('<button data-thread-row>row</button>'))).toBe(false)
    expect(spaceActivatesTarget(' ', el('<p>text</p>'))).toBe(false)
    expect(spaceActivatesTarget('Enter', el('<button>ok</button>'))).toBe(false)
  })

  it('leaves Space to a thread row while bulk selection toggles it', () => {
    expect(spaceActivatesTarget(' ', el('<button data-thread-row data-bulk-selectable>row</button>'))).toBe(true)
  })
})

describe('thread stepping aliases', () => {
  afterEach(() => setShortcutOverrides({}))

  it('steps threads with Alt+↓ / Alt+↑ as well as J / K', () => {
    expect(matchShortcut(keydown('ArrowDown', { altKey: true }))).toBe('thread.next')
    expect(matchShortcut(keydown('ArrowUp', { altKey: true }))).toBe('thread.prev')
    expect(formatShortcutAliases('thread.next')).toEqual([[isMac ? '⌥' : 'Alt', '↓']])
  })

  it('gives the alias up to a binding that claims its chord', () => {
    setShortcutOverrides({ 'thread.archive': { alt: true, key: 'ArrowDown' } })
    expect(matchShortcut(keydown('ArrowDown', { altKey: true }))).toBe('thread.archive')
    expect(formatShortcutAliases('thread.next')).toEqual([])
  })
})

describe('thread list delete keys', () => {
  afterEach(() => setShortcutOverrides({}))

  it('treats Backspace (⌫ on a Mac) and Delete as delete keys, and nothing else', () => {
    expect(isThreadListDeleteKey('Backspace')).toBe(true)
    expect(isThreadListDeleteKey('Delete')).toBe(true)
    expect(isThreadListDeleteKey('#')).toBe(false)
  })

  it("lists the platform's delete key beside # in the help sheet", () => {
    expect(formatShortcutAliases('thread.delete')).toEqual([[isMac ? '⌫' : 'Delete']])
  })

  it('drops it from the sheet once a binding claims it', () => {
    setShortcutOverrides({ 'thread.archive': { key: isMac ? 'Backspace' : 'Delete' } })
    expect(formatShortcutAliases('thread.delete')).toEqual([])
  })
})

describe('isBareKeystroke', () => {
  it('is true for single-key and shift-only keystrokes, false for mod or Alt ones', () => {
    expect(isBareKeystroke(keydown('j'))).toBe(true)
    expect(isBareKeystroke(keydown('#', { shiftKey: true }))).toBe(true)
    expect(isBareKeystroke(keydown('k', modKey))).toBe(false)
    expect(isBareKeystroke(keydown('K', { ...modKey, shiftKey: true }))).toBe(false)
    expect(isBareKeystroke(keydown('j', { altKey: true }))).toBe(false)
  })
})

describe('formatShortcut', () => {
  it('renders mod chords with the platform command modifier', () => {
    expect(formatShortcut('palette.open')).toEqual([modLabel, 'K'])
    expect(formatShortcut('mail.sync')).toEqual([modLabel, shiftLabel, 'R'])
  })

  it('names Space, whose key is a blank string', () => {
    setShortcutOverrides({ 'thread.star': { key: ' ' } })
    expect(formatShortcut('thread.star')).toEqual(['Space'])
    setShortcutOverrides({})
  })

  it('does not double Shift for keys that imply it', () => {
    expect(formatShortcut('shortcuts.help')).toEqual([modLabel, '?'])
    expect(formatShortcut('thread.delete')).toEqual(['#'])
  })

  it('covers every defined shortcut without throwing', () => {
    for (const id of SHORTCUT_IDS) {
      expect(formatShortcut(id).length).toBeGreaterThan(0)
    }
  })
})

describe('custom bindings', () => {
  it('hides a new default claimed by an existing override and identifies the conflict', () => {
    setShortcutOverrides({ 'compose.new': { mod: true, key: 'o' } })
    expect(shortcutForChord({ mod: true, key: 'o' })).toBe('compose.new')
    expect(formatShortcut('eml.open')).toEqual([])
    expect(shortcutBindingConflict('eml.open')).toBe('compose.new')
    expect(formatShortcut('compose.new')).toEqual([modLabel, 'O'])
    setShortcutOverrides({ 'compose.new': { mod: true, key: 'o' }, 'eml.open': { mod: true, shift: true, key: 'o' } })
    expect(shortcutBindingConflict('eml.open')).toBeNull()
    expect(formatShortcut('eml.open')).toEqual([modLabel, shiftLabel, 'O'])
  })

  afterEach(() => setShortcutOverrides({}))

  it('resolves, matches and formats an override in place of the default', () => {
    setShortcutOverrides({ 'thread.next': { key: 'n' } })
    expect(shortcutChord('thread.next')).toEqual({ key: 'n' })
    expect(matchShortcut(keydown('n'))).toBe('thread.next')
    expect(matchShortcut(keydown('j'))).toBeNull()
    expect(formatShortcut('thread.next')).toEqual(['N'])
    expect(isShortcutCustomized('thread.next')).toBe(true)
    expect(isShortcutCustomized('thread.prev')).toBe(false)
  })

  it('reports the shortcut already holding a chord', () => {
    expect(shortcutConflict('thread.next', { key: 'k' })).toBe('thread.prev')
    expect(shortcutConflict('thread.next', { key: 'j' })).toBeNull()
    expect(shortcutConflict('thread.next', { key: 'z' })).toBeNull()
    // Conflicts are checked against the live bindings, not the defaults.
    setShortcutOverrides({ 'thread.prev': { key: 'z' } })
    expect(shortcutConflict('thread.next', { key: 'k' })).toBeNull()
    expect(shortcutConflict('thread.next', { key: 'z' })).toBe('thread.prev')
  })
})

describe('shortcutForChord', () => {
  afterEach(() => setShortcutOverrides({}))

  it('resolves a hand-built chord, so forwarded keys match the same table', () => {
    expect(shortcutForChord({ key: 'j' })).toBe('thread.next')
    expect(shortcutForChord({ key: 'ArrowDown' })).toBeNull()
    setShortcutOverrides({ 'thread.archive': { key: 'ArrowDown' } })
    expect(shortcutForChord({ key: 'ArrowDown' })).toBe('thread.archive')
  })

  it('opens the palette on the mod+shift+K alias too, unless something is bound there', () => {
    expect(matchShortcut(keydown('K', { ...modKey, shiftKey: true }))).toBe('palette.open')
    setShortcutOverrides({ 'palette.open': { mod: true, key: 'p' } })
    expect(shortcutForChord({ mod: true, shift: true, key: 'k' })).toBe('palette.open')
    setShortcutOverrides({ 'compose.new': { mod: true, shift: true, key: 'k' } })
    expect(shortcutForChord({ mod: true, shift: true, key: 'k' })).toBe('compose.new')
  })

  it("lets a user's override win over another shortcut's default on the same chord", () => {
    setShortcutOverrides({ 'thread.delete': { mod: true, key: 'q' } })
    expect(shortcutForChord({ mod: true, key: 'q' })).toBe('thread.delete')
  })
})

describe('chordFromEvent', () => {
  it('captures modifiers and lowercases printable keys', () => {
    expect(chordFromEvent(keydown('J', { ...modKey, shiftKey: true }))).toEqual({
      key: 'j',
      mod: true,
      shift: true,
    })
    expect(chordFromEvent(keydown('ArrowDown'))).toEqual({ key: 'ArrowDown' })
  })

  it('rejects keystrokes that cannot be bound', () => {
    expect(chordFromEvent(keydown('Shift', { shiftKey: true }))).toBeNull()
    expect(chordFromEvent(keydown('Escape'))).toBeNull()
    expect(chordFromEvent(keydown('Tab'))).toBeNull()
    expect(chordFromEvent(keydown('k', otherModKey))).toBeNull()
  })
})

describe('sanitizeShortcutOverrides', () => {
  it('keeps well-formed entries and drops the rest', () => {
    expect(
      sanitizeShortcutOverrides({
        'thread.next': { key: 'n', mod: true, shift: 'yes' },
        'thread.prev': { key: '' },
        'not.a.shortcut': { key: 'x' },
        'thread.star': 'nope',
        'thread.unread': { key: 'Escape' },
      }),
    ).toEqual({ 'thread.next': { key: 'n', mod: true } })
  })

  it('drops overrides that just repeat the default', () => {
    expect(sanitizeShortcutOverrides({ 'thread.next': DEFAULT_SHORTCUTS['thread.next'] })).toEqual({})
  })

  it('returns null for values that are not an object map', () => {
    expect(sanitizeShortcutOverrides(null)).toBeNull()
    expect(sanitizeShortcutOverrides([])).toBeNull()
  })
})

describe('SHORTCUT_GROUPS', () => {
  it('lists every shortcut exactly once, so all of them are visible and rebindable', () => {
    const listed = SHORTCUT_GROUPS.flatMap((group) => group.ids)
    // Except quit on macOS, where the native ⌘Q owns the chord and a rebind
    // would do nothing.
    const expected = SHORTCUT_IDS.filter((id) => !(isMac && id === 'app.quit'))
    expect([...listed].sort()).toEqual([...expected].sort())
  })
})

describe('writing shortcuts', () => {
  afterEach(() => setShortcutOverrides({}))

  it('takes ⌘/Ctrl+K for a link while writing and leaves it to the palette everywhere else', () => {
    expect(matchComposerShortcut(keydown('k', modKey))).toBe('compose.link')
    expect(matchShortcut(keydown('k', modKey))).toBe('palette.open')
    expect(shortcutConflict('compose.link', DEFAULT_SHORTCUTS['compose.link'])).toBeNull()
    expect(shortcutConflict('palette.open', DEFAULT_SHORTCUTS['palette.open'])).toBeNull()
    expect(formatShortcut('compose.link')).toEqual([modLabel, 'K'])
  })

  it('never matches a typed character or a chord with the other command key', () => {
    expect(matchComposerShortcut(keydown('k'))).toBeNull()
    expect(matchComposerShortcut(keydown('k', { ...modKey, ...otherModKey }))).toBeNull()
    expect(matchComposerShortcut(keydown('k', { ...modKey, isComposing: true }))).toBeNull()
  })

  it('follows a rebinding, and refuses or drops one without ⌘/Ctrl', () => {
    setShortcutOverrides({ 'compose.link': { mod: true, shift: true, key: 'l' } })
    expect(matchComposerShortcut(keydown('k', modKey))).toBeNull()
    expect(matchComposerShortcut(keydown('L', { ...modKey, shiftKey: true }))).toBe('compose.link')
    expect(chordBindable('compose.link', { key: 'l' })).toBe(false)
    expect(chordBindable('compose.link', { alt: true, key: '2' })).toBe(false)
    expect(chordBindable('compose.link', { mod: true, alt: true, key: 'l' })).toBe(true)
    expect(chordBindable('compose.link', { mod: true, key: 'Enter' })).toBe(false)
    expect(chordBindable('thread.next', { key: 'l' })).toBe(true)
    expect(sanitizeShortcutOverrides({ 'compose.link': { key: 'l' } })).toEqual({})
  })
})

describe('other keyboard layouts', () => {
  const press = (key: string, code: string, init: KeyboardEventInit = {}) =>
    matchShortcut(new KeyboardEvent('keydown', { key, code, ...init }))

  it('goes by the place of a key whose letter is not Latin', () => {
    // Russian: the keys J and A are on.
    expect(press('о', 'KeyJ')).toBe(press('j', 'KeyJ'))
    expect(press('о', 'KeyJ')).toBe('thread.next')
    expect(press('ф', 'KeyA')).toBe('reply.all')
  })

  it('keeps answering to a letter it was once rebound to', () => {
    setShortcutOverrides({ 'thread.next': { key: 'о' } })
    expect(press('о', 'KeyJ')).toBe('thread.next')
    // One not rebound still goes by its place.
    expect(press('ф', 'KeyA')).toBe('reply.all')
    setShortcutOverrides({})
  })

  it('goes by the letter on a Latin layout', () => {
    // AZERTY has A where a US keyboard has Q.
    expect(press('a', 'KeyQ')).toBe('reply.all')
  })
})
