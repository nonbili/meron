import { afterEach, describe, expect, it } from 'bun:test'
import {
  chosenThemeIds,
  DEFAULT_CONVERSATION_TOOLBAR,
  deleteCustomTheme,
  EMPTY_PROXY,
  hydrateSettings,
  hydrateTrayStyle,
  hydrateAppIcon,
  appIconSupported$,
  SETTINGS_DB_KEYS,
  isProxyUsable,
  isSendKey,
  normalizeSenderAddr,
  sanitizeKanbanBoards,
  resolveThemeDef,
  sanitizeProxy,
  selectTheme,
  setRemoteImageSender,
  setThemeFollowSystem,
  settings$,
  systemAppearance$,
  upsertCustomTheme,
  WRITE_SESSION,
} from './settings'
import { DEFAULT_DARK_ID, builtinTheme, deriveThemeTokens, defaultCustomInput, type CustomTheme } from '../lib/themes'

const baseBoard = {
  id: 'kb-1',
  name: 'Work',
  columns: [{ accountId: 'acc-1', folderId: 'inbox' }],
}

it('defaults to immediate read marking and hydrates only supported delays', () => {
  expect(settings$.markAsReadAfter.peek()).toBe(0)
  try {
    for (const seconds of [1, 2, 3, 5, -1, 0]) {
      hydrateSettings({ mark_as_read_after: seconds })
      expect(settings$.markAsReadAfter.peek()).toBe(seconds)
    }
    hydrateSettings({ mark_as_read_after: 4 })
    expect(settings$.markAsReadAfter.peek()).toBe(0)
  } finally {
    hydrateSettings({ mark_as_read_after: 0 })
  }
})

describe('isSendKey', () => {
  const key = (over: Partial<Parameters<typeof isSendKey>[0]> = {}) => ({
    key: 'Enter',
    shiftKey: false,
    ctrlKey: false,
    metaKey: false,
    keyCode: 13,
    nativeEvent: { isComposing: false },
    ...over,
  })

  it('sends on the chosen shortcut only', () => {
    expect(isSendKey(key(), 'enter')).toBe(true)
    expect(isSendKey(key({ shiftKey: true }), 'enter')).toBe(false)
    expect(isSendKey(key(), 'mod_enter')).toBe(false)
    expect(isSendKey(key({ ctrlKey: true }), 'mod_enter')).toBe(true)
    expect(isSendKey(key({ metaKey: true }), 'mod_enter')).toBe(true)
  })

  it('leaves Enter to an input method that is still composing', () => {
    for (const shortcut of ['enter', 'mod_enter'] as const) {
      const modifier = shortcut === 'mod_enter' ? { ctrlKey: true } : {}
      expect(isSendKey(key({ ...modifier, nativeEvent: { isComposing: true } }), shortcut)).toBe(false)
      // WebKit: keyCode 229 while composing.
      expect(isSendKey(key({ ...modifier, keyCode: 229 }), shortcut)).toBe(false)
    }
  })
})

