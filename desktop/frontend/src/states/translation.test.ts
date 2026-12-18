import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import type { Message } from '../types'
import { settings$ } from './settings'
import {
  activeTranslationBackend,
  cancelMessageTranslation,
  cancelTranslationPairing,
  canShowTranslateAction,
  chooseMessageTranslationLanguage,
  confirmTranslationOptIn,
  defaultMailTranslationTarget,
  dismissTranslationOptIn,
  firstAvailableCloudBackend,
  forgetTranslationPairing,
  formatPrintf1,
  getMessageTranslationState,
  isSameBaseLanguage,
  isTranslationAvailable,
  launchMeronpan,
  localizeLanguageTags,
  MERONPAN_DEFAULT_PORT,
  requestMessageTranslation,
  requestMessageTranslationWithBackend,
  resetTranslationStateForTests,
  saveMeronpanPort,
  toggleMessageTranslation,
  translatableText,
  translatedBodyOf,
  translatedHtmlOf,
  translation$,
  type MailTranslationLanguage,
} from './translation'

function makeMessage(overrides: Partial<Message> = {}): Message {
  return {
    id: 'msg-1',
    thread_id: 'th-1',
    account_id: 'acc-1',
    folder_id: 'INBOX',
    from_name: 'Alice',
    from_addr: 'alice@example.com',
    to: 'bob@example.com',
    subject: 'Hello',
    date: 1732874400,
    preview: '',
    body: 'Bonjour',
    body_quote_start: null,
    outgoing: false,
    unread: false,
    starred: false,
    has_attachments: false,
    ...overrides,
  }
}

type InvokeHandler = (command: string, payload?: any) => Promise<any>

function installInvokeMock(handler: InvokeHandler) {
  ;(window as any).go = {
    main: {
      App: {
        Invoke: handler,
      },
    },
  }
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0))

