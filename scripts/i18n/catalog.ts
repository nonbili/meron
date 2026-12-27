#!/usr/bin/env bun
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
const canonicalLocalesDir = path.join(root, 'locales')
const desktopOutput = path.join(root, 'desktop', 'frontend', 'src', 'generated', 'locales.ts')
// One file each, so a window loads only the language it shows.
const desktopMessagesOutput = path.join(root, 'desktop', 'frontend', 'src', 'generated', 'locales')
const androidResDir = path.join(root, 'mobile', 'android', 'src', 'main', 'res')
const androidHelperOutput = path.join(
  root,
  'mobile',
  'android',
  'src',
  'main',
  'java',
  'jp',
  'nonbili',
  'meron',
  'GeneratedIcuStrings.kt',
)
const iosOutput = path.join(root, 'mobile', 'ios', 'Meron', 'Localizable.xcstrings')
const iosInfoPlistOutput = path.join(root, 'mobile', 'ios', 'Meron', 'InfoPlist.xcstrings')
const iosWidgetsOutput = path.join(root, 'mobile', 'ios', 'MeronWidgets', 'Localizable.xcstrings')

type Catalog = Record<string, string>
type Catalogs = Record<SupportedLocale, Catalog>
type LocaleTarget = { android: string; ios: string }

const pluralCategories = ['zero', 'one', 'two', 'few', 'many', 'other'] as const
type PluralCategory = (typeof pluralCategories)[number]

const supportedLocales = [
  'ar',
  'de',
  'el',
  'en',
  'es',
  'et',
  'fr',
  'hu',
  'id',
  'it',
  'ko',
  'lv',
  'nl',
  'pl',
  'pt',
  'pt_BR',
  'ru',
  'sv',
  'th',
  'tr',
  'uk',
  'vi',
  'zh_Hans',
  'zh_Hant',
  'ja',
] as const
type SupportedLocale = (typeof supportedLocales)[number]

const languageNativeNames: Record<SupportedLocale, string> = {
  ar: 'العربية',
  de: 'Deutsch',
  el: 'Ελληνικά',
  en: 'English',
  es: 'Español',
  et: 'Eesti',
  fr: 'Français',
  hu: 'Magyar',
  id: 'Bahasa Indonesia',
  it: 'Italiano',
  ko: '한국어',
  lv: 'Latviešu',
  nl: 'Nederlands',
  pl: 'Polski',
  pt: 'Português',
  pt_BR: 'Português (Brasil)',
  ru: 'Русский',
  sv: 'Svenska',
  th: 'ไทย',
  tr: 'Türkçe',
  uk: 'Українська',
  vi: 'Tiếng Việt',
  zh_Hans: '简体中文',
  zh_Hant: '繁體中文',
  ja: '日本語',
}

const localeMap: Partial<Record<SupportedLocale, LocaleTarget>> = {
  en: { android: 'values', ios: 'en' },
  pt_BR: { android: 'values-pt-rBR', ios: 'pt-BR' },
  zh_Hans: { android: 'values-b+zh+Hans', ios: 'zh-Hans' },
  zh_Hant: { android: 'values-b+zh+Hant', ios: 'zh-Hant' },
}

function main() {
  const command = process.argv[2]
  if (!command || !['validate', 'generate'].includes(command)) {
    console.error('Usage: bun scripts/i18n/catalog.ts <validate|generate>')
    process.exit(2)
  }

  const catalogs = readCanonicalCatalogs()
  validateCatalogs(catalogs)

  if (command === 'validate') return
  if (command === 'generate') {
    generateAll(catalogs)
    return
  }
}

function readCanonicalCatalogs(): Catalogs {
  const catalogs = {} as Catalogs
  for (const locale of supportedLocales) {
    const file = path.join(canonicalLocalesDir, `${locale}.json`)
    if (!fs.existsSync(file)) {
      throw new Error(`Missing catalog: ${path.relative(root, file)}`)
    }
    catalogs[locale] = JSON.parse(fs.readFileSync(file, 'utf8'))
  }
  return catalogs
}