describe('sanitizeKanbanBoards', () => {
  it('keeps boards without customization fields untouched', () => {
    expect(sanitizeKanbanBoards([baseBoard])).toEqual([baseBoard])
  })

  it('keeps a saved search column query on one trimmed line', () => {
    const columns = [
      { accountId: 'acc-1', folderId: 'inbox', query: '  invoice\n due ' },
      { accountId: 'acc-1', folderId: 'inbox', query: '   ' },
      { accountId: 'acc-1', folderId: 'inbox', query: 42 },
    ]
    expect(sanitizeKanbanBoards([{ ...baseBoard, columns }])?.[0].columns).toEqual([
      { accountId: 'acc-1', folderId: 'inbox', query: 'invoice due' },
      { accountId: 'acc-1', folderId: 'inbox' },
      { accountId: 'acc-1', folderId: 'inbox' },
    ])
  })

  it('keeps the unread badge switch only when it is on', () => {
    expect(sanitizeKanbanBoards([{ ...baseBoard, showUnreadBadge: true }])?.[0].showUnreadBadge).toBe(true)
    for (const showUnreadBadge of [false, 'yes', 1, null]) {
      expect(sanitizeKanbanBoards([{ ...baseBoard, showUnreadBadge }])?.[0]).not.toHaveProperty('showUnreadBadge')
    }
  })

  it('accepts an app-managed avatar url', () => {
    const boards = sanitizeKanbanBoards([{ ...baseBoard, avatarUrl: '/media/avatars/kb-1/a.png' }])
    expect(boards?.[0].avatarUrl).toBe('/media/avatars/kb-1/a.png')
  })

  it('drops avatar urls outside /media/avatars/', () => {
    for (const avatarUrl of ['https://example.com/a.png', '/media/wallpapers/kb-1/a.png', 7, '']) {
      const boards = sanitizeKanbanBoards([{ ...baseBoard, avatarUrl }])
      expect(boards?.[0].avatarUrl).toBeUndefined()
    }
  })

  it('accepts preset and custom wallpapers', () => {
    expect(
      sanitizeKanbanBoards([{ ...baseBoard, wallpaper: { kind: 'preset', presetId: 'dots' } }])?.[0].wallpaper,
    ).toEqual({ kind: 'preset', presetId: 'dots' })
    expect(
      sanitizeKanbanBoards([{ ...baseBoard, wallpaper: { kind: 'custom', url: '/media/wallpapers/kb-1/w.png' } }])?.[0]
        .wallpaper,
    ).toEqual({ kind: 'custom', url: '/media/wallpapers/kb-1/w.png' })
  })

  it('drops invalid wallpapers', () => {
    for (const wallpaper of [
      { kind: 'preset', presetId: 'nope' },
      { kind: 'custom', url: 'https://example.com/w.png' },
      'dots',
      null,
    ]) {
      const boards = sanitizeKanbanBoards([{ ...baseBoard, wallpaper }])
      expect(boards?.[0].wallpaper).toBeUndefined()
    }
  })
})

describe('spellCheck setting', () => {
  afterEach(() => {
    settings$.spellCheck.set(true)
  })

  it('defaults spell check on', () => {
    expect(settings$.spellCheck.get()).toBe(true)
  })

  it('hydrates a persisted spell check preference', () => {
    hydrateSettings({ spell_check: false })
    expect(settings$.spellCheck.get()).toBe(false)

    hydrateSettings({ spell_check: true })
    expect(settings$.spellCheck.get()).toBe(true)
  })

  it('ignores invalid persisted spell check values', () => {
    settings$.spellCheck.set(false)
    hydrateSettings({ spell_check: 'true' })
    expect(settings$.spellCheck.get()).toBe(false)
  })
})

describe('conversation toolbar setting', () => {
  afterEach(() => {
    settings$.conversationToolbar.set(DEFAULT_CONVERSATION_TOOLBAR)
  })

  it('defaults to archive, delete, add to tasks and star', () => {
    expect(settings$.conversationToolbar.get()).toEqual(['archive', 'delete', 'tasks', 'star'])
  })

  it('hydrates the pinned actions in their stored order', () => {
    hydrateSettings({ conversation_toolbar: ['star', 'delete'] })
    expect(settings$.conversationToolbar.get()).toEqual(['star', 'delete'])
  })

  it('keeps an empty toolbar as a choice', () => {
    hydrateSettings({ conversation_toolbar: [] })
    expect(settings$.conversationToolbar.get()).toEqual([])
  })

  it('drops unknown and repeated actions', () => {
    hydrateSettings({ conversation_toolbar: ['delete', 'snooze', 'delete', 7, 'print'] })
    expect(settings$.conversationToolbar.get()).toEqual(['delete', 'print'])
  })

  it('ignores a stored value that is not a list', () => {
    settings$.conversationToolbar.set(['star'])
    hydrateSettings({ conversation_toolbar: 'star' })
    expect(settings$.conversationToolbar.get()).toEqual(['star'])
  })
})