describe('translation helpers', () => {
  it('translatableText strips quote, markdown link URLs, and code fences', () => {
    const body = '```\nRead [the guide](https://example.com/guide) now\n```\n\n> quoted'
    const msg = makeMessage({ body, body_quote_start: body.indexOf('>') })
    expect(translatableText(msg)).toBe('Read the guide now')
  })

  it('translatableText falls back to body_html when body is blank', () => {
    const msg = makeMessage({ body: '   ', body_html: '<p>Bonjour <b>monde</b></p>' })
    expect(translatableText(msg)).toBe('Bonjour monde')
  })

  it('defaultMailTranslationTarget prefers exact script/region, aliases, and fallbacks', () => {
    const en: MailTranslationLanguage = { tag: 'en', name: 'English' }
    const fr: MailTranslationLanguage = { tag: 'fr', name: 'French' }
    const pt: MailTranslationLanguage = { tag: 'pt', name: 'Portuguese' }
    const th: MailTranslationLanguage = { tag: 'th', name: 'Thai' }
    const no: MailTranslationLanguage = { tag: 'no', name: 'Norwegian' }
    const tl: MailTranslationLanguage = { tag: 'tl', name: 'Tagalog' }
    const zhHans: MailTranslationLanguage = { tag: 'zh-Hans', name: 'Simplified Chinese' }
    const zhHant: MailTranslationLanguage = { tag: 'zh-Hant', name: 'Traditional Chinese' }

    expect(defaultMailTranslationTarget([zhHans, zhHant], 'zh_Hant')).toEqual(zhHant)
    expect(defaultMailTranslationTarget([en, pt], 'pt-BR')).toEqual(pt)
    expect(defaultMailTranslationTarget([zhHans, en], 'zh_Hant')).toEqual(en)
    expect(defaultMailTranslationTarget([zhHans, en], 'zh-TW')).toEqual(en)
    expect(defaultMailTranslationTarget([en, zhHans], 'zh-Hans-CN')).toEqual(zhHans)
    expect(defaultMailTranslationTarget([en, th], 'th-TH')).toEqual(th)
    expect(defaultMailTranslationTarget([en, no, tl], 'nb-NO')).toEqual(no)
    expect(defaultMailTranslationTarget([en, no, tl], 'fil-PH')).toEqual(tl)
    expect(defaultMailTranslationTarget([fr, en], 'et')).toEqual(en)
    expect(defaultMailTranslationTarget([fr], 'et')).toEqual(fr)
    expect(defaultMailTranslationTarget([], 'et')).toBeNull()
  })

  it('isSameBaseLanguage compares base subtags, scripts, and aliases', () => {
    expect(isSameBaseLanguage('en-US', 'en')).toBe(true)
    expect(isSameBaseLanguage('nb', 'no')).toBe(true)
    expect(isSameBaseLanguage('zh-Hans', 'zh-Hant')).toBe(false)
    expect(isSameBaseLanguage('zh-TW', 'zh-Hant')).toBe(true)
    expect(isSameBaseLanguage('fr', 'en')).toBe(false)
  })

  it('localizeLanguageTags localizes tags with Intl.DisplayNames', () => {
    const langs = localizeLanguageTags(['ja', 'en'], 'en')
    expect(langs.map((l) => l.tag)).toEqual(['en', 'ja'])
    expect(langs[0].name).toBe('English')
    expect(langs[1].name).toBe('Japanese')
  })

  it('formatPrintf1 replaces %1$s placeholders', () => {
    expect(formatPrintf1('Already in %1$s', 'English')).toBe('Already in English')
  })

  it('hides translation when disabled or no backend is available', () => {
    expect(
      isTranslationAvailable({
        state: 'not_running',
        port: MERONPAN_DEFAULT_PORT,
        enabled: false,
        backends: [{ id: 'agy', name: 'Antigravity', available: true, onDevice: false }],
      }),
    ).toBe(false)
    expect(
      isTranslationAvailable({
        state: 'ready',
        port: MERONPAN_DEFAULT_PORT,
        enabled: true,
        backends: [{ id: 'agy', name: 'Antigravity', available: false, onDevice: false }],
      }),
    ).toBe(false)
    expect(
      isTranslationAvailable({
        state: 'ready',
        port: MERONPAN_DEFAULT_PORT,
        enabled: true,
        backends: [{ id: 'agy', name: 'Antigravity', available: true, onDevice: false }],
      }),
    ).toBe(true)
    expect(
      activeTranslationBackend(
        {
          state: 'ready',
          port: MERONPAN_DEFAULT_PORT,
          enabled: true,
          backends: [{ id: 'agy', name: 'Antigravity', available: true, onDevice: false }],
        },
        '',
      )?.id,
    ).toBe('agy')
  })

  it('canShowTranslateAction follows non-MAS and MAS visibility rules', () => {
    expect(
      canShowTranslateAction({
        state: 'not_installed',
        port: MERONPAN_DEFAULT_PORT,
        enabled: false,
        isMAS: false,
        backends: [],
      }),
    ).toBe(true)
    expect(
      canShowTranslateAction({
        state: 'not_running',
        port: MERONPAN_DEFAULT_PORT,
        enabled: false,
        isMAS: true,
        wasPaired: false,
        backends: [],
      }),
    ).toBe(false)
    expect(
      canShowTranslateAction({
        state: 'not_running',
        port: MERONPAN_DEFAULT_PORT,
        enabled: false,
        isMAS: true,
        wasPaired: true,
        backends: [],
      }),
    ).toBe(true)
    expect(
      canShowTranslateAction({
        state: 'needs_pairing',
        port: MERONPAN_DEFAULT_PORT,
        enabled: false,
        isMAS: true,
        wasPaired: false,
        backends: [],
      }),
    ).toBe(true)
  })
})