function validateCatalogs(catalogs: Record<string, Catalog>) {
  const enKeys = Object.keys(catalogs.en).sort()
  const enSet = new Set(enKeys)
  const enPlaceholders = placeholderMap(catalogs.en)
  for (const [locale, catalog] of Object.entries(catalogs)) {
    const keys = Object.keys(catalog).sort()
    const keySet = new Set(keys)
    const missing = enKeys.filter((key) => !keySet.has(key))
    const extra = keys.filter((key) => !enSet.has(key))
    if (missing.length || extra.length) {
      throw new Error(
        `${locale} key mismatch. Missing: ${missing.join(', ') || '(none)'}. Extra: ${extra.join(', ') || '(none)'}`,
      )
    }
    for (const [key, value] of Object.entries(catalog)) {
      if (typeof value !== 'string' || value.length === 0) {
        throw new Error(`${locale}.${key} must be a non-empty string`)
      }
      // The apps show %% as is; androidEscape doubles % where Android resources need it.
      if (value.includes('%%')) throw new Error(`${locale}.${key} must write a percent sign as a single %`)
      validateBalancedBraces(locale, key, value)
      const expected = enPlaceholders[key] ?? []
      const actual = placeholders(value)
      if (expected.join('\0') !== actual.join('\0')) {
        throw new Error(
          `${locale}.${key} placeholder mismatch. Expected {${expected.join(', ')}}, got {${actual.join(', ')}}`,
        )
      }
    }
  }
}

function generateAll(catalogs: Catalogs) {
  generateDesktop(catalogs)
  generateAndroid(catalogs)
  generateIos(catalogs)
  generateIos(catalogs, iosInfoPlistOutput, ['sync.join.cameraPermission', 'settings.composer.deviceContactsPermission', 'composer.voiceNote.permission'], {
    'sync.join.cameraPermission': 'NSCameraUsageDescription',
    'settings.composer.deviceContactsPermission': 'NSContactsUsageDescription',
    'composer.voiceNote.permission': 'NSMicrophoneUsageDescription',
  })
  generateIos(catalogs, iosWidgetsOutput, Object.keys(catalogs.en).filter(isWidgetCatalogKey))
}

function generateDesktop(catalogs: Catalogs) {
  ensureDir(path.dirname(desktopOutput))
  const body = `// Generated by scripts/i18n/catalog.ts. Do not edit by hand.
export const supportedI18nLanguages = ${JSON.stringify(supportedLocales, null, 2)} as const

export type SupportedI18nLanguage = (typeof supportedI18nLanguages)[number]

export const languageNativeNames: Record<SupportedI18nLanguage, string> = ${JSON.stringify(languageNativeNames, null, 2)}

type Messages = Record<string, string>

/** English is always there: it stands in for a language that isn't loaded. */
export const messageLoaders: Record<Exclude<SupportedI18nLanguage, 'en'>, () => Promise<{ default: Messages }>> = {
${supportedLocales
  .filter((locale) => locale !== 'en')
  .map((locale) => `  ${locale}: () => import('./locales/${locale}.json'),`)
  .join('\n')}
}
`
  fs.rmSync(desktopMessagesOutput, { recursive: true, force: true })
  ensureDir(desktopMessagesOutput)
  for (const locale of supportedLocales) {
    fs.writeFileSync(path.join(desktopMessagesOutput, `${locale}.json`), JSON.stringify(catalogs[locale]))
  }
  fs.writeFileSync(desktopOutput, body)
}