describe('quoteReplies setting', () => {
  afterEach(() => {
    settings$.quoteReplies.set(false)
  })

  it('defaults reply quoting off', () => {
    expect(settings$.quoteReplies.get()).toBe(false)
  })

  it('hydrates a persisted reply quoting preference', () => {
    hydrateSettings({ quote_replies: true })
    expect(settings$.quoteReplies.get()).toBe(true)
  })
})

describe('kanban scroll lock setting', () => {
  afterEach(() => {
    settings$.kanbanLockScroll.set(false)
  })

  it('leaves the board free to auto-scroll by default', () => {
    expect(settings$.kanbanLockScroll.get()).toBe(false)
  })

  it('hydrates a persisted lock', () => {
    hydrateSettings({ kanban_lock_scroll: true })
    expect(settings$.kanbanLockScroll.get()).toBe(true)
  })

  it('ignores invalid persisted lock values', () => {
    hydrateSettings({ kanban_lock_scroll: 'true' })
    expect(settings$.kanbanLockScroll.get()).toBe(false)
  })
})

describe('proxy setting', () => {
  afterEach(() => {
    settings$.proxy.set(EMPTY_PROXY)
  })

  it('defaults to no proxy', () => {
    expect(settings$.proxy.get()).toEqual(EMPTY_PROXY)
  })

  it('hydrates a persisted proxy', () => {
    hydrateSettings({ proxy: { mode: 'socks5', host: ' 127.0.0.1 ', port: 1080, username: 'u', password: 'p' } })
    expect(settings$.proxy.get()).toEqual({
      mode: 'socks5',
      host: '127.0.0.1',
      port: 1080,
      username: 'u',
      password: 'p',
    })
  })

  it('rejects unknown modes and out-of-range ports', () => {
    expect(sanitizeProxy({ mode: 'ftp', host: 'h', port: 1 })).toBeNull()
    expect(sanitizeProxy('socks5')).toBeNull()
    expect(sanitizeProxy({ mode: 'http', host: 'h', port: 70000 })?.port).toBe(0)
    expect(sanitizeProxy({ mode: 'http', host: 'h', port: -1 })?.port).toBe(0)
  })

  it('treats a half-filled proxy as unusable', () => {
    expect(isProxyUsable({ mode: 'off', host: 'h', port: 1080, username: '', password: '' })).toBe(false)
    expect(isProxyUsable({ mode: 'http', host: '', port: 8080, username: '', password: '' })).toBe(false)
    expect(isProxyUsable({ mode: 'http', host: 'h', port: 0, username: '', password: '' })).toBe(false)
    expect(isProxyUsable({ mode: 'http', host: 'h', port: 8080, username: '', password: '' })).toBe(true)
  })
})

describe('remote content allowlist', () => {
  afterEach(() => {
    settings$.remoteImageSenders.set([])
  })

  it('stores the bare lowercased address', () => {
    expect(normalizeSenderAddr(' News <News@Example.COM> ')).toBe('news@example.com')
    expect(normalizeSenderAddr('  ')).toBe('')
  })

  it('allows a sender once, and takes the allowance back', () => {
    setRemoteImageSender('News <News@Example.com>', true)
    setRemoteImageSender('news@example.com', true)
    expect(settings$.remoteImageSenders.get()).toEqual(['news@example.com'])

    setRemoteImageSender('NEWS@example.com', false)
    expect(settings$.remoteImageSenders.get()).toEqual([])
  })

  it('ignores an address that normalizes to nothing', () => {
    setRemoteImageSender('  ', true)
    expect(settings$.remoteImageSenders.get()).toEqual([])
  })

  it('survives a malformed persisted value', () => {
    settings$.remoteImageSenders.set(['news@example.com'])
    for (const remote_image_senders of [{}, true, 'news@example.com', 7, null]) {
      expect(() => hydrateSettings({ remote_image_senders })).not.toThrow()
      // A row we cannot read leaves the in-memory list as it was.
      expect(settings$.remoteImageSenders.get()).toEqual(['news@example.com'])
    }
  })

  it('normalizes persisted senders before deduping them', () => {
    hydrateSettings({
      remote_image_senders: ['News <News@Example.com>', 'news@example.com', '', 7, 'other@example.test'],
    })
    expect(settings$.remoteImageSenders.get()).toEqual(['news@example.com', 'other@example.test'])
  })
})

