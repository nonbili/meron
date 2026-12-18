import { observable } from '@legendapp/state'
import { invoke } from '../lib/bridge'
import { mailHtmlToText } from '../lib/html'
import { prepareHtmlTranslation, type HtmlTranslationProjection, type TranslatedHtml } from '../lib/htmlTranslation'
import i18n from '../lib/i18n'
import { splitQuotedBody } from '../components/chat/quoteFold'
import { settings$ } from './settings'
import type { Message } from '../types'

export const MERONPAN_RELEASES_URL = 'https://github.com/nonbili/meronpan/releases/latest'
export const MERONPAN_DEFAULT_PORT = 43828

export type TranslationProblem =
  | 'agent_not_found'
  | 'agent_auth'
  | 'unknown_language'
  | 'unsupported_language'
  | 'offline'
  | 'download_failed'
  | 'bad_output'
  | 'too_long'
  | 'timeout'
  | 'failed'

export type TranslationConnectionState =
  'not_installed' | 'not_running' | 'port_in_use' | 'needs_pairing' | 'pairing' | 'incompatible' | 'ready'

export type TranslationPortSource = 'manual' | 'app_json' | 'default'

export type TranslationBackendInfo = {
  id: string
  name: string
  available: boolean
  onDevice: boolean
}

export type TranslationBackendRef = {
  id: string
  name: string
  onDevice: boolean
}

export type TranslationStatus = {
  state: TranslationConnectionState
  enabled: boolean
  port: number
  portSource?: TranslationPortSource
  isMAS?: boolean
  wasPaired?: boolean
  pairingCode?: string
  protocolVersion?: string
  backend?: TranslationBackendRef | null
  onDevice?: boolean
  features?: string[]
  backends: TranslationBackendInfo[]
  error?: string
}

export type TranslationSetupPrompt = {
  kind: 'not_installed' | 'not_running' | 'port_in_use' | 'pairing' | 'incompatible'
  isMAS?: boolean
  port?: number
  code?: string
  busy?: boolean
  error?: string | null
  pendingMessage?: Message | null
  pendingTarget?: MailTranslationLanguage | null
}

export type MailTranslationLanguage = {
  tag: string
  name: string
}

export type MessageTranslationResult = {
  text: string
  html?: string
  /** Asked for from a view showing the HTML body. [html] is set when the HTML
   *  translation succeeded; else [text] translates the plain text. */
  fromHtmlView?: boolean
  target: MailTranslationLanguage
  sourceLanguage: string
  backendId: string
  backendName: string
  onDevice: boolean
  unchanged: boolean
}

export type MessageTranslationState = {
  original: string
  originalHtml: string | null
  quoteStart: number | null
  languages: MailTranslationLanguage[]
  /** The language asked for: the one being translated into while loading. */
  target: MailTranslationLanguage | null
  /** The last finished translation, kept on screen while another language loads. */
  result: MessageTranslationResult | null
  showOriginal: boolean
  loading: boolean
  progress: { progress: number; total: number } | null
  failed: boolean
  problem: TranslationProblem | null
}

export type PendingTranslationOptIn = {
  message: Message
  target: MailTranslationLanguage | null
  backend: TranslationBackendInfo
  explicitBackend?: boolean
}

type TranslateTextResponse = {
  text?: string
  sourceLanguage?: string
  backend?: string
  problem?: TranslationProblem
}

type LanguagesResponse = {
  tags?: string[]
}