function generateAndroid(catalogs: Catalogs) {
  const helperMessages = {} as Catalogs
  for (const [locale, catalog] of Object.entries(catalogs)) {
    const supportedLocale = locale as SupportedLocale
    const valuesDir = path.join(androidResDir, androidLocaleDir(supportedLocale))
    ensureDir(valuesDir)
    const simple = Object.entries(catalog).filter(([, value]) => !hasIcuPlaceholder(value))
    const lines = [
      '<?xml version="1.0" encoding="utf-8"?>',
      '<resources>',
      '    <string name="app_name">Meron</string>',
    ]
    for (const [key, value] of simple) {
      lines.push(`    <string name="${androidName(key)}">${androidEscape(value)}</string>`)
    }
    lines.push('</resources>', '')
    fs.writeFileSync(path.join(valuesDir, 'strings.xml'), lines.join('\n'))

    helperMessages[supportedLocale] = Object.fromEntries(
      Object.entries(catalog).filter(([, value]) => hasIcuPlaceholder(value)),
    )
  }

  // Keep each locale in its own method so the JVM initializer stays below 64 KiB.
  const localeMessages = Object.entries(helperMessages)
  const kotlin = `// Generated by scripts/i18n/catalog.ts. Do not edit by hand.
package jp.nonbili.meron

import jp.nonbili.meron.ui.formatIcuMessage

internal val generatedIcuStrings: Map<String, Map<String, String>> = mapOf(
${localeMessages.map(([locale], index) => `    ${kotlinString(locale)} to icuMessages${index}(),`).join('\n')}
)

${localeMessages
  .map(
    ([, messages], index) => `private fun icuMessages${index}(): Map<String, String> = mapOf(
${Object.entries(messages)
  .map(([key, value]) => `    ${kotlinString(key)} to ${kotlinString(value)},`)
  .join('\n')}
)`,
  )
  .join('\n\n')}

internal fun generatedIcuString(
    locale: String,
    key: String,
    args: Map<String, Any?> = emptyMap(),
): String {
    val messages = generatedIcuStrings[locale]
        ?: generatedIcuStrings[locale.substringBefore('-')]
        ?: generatedIcuStrings[locale.substringBefore('_')]
        ?: generatedIcuStrings["en"]
        ?: emptyMap()
    val template = messages[key] ?: generatedIcuStrings["en"]?.get(key) ?: key
    return formatIcuMessage(template, args, locale)
}
`
  fs.writeFileSync(androidHelperOutput, kotlin)
}

/** Keys the iOS widgets show besides their own `mobile.ios.widget*` ones. */
const widgetSharedKeys = [
  'accounts.unified',
  'calendar.nothingScheduled',
  'calendar.today',
  'feeds.allFeeds',
  'invite.allDay',
  'scheduled.tomorrow',
  'settings.account.account',
  'tasks.noDueDate',
]

function isWidgetCatalogKey(key: string) {
  return key.startsWith('mobile.ios.widget') || widgetSharedKeys.includes(key)
}

function generateIos(
  catalogs: Catalogs,
  output = iosOutput,
  keys = Object.keys(catalogs.en),
  keyNames: Record<string, string> = {},
) {
  ensureDir(path.dirname(output))
  const strings: Record<
    string,
    { extractionState: 'manual'; localizations: Record<string, { stringUnit: { state: 'translated'; value: string } }> }
  > = {}
  for (const key of keys.sort()) {
    const localizations: Record<string, { stringUnit: { state: 'translated'; value: string } }> = {}
    for (const locale of supportedLocales) {
      localizations[iosLocale(locale)] = {
        stringUnit: {
          state: 'translated',
          value: catalogs[locale][key],
        },
      }
    }
    strings[keyNames[key] ?? key] = {
      extractionState: 'manual',
      localizations,
    }
  }
  fs.writeFileSync(
    output,
    `${JSON.stringify(
      {
        sourceLanguage: 'en',
        strings,
        version: '1.0',
      },
      null,
      2,
    )}\n`,
  )
}