describe('settings persistence', () => {
  it('stamps each write so a straggler cannot overwrite the newest value', async () => {
    const wails = (window as any).go
    const calls: any[] = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: (_command: string, payload: any) => {
            calls.push(payload)
            // The first write hangs: a later one must not wait behind it.
            return calls.length === 1 ? new Promise<void>(() => {}) : Promise.resolve()
          },
        },
      },
    }

    try {
      settings$.remoteImageSenders.set(['news@example.com'])
      settings$.remoteImageSenders.set([])
      await new Promise((resolve) => setTimeout(resolve, 0))

      expect(calls.map((call) => call.value)).toEqual([['news@example.com'], []])
      // Rising per key, so the sidecar can drop whichever lands late.
      expect(calls[1].seq).toBe(calls[0].seq + 1)
      expect(calls.every((call) => call.key === 'remote_image_senders')).toBe(true)
      // Every write carries the label boot hands to the sidecar, so a reload's
      // restarted counters are not compared against the stamps recorded before
      // it — and its stragglers cannot overwrite what this session writes.
      expect(WRITE_SESSION).toBeTruthy()
      expect(calls.map((call) => call.session)).toEqual([WRITE_SESSION, WRITE_SESSION])
    } finally {
      ;(window as any).go = wails
      settings$.remoteImageSenders.set([])
    }
  })
})

