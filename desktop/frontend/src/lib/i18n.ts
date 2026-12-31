import {
  Fragment,
  cloneElement,
  createElement,
  isValidElement,
  useEffect,
  useMemo,
  useState,
  type ReactElement,
  type ReactNode,
} from 'react'
import IntlMessageFormat from 'intl-messageformat'
import english from '../generated/locales/en.json'
import {
  languageNativeNames,
  messageLoaders,
  supportedI18nLanguages,
  type SupportedI18nLanguage,
} from '../generated/locales'

export { languageNativeNames, supportedI18nLanguages, type SupportedI18nLanguage }

type TranslationValues = Record<string, unknown> & { defaultValue?: string }
type Listener = () => void

const listeners = new Set<Listener>()
const formatterCache = new Map<string, IntlMessageFormat>()

const localeForIntl = (language: SupportedI18nLanguage) => language.replace('_', '-')

const isSupportedLanguage = (value?: string | null): value is SupportedI18nLanguage =>
  Boolean(value && supportedI18nLanguages.includes(value as any))

const messages: Partial<Record<SupportedI18nLanguage, Record<string, string>>> & { en: Record<string, string> } = {
  en: english,
}

let currentLanguage: SupportedI18nLanguage = 'en'
// The language asked for last, which may still be loading.
let wantedLanguage: SupportedI18nLanguage = 'en'
// Counts the changes to how texts are written: the language, or the clock.
let revision = 0

async function loadMessages(language: SupportedI18nLanguage) {
  if (language === 'en' || messages[language]) return
  messages[language] = (await messageLoaders[language]()).default
}

function notify() {
  revision++
  for (const listener of listeners) listener()
}

function messageFor(language: SupportedI18nLanguage, key: string, defaultValue?: string) {
  return messages[language]?.[key] ?? messages.en[key] ?? defaultValue ?? key
}

function formatMessage(language: SupportedI18nLanguage, key: string, values: TranslationValues = {}) {
  const source = messageFor(language, key, values.defaultValue)
  const cacheKey = `${language}\0${key}\0${source}`
  let formatter = formatterCache.get(cacheKey)
  if (!formatter) {
    formatter = new IntlMessageFormat(source, localeForIntl(language), undefined, { ignoreTag: false })
    formatterCache.set(cacheKey, formatter)
  }
  return formatter.format(values)
}

export const resolveI18nLanguageFromWebLocale = (localeStr?: string): SupportedI18nLanguage | undefined => {
  if (!localeStr) {
    return undefined
  }
  const normalized = localeStr.replace('_', '-')
  const parts = normalized.split('-')
  const lang = parts[0].toLowerCase()

  if (lang === 'zh') {
    if (parts.includes('Hans')) return 'zh_Hans'
    if (parts.includes('Hant')) return 'zh_Hant'
    const region = parts[1]?.toUpperCase()
    return region === 'TW' || region === 'HK' || region === 'MO' || region === 'CHT' ? 'zh_Hant' : 'zh_Hans'
  }

  if (lang === 'pt') {
    const region = parts[1]?.toUpperCase()
    return region === 'BR' ? 'pt_BR' : 'pt'
  }

  return isSupportedLanguage(lang) ? (lang as SupportedI18nLanguage) : undefined
}

export const normalizeI18nLanguage = (value?: string | null): SupportedI18nLanguage | null =>
  value == null ? null : isSupportedLanguage(value) ? value : null

export function t(key: string, values: TranslationValues = {}): string {
  const formatted = formatMessage(currentLanguage, key, values)
  return Array.isArray(formatted) ? formatted.join('') : String(formatted)
}

export function translationTemplate(key: string): string {
  return messageFor(currentLanguage, key)
}

export function useTranslation() {
  const [language, setLanguage] = useState(currentLanguage)
  const [shownRevision, setShownRevision] = useState(revision)

  useEffect(() => {
    const listener = () => {
      setLanguage(currentLanguage)
      setShownRevision(revision)
    }
    listeners.add(listener)
    return () => void listeners.delete(listener)
  }, [])

  return useMemo(
    () => ({
      t: (key: string, values: TranslationValues = {}) => {
        const formatted = formatMessage(language, key, values)
        return Array.isArray(formatted) ? formatted.join('') : String(formatted)
      },
      i18n,
    }),
    // A new `t` for a new clock too, for the times memoized with it.
    [language, shownRevision],
  )
}

export function Trans({
  i18nKey,
  values = {},
  components = {},
}: {
  i18nKey: string
  values?: TranslationValues
  components?: Record<string, ReactElement>
}) {
  const [language, setLanguage] = useState(currentLanguage)

  useEffect(() => {
    const listener = () => setLanguage(currentLanguage)
    listeners.add(listener)
    return () => void listeners.delete(listener)
  }, [])

  const richValues = useMemo(() => {
    const out: Record<string, unknown> = { ...values }
    for (const [name, component] of Object.entries(components)) {
      out[name] = (chunks: ReactNode[]) =>
        isValidElement(component) ? cloneElement(component, { key: name }, chunks) : chunks
    }
    return out
  }, [components, values])

  const formatted = formatMessage(language, i18nKey, richValues)
  return createElement(Fragment, null, formatted as ReactNode)
}

const i18n = {
  get language() {
    return currentLanguage
  },
  /** Renders again what is on screen, for times whose clock changed. */
  refresh: notify,
  /** Loads the language's texts, then shows them. When they can't be loaded, or
   * another language was asked for meanwhile, the shown language stays. Resolves
   * with the language shown. */
  async changeLanguage(language: string) {
    const next = normalizeI18nLanguage(language) ?? 'en'
    wantedLanguage = next
    try {
      await loadMessages(next)
    } catch (error) {
      console.error(`Could not load the texts for ${next}`, error)
      return currentLanguage
    }
    if (next === wantedLanguage && next !== currentLanguage) {
      currentLanguage = next
      notify()
    }
    return currentLanguage
  },
}

export default i18n