function flattenObject(value: Record<string, unknown>, prefix = ''): Catalog {
  const out: Catalog = {}
  for (const [key, item] of Object.entries(value)) {
    const nextKey = prefix ? `${prefix}.${key}` : key
    if (item && typeof item === 'object' && !Array.isArray(item)) {
      Object.assign(out, flattenObject(item, nextKey))
    } else if (typeof item === 'string') {
      out[nextKey] = item.replace(/\{\{\s*([A-Za-z0-9_]+)\s*\}\}/g, '{$1}')
    } else {
      throw new Error(`Unsupported catalog value at ${nextKey}`)
    }
  }
  return out
}

function foldPlurals(flat: Catalog): Catalog {
  const out: Catalog = {}
  const groups = new Map<string, Partial<Record<PluralCategory, string>>>()
  for (const [key, value] of Object.entries(flat)) {
    const match = key.match(/^(.*)_([a-z]+)$/)
    if (!match || !isPluralCategory(match[2])) {
      out[key] = value
      continue
    }
    const [, base, category] = match
    if (!groups.has(base)) groups.set(base, {})
    groups.get(base)[category] = value
  }

  for (const [base, variants] of groups) {
    if (!variants.other) {
      for (const [category, value] of Object.entries(variants)) out[`${base}_${category}`] = value
      continue
    }
    const categories = pluralCategories.filter((category) => variants[category])
    out[base] = `{count, plural, ${categories.map((category) => `${category} {${variants[category]}}`).join(' ')}}`
  }
  return out
}

function isPluralCategory(value: string): value is PluralCategory {
  return pluralCategories.includes(value as PluralCategory)
}

function placeholderMap(catalog: Catalog): Record<string, string[]> {
  return Object.fromEntries(Object.entries(catalog).map(([key, value]) => [key, placeholders(value)]))
}

function placeholders(value: string): string[] {
  const names = new Set<string>()
  // A plural's branch is text, even one word of it ("one {day} other {days}").
  const pattern = /,\s*plural\s*,/.test(value)
    ? /(?<!\b(?:zero|one|two|few|many|other)\s*)\{([A-Za-z][A-Za-z0-9_]*)\s*(?=[,}])/g
    : /\{([A-Za-z][A-Za-z0-9_]*)\s*(?=[,}])/g
  for (const match of value.matchAll(pattern)) {
    names.add(match[1])
  }
  return [...names].sort()
}

function validateBalancedBraces(locale: string, key: string, value: string) {
  let depth = 0
  for (const char of value) {
    if (char === '{') depth += 1
    if (char === '}') depth -= 1
    if (depth < 0) throw new Error(`${locale}.${key} has unbalanced braces`)
  }
  if (depth !== 0) throw new Error(`${locale}.${key} has unbalanced braces`)
}

function hasIcuPlaceholder(value: string) {
  return /\{[A-Za-z#]/.test(value)
}

function androidLocaleDir(locale: SupportedLocale) {
  return localeMap[locale]?.android ?? `values-${locale}`
}

function iosLocale(locale: SupportedLocale) {
  return localeMap[locale]?.ios ?? locale
}

function androidName(key: string) {
  return key
    .replace(/[^A-Za-z0-9]+/g, '_')
    .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
    .toLowerCase()
}

function androidEscape(value: string) {
  let out = value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/%(?!(?:\d+\$)?[-#+ 0,(<]*\d*(?:\.\d+)?[a-zA-Z%])/g, '%%')
    .replace(/'/g, "\\'")
  if (/^[?@]/.test(out)) out = `\\${out}`
  return out
}

function kotlinString(value: string) {
  return JSON.stringify(value)
}

function ensureDir(dir: string) {
  fs.mkdirSync(dir, { recursive: true })
}

if (import.meta.main) {
  main()
}

export {
  androidEscape,
  androidLocaleDir,
  androidName,
  flattenObject,
  foldPlurals,
  iosLocale,
  placeholders,
  validateCatalogs,
}