describe('theme following the system', () => {
  afterEach(() => {
    settings$.themeFollowSystem.set(false)
    settings$.themeId.set('light')
    settings$.lightThemeId.set('light')
    settings$.darkThemeId.set(DEFAULT_DARK_ID)
    settings$.customThemes.set([])
    systemAppearance$.set('light')
  })

  it('paints the pick for the system appearance', () => {
    settings$.themeFollowSystem.set(true)
    settings$.lightThemeId.set('mist')
    settings$.darkThemeId.set('forest')

    systemAppearance$.set('light')
    expect(resolveThemeDef().id).toBe('mist')
    systemAppearance$.set('dark')
    expect(resolveThemeDef().id).toBe('forest')
    expect(document.documentElement.classList.contains('dark')).toBe(true)
    expect(chosenThemeIds()).toEqual(['mist', 'forest'])
  })

  it('files a picked theme under its own appearance', () => {
    settings$.themeFollowSystem.set(true)
    selectTheme(builtinTheme('graphite')!)
    selectTheme(builtinTheme('paper')!)
    expect(settings$.darkThemeId.get()).toBe('graphite')
    expect(settings$.lightThemeId.get()).toBe('paper')
    expect(settings$.themeId.get()).toBe('light')
  })

  it('keeps the painted theme when toggled either way', () => {
    settings$.themeId.set('plum')
    systemAppearance$.set('dark')
    setThemeFollowSystem(true)
    expect(settings$.darkThemeId.get()).toBe('plum')
    expect(resolveThemeDef().id).toBe('plum')

    systemAppearance$.set('light')
    expect(resolveThemeDef().id).toBe('light')
    setThemeFollowSystem(false)
    expect(settings$.themeId.get()).toBe('light')
  })

  it('falls back to the appearance default for a deleted custom pick', () => {
    const source = defaultCustomInput('dark')
    const custom: CustomTheme = {
      id: 'custom-test',
      name: 'Mine',
      appearance: 'dark',
      tokens: deriveThemeTokens(source),
      source,
    }
    settings$.customThemes.set([custom])
    settings$.themeFollowSystem.set(true)
    selectTheme(custom)
    systemAppearance$.set('dark')
    expect(resolveThemeDef().id).toBe('custom-test')

    deleteCustomTheme('custom-test')
    expect(settings$.darkThemeId.get()).toBe(DEFAULT_DARK_ID)
    expect(resolveThemeDef().id).toBe(DEFAULT_DARK_ID)
  })

  it('drops a custom pick edited to the other appearance from its old slot', () => {
    const light = defaultCustomInput('light')
    const custom: CustomTheme = {
      id: 'custom-flip',
      name: 'Mine',
      appearance: 'light',
      tokens: deriveThemeTokens(light),
      source: light,
    }
    settings$.customThemes.set([custom])
    settings$.themeFollowSystem.set(true)
    selectTheme(custom)
    expect(settings$.lightThemeId.get()).toBe('custom-flip')

    const dark = defaultCustomInput('dark')
    upsertCustomTheme({ ...custom, appearance: 'dark', tokens: deriveThemeTokens(dark), source: dark })
    expect(settings$.darkThemeId.get()).toBe('custom-flip')

    systemAppearance$.set('light')
    expect(resolveThemeDef().id).toBe('light')
    systemAppearance$.set('dark')
    expect(resolveThemeDef().id).toBe('custom-flip')
    expect(chosenThemeIds()).toEqual(['light', 'custom-flip'])
  })

  it('hydrates the persisted choice', () => {
    hydrateSettings({ theme_follow_system: true, light_theme_id: 'dawn', dark_theme_id: 'ember' })
    expect(settings$.themeFollowSystem.get()).toBe(true)
    expect(settings$.lightThemeId.get()).toBe('dawn')
    expect(settings$.darkThemeId.get()).toBe('ember')

    hydrateSettings({ theme_follow_system: 'yes', light_theme_id: '', dark_theme_id: 7 })
    expect(settings$.themeFollowSystem.get()).toBe(true)
    expect(settings$.lightThemeId.get()).toBe('dawn')
    expect(settings$.darkThemeId.get()).toBe('ember')
  })
})

describe('chat full messages setting', () => {
  afterEach(() => {
    settings$.chatFullMessages.set(false)
  })

  it('does not show long messages in full by default', () => {
    expect(settings$.chatFullMessages.get()).toBe(false)
  })

  it('hydrates a persisted choice', () => {
    hydrateSettings({ chat_full_messages: true })
    expect(settings$.chatFullMessages.get()).toBe(true)

    hydrateSettings({ chat_full_messages: false })
    expect(settings$.chatFullMessages.get()).toBe(false)
  })

  it('ignores invalid persisted values', () => {
    settings$.chatFullMessages.set(true)
    hydrateSettings({ chat_full_messages: 'false' })
    expect(settings$.chatFullMessages.get()).toBe(true)
  })

  it('folds long messages rather than scrolling them by default, and hydrates the choice', () => {
    expect(settings$.chatScrollLongMessages.get()).toBe(false)
    hydrateSettings({ chat_scroll_long_messages: true })
    expect(settings$.chatScrollLongMessages.get()).toBe(true)
    hydrateSettings({ chat_scroll_long_messages: 'yes' })
    expect(settings$.chatScrollLongMessages.get()).toBe(true)
    settings$.chatScrollLongMessages.set(false)
  })
})