const CODE_FENCE_LINE = /^(`{3,}|~{3,})[\w-]*$/
const MARKDOWN_LINK = /\[([^\]]+)\]\((?:https?:\/\/|mailto:)[^)\s]+\)/g

/** The text a translation is made from: the reply without its quote, as the reader sees it. */
export function translatableText(
  message: Pick<Message, 'body' | 'body_html' | 'body_quote_start' | 'body_links'>,
): string {
  const rawBody = message.body ?? ''
  if (rawBody.trim()) {
    const { reply } = splitQuotedBody(rawBody, message.body_quote_start)
    return reply
      .replace(MARKDOWN_LINK, '$1')
      .split(/\r?\n/)
      .filter((line) => !CODE_FENCE_LINE.test(line.trim()))
      .join('\n')
      .trim()
  }
  return message.body_html ? mailHtmlToText(message.body_html).trim() : ''
}

function translationScript(tag: string): string | null {
  const parts = tag.replace(/_/g, '-').split('-')
  for (let i = 1; i < parts.length; i += 1) {
    const part = parts[i]
    if (part.length === 4 && /^[a-zA-Z]+$/.test(part)) return part
  }
  if (parts[0].toLowerCase() === 'zh') {
    const region = parts[1]?.toUpperCase()
    if (region === 'TW' || region === 'HK' || region === 'MO' || region === 'CHT') return 'Hant'
    if (region === 'CN' || region === 'SG' || region === 'CHS') return 'Hans'
  }
  return null
}

function translationLanguageAlias(base: string): string | null {
  switch (base.toLowerCase()) {
    case 'nb':
      return 'no'
    case 'no':
      return 'nb'
    case 'fil':
      return 'tl'
    case 'tl':
      return 'fil'
    default:
      return null
  }
}

export function defaultMailTranslationTarget(
  languages: MailTranslationLanguage[],
  appLocale: string,
): MailTranslationLanguage | null {
  if (languages.length === 0) return null
  const tag = appLocale.replace(/_/g, '-')
  const base = tag.split('-')[0] ?? ''
  const script = translationScript(tag)

  const exact = languages.find((lang) => lang.tag.toLowerCase() === tag.toLowerCase())
  if (exact) return exact

  const baseMatch = languages.find((lang) => {
    const candidateBase = lang.tag.split('-')[0] ?? ''
    if (candidateBase.toLowerCase() !== base.toLowerCase()) return false
    const candidateScript = translationScript(lang.tag)
    return script == null || candidateScript == null || script.toLowerCase() === candidateScript.toLowerCase()
  })
  if (baseMatch) return baseMatch

  const alias = translationLanguageAlias(base)
  if (alias) {
    const aliasMatch = languages.find((lang) => (lang.tag.split('-')[0] ?? '').toLowerCase() === alias)
    if (aliasMatch) return aliasMatch
  }

  return languages.find((lang) => lang.tag === 'en') ?? languages[0] ?? null
}

export function isSameBaseLanguage(sourceLanguage: string, targetTag: string): boolean {
  const src = sourceLanguage.trim().replace(/_/g, '-')
  const tgt = targetTag.trim().replace(/_/g, '-')
  if (!src || !tgt) return false
  const srcBase = (src.split('-')[0] ?? '').toLowerCase()
  const tgtBase = (tgt.split('-')[0] ?? '').toLowerCase()
  const baseMatches = srcBase === tgtBase || translationLanguageAlias(srcBase) === tgtBase
  if (!baseMatches) return false
  const srcScript = translationScript(src)
  const tgtScript = translationScript(tgt)
  if (srcScript && tgtScript) return srcScript.toLowerCase() === tgtScript.toLowerCase()
  return true
}

export function localizeLanguageTags(tags: string[], displayLocale: string): MailTranslationLanguage[] {
  const locale = (displayLocale || 'en').replace(/_/g, '-')
  let displayNames: Intl.DisplayNames | null = null
  try {
    displayNames = new Intl.DisplayNames([locale], { type: 'language' })
  } catch {
    displayNames = null
  }
  const collator = new Intl.Collator(locale, { sensitivity: 'base' })
  return tags
    .map((tag) => {
      let name = tag
      try {
        name = displayNames?.of(tag) || tag
      } catch {
        name = tag
      }
      return { tag, name }
    })
    .sort((a, b) => collator.compare(a.name, b.name))
}

/** Formats legacy `%1$s` strings (shared with mobile) on desktop. */
export function formatPrintf1(template: string, value: string): string {
  return template.replace(/%1\$s/g, value)
}

export function formatPairingCode(code: string): string {
  if (code.length === 6) return `${code.slice(0, 3)} ${code.slice(3)}`
  return code
}

export function translatedBodyOf(state: MessageTranslationState | null | undefined): string | null {
  if (!state?.result || state.showOriginal || state.result.unchanged) return null
  return state.result.text
}

export function translatedHtmlOf(state: MessageTranslationState | null | undefined): string | null {
  if (!state?.result || state.showOriginal || state.result.unchanged) return null
  return state.result.html ?? null
}

export function isTranslationAvailable(status: TranslationStatus): boolean {
  return status.enabled && status.backends.some((b) => b.available)
}

/**
 * Whether the Translate action should be shown in message menus.
 * Shown whenever translation could become available (including not_installed /
 * not_running / needs_pairing), except on MAS where it is shown only if
 * Meronpan is reachable or was paired before.
 */
export function canShowTranslateAction(status: TranslationStatus): boolean {
  if (!status.isMAS) return true
  if (status.wasPaired) return true
  return (
    status.state === 'ready' ||
    status.state === 'needs_pairing' ||
    status.state === 'pairing' ||
    status.state === 'port_in_use' ||
    status.state === 'incompatible'
  )
}

export function firstAvailableCloudBackend(status: TranslationStatus): TranslationBackendInfo | null {
  return status.backends.find((b) => b.available && !b.onDevice) ?? null
}

export function activeTranslationBackend(
  status: TranslationStatus,
  preferredId = settings$.translationBackend.peek(),
): TranslationBackendInfo | null {
  if (!status.enabled) return null
  if (preferredId) {
    const match = status.backends.find((b) => b.id === preferredId && b.available)
    if (match) return match
    return null
  }
  if (status.backend) {
    const fromDefault = status.backends.find((b) => b.id === status.backend?.id && b.available)
    if (fromDefault) return fromDefault
    return {
      id: status.backend.id,
      name: status.backend.name,
      available: true,
      onDevice: status.backend.onDevice,
    }
  }
  return status.backends.find((b) => b.available) ?? null
}

function defaultStatus(): TranslationStatus {
  return {
    state: 'not_installed',
    enabled: false,
    port: MERONPAN_DEFAULT_PORT,
    backends: [],
  }
}

function normalizeStatus(raw: Partial<TranslationStatus> | null | undefined): TranslationStatus {
  const backends = Array.isArray(raw?.backends) ? raw.backends : []
  const enabled = Boolean(raw?.enabled)
  const state: TranslationConnectionState = raw?.state ?? (enabled ? 'ready' : 'not_installed')
  const portSource: TranslationPortSource =
    raw?.portSource === 'manual' || raw?.portSource === 'app_json' ? raw.portSource : 'default'
  return {
    state,
    enabled: enabled || state === 'ready',
    port: typeof raw?.port === 'number' && raw.port >= 1024 ? raw.port : MERONPAN_DEFAULT_PORT,
    portSource,
    isMAS: Boolean(raw?.isMAS),
    wasPaired: Boolean(raw?.wasPaired),
    pairingCode: raw?.pairingCode,
    protocolVersion: raw?.protocolVersion,
    backend: raw?.backend ?? null,
    onDevice: raw?.onDevice,
    features: Array.isArray(raw?.features) ? raw.features : [],
    backends,
    error: raw?.error,
  }
}

export const translation$ = observable<{
  status: TranslationStatus
  loaded: boolean
  states: Record<string, MessageTranslationState>
  pendingOptIn: PendingTranslationOptIn | null
  setupPrompt: TranslationSetupPrompt | null
}>({
  status: defaultStatus(),
  loaded: false,
  states: {},
  pendingOptIn: null,
  setupPrompt: null,
})

let cachedTags: string[] = []
const activeRequests = new Map<string, string>()
let pairingListenerUnsub: (() => void) | null = null
let progressListenerUnsub: (() => void) | null = null

function ensureTranslationEventListeners() {
  const eventsOn = (window as any).runtime?.EventsOn
  if (typeof eventsOn !== 'function') return
  if (!pairingListenerUnsub) {
    const off = eventsOn('translate.pairing', (payload: unknown) => {
      const data = (payload && typeof payload === 'object' ? payload : {}) as {
        state?: string
        code?: string
      }
      if (data.state === 'pairing' && typeof data.code === 'string' && data.code) {
        const current = translation$.setupPrompt.peek()
        translation$.setupPrompt.set({
          kind: 'pairing',
          code: data.code,
          busy: true,
          error: null,
          pendingMessage: current?.pendingMessage ?? null,
          pendingTarget: current?.pendingTarget ?? null,
        })
      }
    })
    if (typeof off === 'function') {
      pairingListenerUnsub = off
    }
  }
  if (!progressListenerUnsub) {
    const off = eventsOn('translate.progress', (payload: unknown) => {
      const data = (payload && typeof payload === 'object' ? payload : {}) as {
        requestId?: string
        progress?: number
        total?: number
      }
      if (!data.requestId) return
      for (const [msgId, reqId] of activeRequests.entries()) {
        if (reqId !== data.requestId) continue
        const states = translation$.states.peek()
        const existing = states[msgId]
        if (!existing || !existing.loading) return
        setMessageState(msgId, {
          ...existing,
          progress: {
            progress: Number(data.progress ?? 0),
            total: Number(data.total ?? 1),
          },
        })
        return
      }
    })
    if (typeof off === 'function') {
      progressListenerUnsub = off
    }
  }
}

function nextRequestId(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return crypto.randomUUID()
  }
  return `tr-${Date.now()}-${Math.random().toString(36).slice(2)}`
}

function currentAppLocale(): string {
  return (settings$.language.peek() || i18n.language || navigator.language || 'en').replace(/_/g, '-')
}

export async function loadTranslationStatus(): Promise<TranslationStatus> {
  ensureTranslationEventListeners()
  try {
    const raw = await invoke<Partial<TranslationStatus>>('translate.status', {
      backend: settings$.translationBackend.peek(),
    })
    const normalized = normalizeStatus(raw)
    translation$.status.set(normalized)
    translation$.loaded.set(true)
    return normalized
  } catch {
    const empty = defaultStatus()
    translation$.status.set(empty)
    translation$.loaded.set(true)
    return empty
  }
}

export async function launchMeronpan(): Promise<TranslationStatus> {
  const prev = translation$.setupPrompt.peek()
  if (prev) {
    translation$.setupPrompt.set({ ...prev, busy: true, error: null })
  }
  try {
    const raw = await invoke<Partial<TranslationStatus>>('translate.launch', {
      backend: settings$.translationBackend.peek(),
    })
    const status = normalizeStatus(raw)
    translation$.status.set(status)
    translation$.loaded.set(true)

    const pendingMessage = prev?.pendingMessage ?? null
    const pendingTarget = prev?.pendingTarget ?? null

    if (status.state === 'ready') {
      translation$.setupPrompt.set(null)
      if (pendingMessage) {
        continueAfterReady(status, pendingMessage, pendingTarget)
      }
    } else if (status.state === 'needs_pairing' || status.state === 'pairing') {
      void startTranslationPairing(pendingMessage, pendingTarget)
    } else if (status.state === 'incompatible') {
      translation$.setupPrompt.set({
        kind: 'incompatible',
        pendingMessage,
        pendingTarget,
      })
    } else if (status.state === 'port_in_use') {
      translation$.setupPrompt.set({
        kind: 'port_in_use',
        port: status.port,
        pendingMessage,
        pendingTarget,
      })
    } else if (status.state === 'not_installed') {
      translation$.setupPrompt.set({
        kind: 'not_installed',
        pendingMessage,
        pendingTarget,
      })
    } else if (prev) {
      translation$.setupPrompt.set({
        ...prev,
        kind: 'not_running',
        isMAS: status.isMAS,
        busy: false,
        error: status.error || null,
      })
    }
    return status
  } catch (err) {
    if (prev) {
      translation$.setupPrompt.set({
        ...prev,
        busy: false,
        error: err instanceof Error ? err.message : String(err),
      })
    }
    return translation$.status.peek()
  }
}

export async function startTranslationPairing(
  pendingMessage: Message | null = null,
  pendingTarget: MailTranslationLanguage | null = null,
): Promise<TranslationStatus | null> {
  ensureTranslationEventListeners()
  const existing = translation$.setupPrompt.peek()
  const msg = pendingMessage ?? existing?.pendingMessage ?? null
  const tgt = pendingTarget ?? existing?.pendingTarget ?? null

  translation$.setupPrompt.set({
    kind: 'pairing',
    code: existing?.kind === 'pairing' ? existing.code : undefined,
    busy: true,
    error: null,
    pendingMessage: msg,
    pendingTarget: tgt,
  })

  try {
    const raw = await invoke<Partial<TranslationStatus>>('translate.pair')
    const status = normalizeStatus(raw)
    translation$.status.set(status)
    translation$.loaded.set(true)
    if (status.state === 'ready') {
      translation$.setupPrompt.set(null)
      if (msg) {
        continueAfterReady(status, msg, tgt)
      }
      return status
    }
    translation$.setupPrompt.set({
      kind: status.state === 'incompatible' ? 'incompatible' : 'pairing',
      busy: false,
      error: status.error || null,
      pendingMessage: msg,
      pendingTarget: tgt,
    })
    return status
  } catch (err) {
    const current = translation$.setupPrompt.peek()
    // If the user already closed/cancelled the dialog, leave it closed.
    if (!current || current.kind !== 'pairing') return null
    translation$.setupPrompt.set({
      ...current,
      busy: false,
      error: err instanceof Error ? err.message : String(err),
    })
    return null
  }
}

export function cancelTranslationPairing() {
  translation$.setupPrompt.set(null)
  void invoke('translate.pairCancel').catch(() => undefined)
}

export function dismissTranslationSetupPrompt() {
  const current = translation$.setupPrompt.peek()
  if (current?.kind === 'pairing' && current.busy) {
    cancelTranslationPairing()
    return
  }
  translation$.setupPrompt.set(null)
}

export async function forgetTranslationPairing(): Promise<TranslationStatus> {
  cachedTags = []
  try {
    const raw = await invoke<Partial<TranslationStatus>>('translate.forgetPairing')
    const status = normalizeStatus(raw)
    translation$.status.set(status)
    return status
  } catch {
    return loadTranslationStatus()
  }
}

export async function saveMeronpanPort(port: number): Promise<{ status: TranslationStatus; error?: string }> {
  cachedTags = []
  try {
    const raw = await invoke<Partial<TranslationStatus>>('translate.setPort', { port })
    const status = normalizeStatus(raw)
    translation$.status.set(status)
    return { status }
  } catch (err) {
    const status = await loadTranslationStatus()
    return { status, error: err instanceof Error ? err.message : String(err) }
  }
}

export function getMessageTranslationState(
  message: Pick<Message, 'id' | 'body' | 'body_html' | 'body_quote_start' | 'body_missing'>,
  states: Record<string, MessageTranslationState> = translation$.states.peek(),
): MessageTranslationState | null {
  if (message.body_missing) return null
  const state = states[message.id]
  if (!state) return null
  if (
    state.original !== message.body ||
    state.originalHtml !== (message.body_html ?? null) ||
    state.quoteStart !== (message.body_quote_start ?? null)
  ) {
    return null
  }
  return state
}

async function fetchLanguages(): Promise<MailTranslationLanguage[]> {
  if (cachedTags.length === 0) {
    const resp = await invoke<LanguagesResponse>('translate.languages')
    cachedTags = Array.isArray(resp?.tags) ? resp.tags : []
  }
  return localizeLanguageTags(cachedTags, currentAppLocale())
}

function rememberedTarget(available: MailTranslationLanguage[]): MailTranslationLanguage | null {
  const remembered = settings$.translationTarget.peek()
  return (
    available.find((lang) => lang.tag === remembered) ?? defaultMailTranslationTarget(available, currentAppLocale())
  )
}

function setMessageState(id: string, next: MessageTranslationState | null) {
  const current = { ...translation$.states.peek() }
  if (next === null) delete current[id]
  else current[id] = next
  translation$.states.set(current)
}

// Whether each message was last asked to translate from a view showing its
// HTML body. Only then is the HTML kept: a plain-text view shows the text/plain
// alternative, which the HTML one may not match. Remembered per message so the
// setup, pairing and opt-in detours resume with it.
const htmlViews = new Map<string, boolean>()

function rememberView(message: Message, html: boolean | undefined) {
  if (html !== undefined) htmlViews.set(message.id, html && !!message.body_html)
}

// The projection of a message's HTML body for the HTML translation path, when
// the backend is the selected on-device Bergamot advertising it.
function htmlProjectionFor(
  message: Message,
  backend: Pick<TranslationBackendInfo, 'id' | 'onDevice'> | null,
): HtmlTranslationProjection | null {
  const status = translation$.status.peek()
  if (
    backend?.id !== 'bergamot' ||
    !backend.onDevice ||
    status.backend?.id !== backend.id ||
    !status.features?.includes('translate_html') ||
    !message.body_html
  ) {
    return null
  }
  return prepareHtmlTranslation(message.body_html)
}

export function toggleMessageTranslation(message: Message, html?: boolean) {
  rememberView(message, html)
  const current = getMessageTranslationState(message)
  if (current?.loading) return
  if (current?.failed) {
    requestMessageTranslation(message, current.target)
    return
  }
  if (current?.result) {
    // Showing the translation again from a view of the other alternative
    // translates that one, rather than reusing a translation of different text.
    // Only when that view would get a different translation: the HTML one in
    // place of one asked for from a plain view, if the engine can now keep the
    // HTML, or the plain text in place of the HTML one.
    const otherView =
      current.showOriginal &&
      html !== undefined &&
      (html && message.body_html
        ? !current.result.fromHtmlView &&
          htmlProjectionFor(message, activeTranslationBackend(translation$.status.peek())) !== null
        : !!current.result.html)
    if (otherView) {
      requestMessageTranslation(message, current.result.target)
      return
    }
    setMessageState(message.id, { ...current, showOriginal: !current.showOriginal })
    return
  }
  requestMessageTranslation(message, null)
}

export function chooseMessageTranslationLanguage(message: Message, language: MailTranslationLanguage, html?: boolean) {
  rememberView(message, html)
  settings$.translationTarget.set(language.tag)
  requestMessageTranslation(message, language)
}

function continueAfterReady(status: TranslationStatus, message: Message, target: MailTranslationLanguage | null) {
  const text = translatableText(message)
  if (!text) return
  const backend = activeTranslationBackend(status)
  if (!backend) {
    setMessageState(message.id, {
      original: message.body,
      originalHtml: message.body_html ?? null,
      quoteStart: message.body_quote_start ?? null,
      languages: [],
      target,
      result: null,
      showOriginal: false,
      loading: false,
      progress: null,
      failed: true,
      problem: 'agent_not_found',
    })
    return
  }
  startOrPromptTranslation(message, text, target, backend)
}

function routeUnavailableStatus(status: TranslationStatus, message: Message, target: MailTranslationLanguage | null) {
  switch (status.state) {
    case 'ready':
      continueAfterReady(status, message, target)
      return
    case 'not_installed':
      translation$.setupPrompt.set({
        kind: 'not_installed',
        pendingMessage: message,
        pendingTarget: target,
      })
      return
    case 'not_running':
      translation$.setupPrompt.set({
        kind: 'not_running',
        isMAS: status.isMAS,
        pendingMessage: message,
        pendingTarget: target,
      })
      return
    case 'port_in_use':
      translation$.setupPrompt.set({
        kind: 'port_in_use',
        port: status.port,
        pendingMessage: message,
        pendingTarget: target,
      })
      return
    case 'needs_pairing':
    case 'pairing':
      void startTranslationPairing(message, target)
      return
    case 'incompatible':
      translation$.setupPrompt.set({
        kind: 'incompatible',
        pendingMessage: message,
        pendingTarget: target,
      })
      return
  }
}

export function requestMessageTranslation(message: Message, target: MailTranslationLanguage | null, html?: boolean) {
  rememberView(message, html)
  if (message.body_missing) return
  const text = translatableText(message)
  if (!text) return
  const status = translation$.status.peek()
  const backend = activeTranslationBackend(status)
  if (status.state === 'ready' && backend) {
    startOrPromptTranslation(message, text, target, backend)
    return
  }

  void loadTranslationStatus().then((refreshed) => {
    routeUnavailableStatus(refreshed, message, target)
  })
}

export function requestMessageTranslationWithBackend(
  message: Message,
  target: MailTranslationLanguage | null,
  backend: TranslationBackendInfo,
  html?: boolean,
) {
  rememberView(message, html)
  if (message.body_missing) return
  const text = translatableText(message)
  if (!text) return
  startOrPromptTranslation(message, text, target, backend, true)
}

function startOrPromptTranslation(
  message: Message,
  text: string,
  target: MailTranslationLanguage | null,
  backend: TranslationBackendInfo,
  explicitBackend = false,
) {
  if (!backend.onDevice && !settings$.translationOptedInBackends.peek().includes(backend.id)) {
    translation$.pendingOptIn.set({ message, target, backend, explicitBackend })
    return
  }

  void runTranslation(message, text, target, backend, explicitBackend)
}

export function confirmTranslationOptIn() {
  const pending = translation$.pendingOptIn.peek()
  if (!pending) return
  const current = settings$.translationOptedInBackends.peek()
  if (!current.includes(pending.backend.id)) {
    settings$.translationOptedInBackends.set([...current, pending.backend.id])
  }
  translation$.pendingOptIn.set(null)
  const text = translatableText(pending.message)
  if (text) {
    void runTranslation(pending.message, text, pending.target, pending.backend, Boolean(pending.explicitBackend))
  }
}

export function dismissTranslationOptIn() {
  translation$.pendingOptIn.set(null)
}

async function runTranslation(
  message: Message,
  text: string,
  target: MailTranslationLanguage | null,
  backend: TranslationBackendInfo,
  explicitBackend = false,
) {
  ensureTranslationEventListeners()
  const id = message.id
  const prevReqId = activeRequests.get(id)
  if (prevReqId) {
    void invoke('translate.cancel', { requestId: prevReqId }).catch(() => undefined)
  }

  const reqId = nextRequestId()
  activeRequests.set(id, reqId)

  const previous = getMessageTranslationState(message)
  let current: MessageTranslationState = {
    original: message.body,
    originalHtml: message.body_html ?? null,
    quoteStart: message.body_quote_start ?? null,
    languages: previous?.languages ?? [],
    target,
    result: previous?.result ?? null,
    showOriginal: previous?.showOriginal ?? false,
    loading: true,
    progress: null,
    failed: false,
    problem: null,
  }
  setMessageState(id, current)

  try {
    const available = await fetchLanguages()
    if (activeRequests.get(id) !== reqId) return
    const selected = target ?? rememberedTarget(available)
    if (!selected) {
      activeRequests.delete(id)
      setMessageState(id, null)
      return
    }
    current = { ...current, languages: available, target: selected }
    setMessageState(id, current)

    // Empty string lets Meronpan use its own default engine unless the user
    // explicitly requested a specific backend (via settings or 'Translate with <agent>').
    const requestedBackend = explicitBackend ? backend.id : settings$.translationBackend.peek().trim()
    const fromHtmlView = htmlViews.get(id) === true
    const projection = fromHtmlView ? htmlProjectionFor(message, backend) : null
    let resp: TranslateTextResponse | undefined
    let reconstructed: TranslatedHtml | null = null
    if (projection) {
      try {
        const rich = await invoke<TranslateTextResponse>('translate.html', {
          requestId: reqId,
          html: projection.projection,
          targetLanguage: selected.tag,
          backend: backend.id,
        })
        if (activeRequests.get(id) !== reqId) return
        if (!rich?.problem && rich?.backend === backend.id && rich.text) {
          reconstructed = projection.apply(rich.text)
          if (reconstructed) resp = { ...rich, text: reconstructed.text }
        }
      } catch (err) {
        if (activeRequests.get(id) !== reqId) return
        // Pairing errors take the existing recovery route. Other HTML errors
        // fall back to text on the same local engine, never to a cloud agent.
        if (String(err).toLowerCase().includes('unauthorized')) throw err
      }
    }
    if (!resp) {
      resp = await invoke<TranslateTextResponse>('translate.text', {
        requestId: reqId,
        text,
        targetLanguage: selected.tag,
        backend: projection ? backend.id : requestedBackend,
      })
    }
    if (activeRequests.get(id) !== reqId) return
    activeRequests.delete(id)

    if (resp?.problem) {
      setMessageState(id, {
        ...current,
        loading: false,
        progress: null,
        failed: true,
        problem: resp.problem,
      })
      return
    }

    const translatedText = resp?.text ?? ''
    const sourceLanguage = resp?.sourceLanguage ?? ''
    const unchanged =
      (reconstructed ? !reconstructed.changed : translatedText.trim() === text.trim()) ||
      (sourceLanguage !== '' && isSameBaseLanguage(sourceLanguage, selected.tag))

    const usedBackend = translation$.status.peek().backends.find((b) => b.id === resp?.backend) ?? backend

    setMessageState(id, {
      ...current,
      result: {
        text: translatedText,
        html: reconstructed?.html,
        fromHtmlView,
        target: selected,
        sourceLanguage,
        backendId: usedBackend.id,
        backendName: usedBackend.name,
        onDevice: usedBackend.onDevice,
        unchanged,
      },
      showOriginal: false,
      loading: false,
      progress: null,
      failed: false,
      problem: null,
    })
  } catch (err) {
    if (activeRequests.get(id) !== reqId) return
    activeRequests.delete(id)
    const msg = err instanceof Error ? err.message : String(err)
    if (msg.toLowerCase().includes('unauthorized')) {
      setMessageState(id, previous)
      const refreshed = await loadTranslationStatus()
      routeUnavailableStatus(refreshed, message, target)
      return
    }
    setMessageState(id, {
      ...current,
      loading: false,
      progress: null,
      failed: true,
      problem: 'failed',
    })
  }
}

export function cancelMessageTranslation(message: Message) {
  const reqId = activeRequests.get(message.id)
  if (reqId) {
    activeRequests.delete(message.id)
    void invoke('translate.cancel', { requestId: reqId }).catch(() => undefined)
  }
  const current = getMessageTranslationState(message)
  if (!current) return
  if (!current.result) {
    setMessageState(message.id, null)
  } else {
    setMessageState(message.id, {
      ...current,
      target: current.result.target,
      loading: false,
      progress: null,
      failed: false,
      problem: null,
    })
  }
}

export function resetTranslationStateForTests() {
  activeRequests.clear()
  cachedTags = []
  if (pairingListenerUnsub) {
    pairingListenerUnsub()
    pairingListenerUnsub = null
  }
  if (progressListenerUnsub) {
    progressListenerUnsub()
    progressListenerUnsub = null
  }
  translation$.status.set(defaultStatus())
  translation$.loaded.set(false)
  translation$.states.set({})
  translation$.pendingOptIn.set(null)
  translation$.setupPrompt.set(null)
}