describe('translation state machine', () => {
  beforeEach(() => {
    resetTranslationStateForTests()
    settings$.language.set('en')
    settings$.translationTarget.set('')
    settings$.translationBackend.set('')
    settings$.translationOptedInBackends.set(['agy'])
    translation$.status.set({
      state: 'ready',
      port: MERONPAN_DEFAULT_PORT,
      enabled: true,
      backend: { id: 'agy', name: 'Antigravity', onDevice: false },
      backends: [
        { id: 'agy', name: 'Antigravity', available: true, onDevice: false },
        { id: 'local', name: 'Local', available: true, onDevice: true },
      ],
    })
  })

  afterEach(() => {
    resetTranslationStateForTests()
  })

  it('switches between original and cached translation without re-translating', async () => {
    let calls = 0
    installInvokeMock(async (cmd, payload) => {
      if (cmd === 'translate.languages') return { tags: ['en', 'de'] }
      if (cmd === 'translate.text') {
        expect(payload.text).toBe('Bonjour')
        calls += 1
        return { text: 'Good morning', sourceLanguage: 'fr', backend: 'agy' }
      }
      return { ok: true }
    })

    const msg = makeMessage({ body: 'Bonjour\n\n> Earlier text', body_quote_start: 9 })
    toggleMessageTranslation(msg)
    expect(translatedBodyOf(getMessageTranslationState(msg))).toBeNull()
    await flush()
    expect(translatedBodyOf(getMessageTranslationState(msg))).toBe('Good morning')

    toggleMessageTranslation(msg)
    expect(translatedBodyOf(getMessageTranslationState(msg))).toBeNull()
    toggleMessageTranslation(msg)
    expect(translatedBodyOf(getMessageTranslationState(msg))).toBe('Good morning')
    expect(calls).toBe(1)

    expect(getMessageTranslationState({ ...msg, body: 'Bonsoir' })).toBeNull()
    expect(getMessageTranslationState({ ...msg, body_quote_start: null })).toBeNull()
  })

  it('preserves HTML through the local capability and caches the reconstructed message', async () => {
    settings$.translationBackend.set('bergamot')
    const status = translation$.status.peek()
    translation$.status.set({
      ...status,
      backend: { id: 'bergamot', name: 'Local', onDevice: true },
      backends: [{ id: 'bergamot', name: 'Local', available: true, onDevice: true }],
      features: ['translate', 'translate_html'],
    })
    const head = '<!doctype html><html><head><style>p{color:red}</style></head><body>'
    const bodyHtml =
      head +
      '<p>Bonjour <a href="https://example.invalid/private">monde</a></p><img src="https://example.invalid/image.png"><p data-meron-quote>Earlier</p></body></html>'
    let htmlCalls = 0
    let plainCalls = 0
    installInvokeMock(async (cmd, payload) => {
      if (cmd === 'translate.languages') return { tags: ['en'] }
      if (cmd === 'translate.html') {
        htmlCalls++
        expect(payload.backend).toBe('bergamot')
        expect(payload.html).not.toContain('example.invalid')
        expect(payload.html).not.toContain('Earlier')
        return {
          text: '<p><span data-i="0">Hello </span><span data-i="1">world</span></p>',
          sourceLanguage: 'fr',
          backend: 'bergamot',
        }
      }
      if (cmd === 'translate.text') plainCalls++
      return { ok: true }
    })
    const message = makeMessage({ body: 'Bonjour monde', body_html: bodyHtml })
    toggleMessageTranslation(message, true)
    await flush()
    const state = getMessageTranslationState(message)
    expect(translatedBodyOf(state)).toBe('Hello world')
    const html = translatedHtmlOf(state)!
    expect(html.startsWith(head)).toBe(true)
    expect(html).toContain('href="https://example.invalid/private">world</a>')
    expect(html).toContain('src="https://example.invalid/image.png"')
    expect(html).toContain('Earlier')
    toggleMessageTranslation(message)
    expect(translatedHtmlOf(getMessageTranslationState(message))).toBeNull()
    toggleMessageTranslation(message)
    expect(translatedHtmlOf(getMessageTranslationState(message))).toBe(html)
    expect(getMessageTranslationState({ ...message, body_html: bodyHtml.replace('image.png', 'new.png') })).toBeNull()
    expect(htmlCalls).toBe(1)
    expect(plainCalls).toBe(0)
  })

  it('falls back to plain text on the same local backend when HTML is invalid', async () => {
    const status = translation$.status.peek()
    translation$.status.set({
      ...status,
      backend: { id: 'bergamot', name: 'Local', onDevice: true },
      backends: [{ id: 'bergamot', name: 'Local', available: true, onDevice: true }],
      features: ['translate', 'translate_html'],
    })
    let htmlCalls = 0
    let plainCalls = 0
    installInvokeMock(async (cmd, payload) => {
      if (cmd === 'translate.languages') return { tags: ['en'] }
      if (cmd === 'translate.html') {
        htmlCalls++
        return {
          text: '<p><span data-i="0"><img src="https://example.invalid/x"></span></p>',
          sourceLanguage: 'fr',
          backend: 'bergamot',
        }
      }
      if (cmd === 'translate.text') {
        plainCalls++
        expect(payload.backend).toBe('bergamot')
        return { text: 'Hello', sourceLanguage: 'fr', backend: 'bergamot' }
      }
      return { ok: true }
    })
    const message = makeMessage({ body_html: '<!doctype html><html><head></head><body><p>Bonjour</p></body></html>' })
    toggleMessageTranslation(message, true)
    await flush()
    expect(translatedBodyOf(getMessageTranslationState(message))).toBe('Hello')
    expect(translatedHtmlOf(getMessageTranslationState(message))).toBeNull()
    expect(htmlCalls).toBe(1)
    expect(plainCalls).toBe(1)
  })

  it('uses only the existing plain text API without HTML capability', async () => {
    const status = translation$.status.peek()
    translation$.status.set({
      ...status,
      backend: { id: 'bergamot', name: 'Local', onDevice: true },
      backends: [{ id: 'bergamot', name: 'Local', available: true, onDevice: true }],
      features: ['translate'],
    })
    const calls: string[] = []
    installInvokeMock(async (cmd) => {
      calls.push(cmd)
      if (cmd === 'translate.languages') return { tags: ['en'] }
      if (cmd === 'translate.text') return { text: 'Hello', sourceLanguage: 'fr', backend: 'bergamot' }
      return { ok: true }
    })
    const message = makeMessage({ body_html: '<!doctype html><html><head></head><body><p>Bonjour</p></body></html>' })
    toggleMessageTranslation(message, true)
    await flush()
    expect(translatedBodyOf(getMessageTranslationState(message))).toBe('Hello')
    expect(calls).not.toContain('translate.html')
  })

  it('translates the plain-text body when the view shows plain text', async () => {
    settings$.translationBackend.set('bergamot')
    const status = translation$.status.peek()
    translation$.status.set({
      ...status,
      backend: { id: 'bergamot', name: 'Local', onDevice: true },
      backends: [{ id: 'bergamot', name: 'Local', available: true, onDevice: true }],
      features: ['translate', 'translate_html'],
    })
    const calls: string[] = []
    installInvokeMock(async (cmd, payload) => {
      calls.push(cmd)
      if (cmd === 'translate.languages') return { tags: ['en'] }
      if (cmd === 'translate.text') {
        expect(payload.text).toBe('Bonjour du texte brut')
        return { text: 'Hello from plain text', sourceLanguage: 'fr', backend: 'bergamot' }
      }
      return { ok: true }
    })
    const message = makeMessage({
      id: 'plain-view',
      body: 'Bonjour du texte brut',
      body_html: '<!doctype html><html><head></head><body><p>Bonjour du HTML</p></body></html>',
    })
    toggleMessageTranslation(message, false)
    await flush()
    const state = getMessageTranslationState(message)
    expect(translatedBodyOf(state)).toBe('Hello from plain text')
    expect(translatedHtmlOf(state)).toBeNull()
    expect(calls).not.toContain('translate.html')

    // Shown again from an HTML view, the HTML alternative is translated; hiding
    // it from there only shows the original.
    calls.length = 0
    installInvokeMock(async (cmd) => {
      calls.push(cmd)
      if (cmd === 'translate.html') {
        return { text: '<p><span data-i="0">Hello from HTML</span></p>', sourceLanguage: 'fr', backend: 'bergamot' }
      }
      return { ok: true }
    })
    toggleMessageTranslation(message, true)
    expect(getMessageTranslationState(message)?.showOriginal).toBe(true)
    expect(calls).toEqual([])
    toggleMessageTranslation(message, true)
    await flush()
    expect(calls).toContain('translate.html')
    expect(translatedHtmlOf(getMessageTranslationState(message))).toContain('Hello from HTML')
  })

  it('reuses a plain translation in an HTML view that could not translate HTML', async () => {
    const status = translation$.status.peek()
    translation$.status.set({
      ...status,
      backend: { id: 'bergamot', name: 'Local', onDevice: true },
      backends: [{ id: 'bergamot', name: 'Local', available: true, onDevice: true }],
      features: ['translate'],
    })
    const calls: string[] = []
    installInvokeMock(async (cmd) => {
      calls.push(cmd)
      if (cmd === 'translate.languages') return { tags: ['en'] }
      if (cmd === 'translate.text') return { text: 'Hello', sourceLanguage: 'fr', backend: 'bergamot' }
      return { ok: true }
    })
    const message = makeMessage({
      id: 'no-html-capability',
      body_html: '<!doctype html><html><head></head><body><p>Bonjour</p></body></html>',
    })
    toggleMessageTranslation(message, false)
    await flush()
    toggleMessageTranslation(message, true)
    toggleMessageTranslation(message, true)
    await flush()
    expect(calls.filter((cmd) => cmd === 'translate.text')).toHaveLength(1)
    expect(translatedBodyOf(getMessageTranslationState(message))).toBe('Hello')
  })

  it('reuses a translation asked for from the same HTML view', async () => {
    settings$.translationBackend.set('bergamot')
    const status = translation$.status.peek()
    translation$.status.set({
      ...status,
      backend: { id: 'bergamot', name: 'Local', onDevice: true },
      backends: [{ id: 'bergamot', name: 'Local', available: true, onDevice: true }],
      features: ['translate', 'translate_html'],
    })
    const calls: string[] = []
    installInvokeMock(async (cmd) => {
      calls.push(cmd)
      if (cmd === 'translate.languages') return { tags: ['en'] }
      // Like a cloud fallback: a plain translation for an HTML view.
      if (cmd === 'translate.html') return { problem: 'bad_output' }
      if (cmd === 'translate.text') return { text: 'Hello', sourceLanguage: 'fr', backend: 'bergamot' }
      return { ok: true }
    })
    const message = makeMessage({
      id: 'same-html-view',
      body_html: '<!doctype html><html><head></head><body><p>Bonjour</p></body></html>',
    })
    toggleMessageTranslation(message, true)
    await flush()
    calls.length = 0
    toggleMessageTranslation(message, true)
    toggleMessageTranslation(message, true)
    await flush()
    expect(calls).toEqual([])
    expect(translatedBodyOf(getMessageTranslationState(message))).toBe('Hello')
  })

  it('keeps last translation while another language loads and on cancel', async () => {
    let releaseGerman: () => void = () => {}
    const cancelled: string[] = []
    installInvokeMock(async (cmd, payload) => {
      if (cmd === 'translate.languages') return { tags: ['en', 'de'] }
      if (cmd === 'translate.cancel') {
        cancelled.push(payload.requestId)
        return { ok: true }
      }
      if (cmd === 'translate.text') {
        if (payload.targetLanguage === 'de') {
          await new Promise<void>((resolve) => {
            releaseGerman = resolve
          })
        }
        return { text: `in ${payload.targetLanguage}`, sourceLanguage: 'fr', backend: 'agy' }
      }
      return { ok: true }
    })

    const msg = makeMessage()
    toggleMessageTranslation(msg)
    await flush()
    expect(translatedBodyOf(getMessageTranslationState(msg))).toBe('in en')

    requestMessageTranslation(msg, { tag: 'de', name: 'German' })
    await flush()
    const loading = getMessageTranslationState(msg)!
    expect(loading.loading).toBe(true)
    expect(translatedBodyOf(loading)).toBe('in en')

    cancelMessageTranslation(msg)
    const restored = getMessageTranslationState(msg)!
    expect(restored.loading).toBe(false)
    expect(restored.target?.tag).toBe('en')
    expect(translatedBodyOf(restored)).toBe('in en')
    expect(cancelled.length).toBe(1)
    releaseGerman()
  })

  it('cancelling the first translation clears state', async () => {
    let release: () => void = () => {}
    installInvokeMock(async (cmd) => {
      if (cmd === 'translate.languages') return { tags: ['en'] }
      if (cmd === 'translate.text') {
        await new Promise<void>((resolve) => {
          release = resolve
        })
        return { text: 'Hello', sourceLanguage: 'fr', backend: 'agy' }
      }
      return { ok: true }
    })

    const msg = makeMessage()
    toggleMessageTranslation(msg)
    await flush()
    cancelMessageTranslation(msg)
    expect(getMessageTranslationState(msg)).toBeNull()
    release()
  })

  it('reports already-in-target when sourceLanguage base matches target base', async () => {
    installInvokeMock(async (cmd) => {
      if (cmd === 'translate.languages') return { tags: ['en'] }
      if (cmd === 'translate.text') {
        return { text: 'Hello world rejoined', sourceLanguage: 'en-US', backend: 'agy' }
      }
      return { ok: true }
    })

    const msg = makeMessage({ body: 'Hello\nworld' })
    toggleMessageTranslation(msg)
    await flush()
    const state = getMessageTranslationState(msg)!
    expect(state.result?.unchanged).toBe(true)
    expect(translatedBodyOf(state)).toBeNull()
  })

  it('reports problem codes and restores previous translation on cancel after failed switch', async () => {
    installInvokeMock(async (cmd, payload) => {
      if (cmd === 'translate.languages') return { tags: ['en', 'de'] }
      if (cmd === 'translate.text') {
        if (payload.targetLanguage === 'de') return { problem: 'agent_auth' }
        return { text: `in ${payload.targetLanguage}`, sourceLanguage: 'fr', backend: 'agy' }
      }
      return { ok: true }
    })

    const msg = makeMessage()
    toggleMessageTranslation(msg)
    await flush()
    requestMessageTranslation(msg, { tag: 'de', name: 'German' })
    await flush()
    const failed = getMessageTranslationState(msg)!
    expect(failed.failed).toBe(true)
    expect(failed.problem).toBe('agent_auth')

    cancelMessageTranslation(msg)
    const restored = getMessageTranslationState(msg)!
    expect(restored.failed).toBe(false)
    expect(restored.problem).toBeNull()
    expect(restored.target?.tag).toBe('en')
    expect(translatedBodyOf(restored)).toBe('in en')
  })

  it('remembers chosen target language across messages', async () => {
    installInvokeMock(async (cmd, payload) => {
      if (cmd === 'translate.languages') return { tags: ['en', 'de'] }
      if (cmd === 'translate.text') {
        return { text: `in ${payload.targetLanguage}`, sourceLanguage: 'fr', backend: 'agy' }
      }
      return { ok: true }
    })

    const first = makeMessage({ id: 'a' })
    const second = makeMessage({ id: 'b', body: 'Salut' })
    chooseMessageTranslationLanguage(first, { tag: 'de', name: 'German' })
    await flush()
    expect(translatedBodyOf(getMessageTranslationState(first))).toBe('in de')
    expect(settings$.translationTarget.peek()).toBe('de')

    toggleMessageTranslation(second)
    await flush()
    expect(translatedBodyOf(getMessageTranslationState(second))).toBe('in de')
  })

  it('requires one-time opt-in for non-onDevice backends and skips it for onDevice', async () => {
    settings$.translationOptedInBackends.set([])
    installInvokeMock(async (cmd, payload) => {
      if (cmd === 'translate.languages') return { tags: ['en'] }
      if (cmd === 'translate.text') return { text: 'Hello', sourceLanguage: 'fr', backend: payload.backend || 'agy' }
      return { ok: true }
    })

    const msg = makeMessage()
    toggleMessageTranslation(msg)
    expect(translation$.pendingOptIn.peek()?.backend.id).toBe('agy')
    expect(getMessageTranslationState(msg)).toBeNull()

    dismissTranslationOptIn()
    expect(translation$.pendingOptIn.peek()).toBeNull()

    toggleMessageTranslation(msg)
    confirmTranslationOptIn()
    expect(settings$.translationOptedInBackends.peek()).toContain('agy')
    await flush()
    expect(translatedBodyOf(getMessageTranslationState(msg))).toBe('Hello')

    // On-device backend never prompts for opt-in.
    settings$.translationBackend.set('local')
    const msg2 = makeMessage({ id: 'local-msg', body: 'Salut' })
    toggleMessageTranslation(msg2)
    expect(translation$.pendingOptIn.peek()).toBeNull()
    await flush()
    expect(getMessageTranslationState(msg2)?.result?.onDevice).toBe(true)
  })

  it('reloads status once when no backend is cached and retries', async () => {
    translation$.status.set({ state: 'ready', port: MERONPAN_DEFAULT_PORT, enabled: true, backends: [] })
    let statusCalls = 0
    installInvokeMock(async (cmd) => {
      if (cmd === 'translate.status') {
        statusCalls += 1
        return {
          state: 'ready',
          port: MERONPAN_DEFAULT_PORT,
          enabled: true,
          backends: [{ id: 'agy', name: 'Antigravity', available: true, onDevice: false }],
        }
      }
      if (cmd === 'translate.languages') return { tags: ['en'] }
      if (cmd === 'translate.text') return { text: 'Hello', sourceLanguage: 'fr', backend: 'agy' }
      return { ok: true }
    })

    const msg = makeMessage()
    requestMessageTranslation(msg, null)
    await flush()
    await flush()
    expect(statusCalls).toBe(1)
    expect(translatedBodyOf(getMessageTranslationState(msg))).toBe('Hello')
  })

  it('opens setup prompts for not_installed, not_running, incompatible, and pairs on needs_pairing', async () => {
    const msg = makeMessage()

    // not_installed -> setup prompt
    translation$.status.set({ state: 'not_installed', port: MERONPAN_DEFAULT_PORT, enabled: false, backends: [] })
    installInvokeMock(async (cmd) => {
      if (cmd === 'translate.status') {
        return { state: 'not_installed', port: MERONPAN_DEFAULT_PORT, enabled: false, backends: [] }
      }
      return { ok: true }
    })
    requestMessageTranslation(msg, null)
    await flush()
    expect(translation$.setupPrompt.peek()?.kind).toBe('not_installed')

    // not_running -> launch -> needs_pairing -> pair -> ready -> translates message
    let pairListener: ((data: any) => void) | null = null
    ;(window as any).runtime = {
      EventsOn: (name: string, fn: (data: any) => void) => {
        if (name === 'translate.pairing') pairListener = fn
        return () => {
          pairListener = null
        }
      },
    }
    resetTranslationStateForTests()
    settings$.translationOptedInBackends.set(['claude'])
    translation$.status.set({ state: 'not_running', port: MERONPAN_DEFAULT_PORT, enabled: false, backends: [] })
    installInvokeMock(async (cmd) => {
      if (cmd === 'translate.status') {
        return { state: 'not_running', port: MERONPAN_DEFAULT_PORT, enabled: false, backends: [] }
      }
      if (cmd === 'translate.launch') {
        return { state: 'needs_pairing', port: MERONPAN_DEFAULT_PORT, enabled: false, backends: [] }
      }
      if (cmd === 'translate.pair') {
        pairListener?.({ state: 'pairing', code: '482910' })
        expect(translation$.setupPrompt.peek()?.code).toBe('482910')
        return {
          state: 'ready',
          port: MERONPAN_DEFAULT_PORT,
          enabled: true,
          backend: { id: 'claude', name: 'Claude Code', onDevice: false },
          backends: [{ id: 'claude', name: 'Claude Code', available: true, onDevice: false }],
        }
      }
      if (cmd === 'translate.languages') return { tags: ['en'] }
      if (cmd === 'translate.text') return { text: 'Paired translation', sourceLanguage: 'fr', backend: 'claude' }
      return { ok: true }
    })

    requestMessageTranslation(msg, null)
    await flush()
    expect(translation$.setupPrompt.peek()?.kind).toBe('not_running')

    await launchMeronpan()
    await flush()
    await flush()
    expect(translation$.setupPrompt.peek()).toBeNull()
    expect(translatedBodyOf(getMessageTranslationState(msg))).toBe('Paired translation')

    // saveMeronpanPort & forgetTranslationPairing & cancelTranslationPairing
    let cancelled = false
    installInvokeMock(async (cmd, payload) => {
      if (cmd === 'translate.setPort') {
        return { state: 'ready', port: payload.port, enabled: true, backends: [] }
      }
      if (cmd === 'translate.forgetPairing') {
        return { state: 'needs_pairing', port: 44000, enabled: false, backends: [] }
      }
      if (cmd === 'translate.pairCancel') {
        cancelled = true
        return { ok: true }
      }
      return { ok: true }
    })
    const portRes = await saveMeronpanPort(44000)
    expect(portRes.status.port).toBe(44000)
    const forgotten = await forgetTranslationPairing()
    expect(forgotten.state).toBe('needs_pairing')
    cancelTranslationPairing()
    expect(cancelled).toBe(true)

    // port_in_use opens port_in_use setup prompt and saveMeronpanPort(0) resets to automatic
    installInvokeMock(async (cmd, payload) => {
      if (cmd === 'translate.status') {
        return { state: 'port_in_use', port: 43828, portSource: 'default', enabled: false, backends: [] }
      }
      if (cmd === 'translate.setPort' && payload.port === 0) {
        return { state: 'ready', port: 44123, portSource: 'app_json', enabled: true, backends: [] }
      }
      return { ok: true }
    })
    translation$.status.set({
      state: 'port_in_use',
      port: 43828,
      portSource: 'default',
      enabled: false,
      backends: [],
    })
    requestMessageTranslation(msg, null)
    await flush()
    expect(translation$.setupPrompt.peek()?.kind).toBe('port_in_use')
    expect(translation$.setupPrompt.peek()?.port).toBe(43828)

    const autoRes = await saveMeronpanPort(0)
    expect(autoRes.status.port).toBe(44123)
    expect(autoRes.status.portSource).toBe('app_json')
  })

  it('skips opt-in when Meronpan default is bergamot (onDevice), requires opt-in for cloud agent, and tracks download progress', async () => {
    const listener: { fn: ((data: any) => void) | null } = { fn: null }
    ;(window as any).runtime = {
      EventsOn: (name: string, fn: (data: any) => void) => {
        if (name === 'translate.progress') listener.fn = fn
        return () => {
          if (name === 'translate.progress') listener.fn = null
        }
      },
    }

    resetTranslationStateForTests()
    settings$.translationBackend.set('')
    settings$.translationOptedInBackends.set([])

    const bergamotBackend = {
      id: 'bergamot',
      name: 'Firefox Translations (on-device)',
      available: true,
      onDevice: true,
    }
    const claudeBackend = {
      id: 'claude',
      name: 'Claude Code',
      available: true,
      onDevice: false,
    }

    translation$.status.set({
      state: 'ready',
      port: MERONPAN_DEFAULT_PORT,
      enabled: true,
      backend: { id: 'bergamot', name: bergamotBackend.name, onDevice: true },
      onDevice: true,
      backends: [bergamotBackend, claudeBackend],
    })

    const calls: any[] = []
    let finishBergamot: ((v: any) => void) | null = null
    installInvokeMock(async (cmd, payload) => {
      if (cmd === 'translate.languages') return { tags: ['en', 'ja'] }
      if (cmd === 'translate.text') {
        calls.push(payload)
        if (payload.backend === '') {
          return new Promise((resolve) => {
            finishBergamot = resolve
          })
        }
        return { text: 'Via Claude', sourceLanguage: 'fr', backend: payload.backend }
      }
      return { ok: true }
    })

    // 1. Meronpan default is bergamot (onDevice: true) -> NO opt-in prompt!
    const msg = makeMessage({ id: 'msg-bg', body: 'Bonjour' })
    requestMessageTranslation(msg, null)
    expect(translation$.pendingOptIn.peek()).toBeNull()
    await flush()

    // Progress event updates state.progress while downloading
    expect(calls).toHaveLength(1)
    listener.fn?.({ requestId: calls[0].requestId, progress: 42, total: 100 })
    expect(getMessageTranslationState(msg)?.progress).toEqual({ progress: 42, total: 100 })

    // Complete with unsupported_language -> never switches silently to cloud
    ;(finishBergamot as ((v: any) => void) | null)?.({ problem: 'unsupported_language' })
    await flush()
    expect(getMessageTranslationState(msg)?.failed).toBe(true)
    expect(getMessageTranslationState(msg)?.problem).toBe('unsupported_language')
    expect(calls).toHaveLength(1)

    // 2. Clicking 'Translate with Claude Code' goes through cloud opt-in first!
    const cloud = firstAvailableCloudBackend(translation$.status.peek())!
    expect(cloud.id).toBe('claude')
    requestMessageTranslationWithBackend(msg, { tag: 'en', name: 'English' }, cloud)
    expect(translation$.pendingOptIn.peek()?.backend.id).toBe('claude')
    expect(calls).toHaveLength(1)

    // Confirming opt-in sends explicit backend: 'claude' without mutating default setting
    confirmTranslationOptIn()
    await flush()
    expect(calls).toHaveLength(2)
    expect(calls[1].backend).toBe('claude')
    expect(settings$.translationBackend.peek()).toBe('')
    expect(translatedBodyOf(getMessageTranslationState(msg))).toBe('Via Claude')
    expect(getMessageTranslationState(msg)?.result?.onDevice).toBe(false)
  })
})