describe('app icon', () => {
  afterEach(() => hydrateAppIcon(null))

  it('hydrates the native choice and falls back to the shipped icon', () => {
    hydrateAppIcon({ custom: true, colour: '#D0342C', supported: true, platform: 'linux' })
    expect(settings$.appIconCustom.get()).toBe(true)
    expect(settings$.appIconColour.get()).toBe('#d0342c')
    expect(appIconSupported$.get()).toBe(true)
    hydrateAppIcon({ custom: 'yes', colour: 'neon', supported: false })
    expect(settings$.appIconCustom.get()).toBe(false)
    expect(settings$.appIconColour.get()).toBe('#1d6fe0')
    expect(appIconSupported$.get()).toBe(false)
    hydrateAppIcon(null)
    expect(settings$.appIconCustom.get()).toBe(false)
    expect(SETTINGS_DB_KEYS).not.toContain('app_icon_custom')
    expect(SETTINGS_DB_KEYS).not.toContain('app_icon_colour')
  })
})

describe('native monochrome tray icon setting', () => {
  const initial = settings$.monochromeTrayIcon.get()
  afterEach(() => hydrateTrayStyle(initial))

  it('hydrates the native choice', () => {
    hydrateTrayStyle(false)
    expect(settings$.monochromeTrayIcon.get()).toBe(false)
    hydrateTrayStyle(true)
    expect(settings$.monochromeTrayIcon.get()).toBe(true)
  })

  it('ignores stale core preferences', () => {
    hydrateTrayStyle(false)
    hydrateSettings({ monochrome_tray_icon: true })
    expect(settings$.monochromeTrayIcon.get()).toBe(false)
    hydrateTrayStyle(true)
    hydrateSettings({ monochrome_tray_icon: false })
    expect(settings$.monochromeTrayIcon.get()).toBe(true)
    expect(SETTINGS_DB_KEYS).not.toContain('monochrome_tray_icon')
  })

  it('does not write during hydration and sends user changes only to native storage', async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
    const wails = (window as any).go
    const calls: { command: string; payload: any }[] = []
    ;(window as any).go = {
      main: {
        App: {
          Invoke: (command: string, payload: unknown) => {
            calls.push({ command, payload })
            return Promise.resolve()
          },
        },
      },
    }
    try {
      hydrateTrayStyle(true)
      hydrateSettings({ monochrome_tray_icon: false })
      await new Promise((resolve) => setTimeout(resolve, 0))
      expect(calls.filter((call) => call.command === 'tray.setStyle')).toEqual([])
      settings$.monochromeTrayIcon.set(false)
      await new Promise((resolve) => setTimeout(resolve, 0))
      settings$.monochromeTrayIcon.set(true)
      await new Promise((resolve) => setTimeout(resolve, 0))
      expect(calls.filter((call) => call.command === 'tray.setStyle').at(-1)?.payload).toEqual({ monochrome: true })
      expect(calls.some((call) => call.command === 'app.prefsSet' && call.payload.key === 'monochrome_tray_icon')).toBe(
        false,
      )
    } finally {
      ;(window as any).go = wails
    }
  })
})

it('persists a delegated window setting using the main preference session', async () => {
  const { applyThreadWindowSetting } = await import('./settings')
  const original = (window as any).go
  const calls: { command: string; payload: any }[] = []
  ;(window as any).go = {
    main: {
      App: {
        Invoke: async (command: string, payload: any) => {
          calls.push({ command, payload })
          return { ok: true }
        },
      },
    },
  }
  try {
    applyThreadWindowSetting('dark_message_bodies', true)
    expect(settings$.darkMessageBodies.peek()).toBe(true)
    const write = calls.find((call) => call.command === 'app.prefsSet')!
    expect(write.payload.session).toBe(WRITE_SESSION)
    expect(write.payload.key).toBe('dark_message_bodies')
    expect(write.payload.notify_windows).toBe(true)
    applyThreadWindowSetting('session_account', 'wrong-account')
    expect(calls.filter((call) => call.command === 'app.prefsSet')).toHaveLength(1)
  } finally {
    ;(window as any).go = original
  }
})
