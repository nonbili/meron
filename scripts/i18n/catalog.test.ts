import { describe, expect, test } from 'bun:test'

import {
  androidEscape,
  androidLocaleDir,
  androidName,
  flattenObject,
  foldPlurals,
  iosLocale,
  placeholders,
  validateCatalogs,
} from './catalog'

describe('catalog normalization helpers', () => {
  test('flattens nested keys and converts i18next interpolation', () => {
    expect(
      flattenObject({
        buttons: { save: 'Save {{name}}' },
        common: { moreCount: '+{{count}} more' },
      }),
    ).toEqual({
      'buttons.save': 'Save {name}',
      'common.moreCount': '+{count} more',
    })
  })

  test('folds English plural suffixes into ICU messages', () => {
    expect(
      foldPlurals({
        'chat.fileItems_one': '{{count}} file',
        'chat.fileItems_other': '{{count}} files',
      }),
    ).toEqual({
      'chat.fileItems': '{count, plural, one {{{count}} file} other {{{count}} files}}',
    })
  })

  test('preserves richer Arabic plural categories', () => {
    expect(
      foldPlurals({
        'mail.threadCount_zero': 'لا رسائل',
        'mail.threadCount_one': 'رسالة واحدة',
        'mail.threadCount_two': 'رسالتان',
        'mail.threadCount_few': '{{count}} رسائل',
        'mail.threadCount_many': '{{count}} رسالة',
        'mail.threadCount_other': '{{count}} رسالة',
      }),
    ).toEqual({
      'mail.threadCount':
        '{count, plural, zero {لا رسائل} one {رسالة واحدة} two {رسالتان} few {{{count}} رسائل} many {{{count}} رسالة} other {{{count}} رسالة}}',
    })
  })

  test('does not fold incomplete plural groups', () => {
    expect(
      foldPlurals({
        'mail.threadCount_one': 'One thread',
      }),
    ).toEqual({
      'mail.threadCount_one': 'One thread',
    })
  })
})

describe('catalog validation helpers', () => {
  test('validates placeholder parity against English', () => {
    expect(() =>
      validateCatalogs({
        en: { 'welcome.message': 'Hello {name}' },
        ja: { 'welcome.message': 'こんにちは {name}' },
      }),
    ).not.toThrow()

    expect(() =>
      validateCatalogs({
        en: { 'welcome.message': 'Hello {name}' },
        ja: { 'welcome.message': 'こんにちは {user}' },
      }),
    ).toThrow(/placeholder mismatch/)
  })

  test('extracts named placeholders including plural count', () => {
    expect(
      placeholders('{count, plural, one {{count} file from {sender}} other {{count} files from {sender}}}'),
    ).toEqual(['count', 'sender'])
  })

  test('reads a one-word plural branch as text, not a placeholder', () => {
    expect(placeholders('{count, plural, one {day} other {days}}')).toEqual(['count'])
    expect(placeholders('{count, plural, one {{name}} other {{name}s}}')).toEqual(['count', 'name'])
  })

  test('rejects missing or unexpected count placeholders', () => {
    expect(() =>
      validateCatalogs({
        en: { 'rules.runLeft': 'Messages left: {count}.' },
        uk: { 'rules.runLeft': 'Залишилося опрацювати' },
      }),
    ).toThrow(/placeholder mismatch/)

    expect(() =>
      validateCatalogs({
        en: { 'settings.interval': 'Sync interval (minutes)' },
        uk: { 'settings.interval': '{count} хв' },
      }),
    ).toThrow(/placeholder mismatch/)
  })

  test('rejects a doubled percent sign', () => {
    expect(() => validateCatalogs({ en: { size: '%1$d%' }, hu: { size: '%1$d%%' } })).toThrow(/single %/)
  })
})

describe('platform mapping helpers', () => {
  test('maps special locale identifiers explicitly', () => {
    expect(androidLocaleDir('pt_BR')).toBe('values-pt-rBR')
    expect(androidLocaleDir('zh_Hans')).toBe('values-b+zh+Hans')
    expect(androidLocaleDir('zh_Hant')).toBe('values-b+zh+Hant')
    expect(iosLocale('pt_BR')).toBe('pt-BR')
    expect(iosLocale('zh_Hans')).toBe('zh-Hans')
    expect(iosLocale('zh_Hant')).toBe('zh-Hant')
  })

  test('maps Hungarian to the default Android and iOS locale identifiers', () => {
    expect(androidLocaleDir('hu')).toBe('values-hu')
    expect(iosLocale('hu')).toBe('hu')
  })

  test('escapes Android XML string values', () => {
    expect(androidName('buttons.cancel')).toBe('buttons_cancel')
    expect(androidEscape("@Don't use <x> or 50%")).toBe("\\@Don\\'t use &lt;x&gt; or 50%%")
    expect(androidEscape('Version %1$s · Package %2$s')).toBe('Version %1$s · Package %2$s')
  })
})

describe('Russian catalog', () => {
  test('covers every English key and preserves named and positional placeholders', async () => {
    const en = (await import('../../locales/en.json')).default
    const ru = (await import('../../locales/ru.json')).default
    expect(() => validateCatalogs({ en, ru })).not.toThrow()
    for (const key of Object.keys(en) as (keyof typeof en)[]) {
      expect(ru[key].match(/%\d+\$[sd]/g) ?? []).toEqual(en[key].match(/%\d+\$[sd]/g) ?? [])
      if (en[key].includes(', plural,')) {
        for (const category of ['one', 'few', 'many', 'other']) {
          expect(ru[key]).toContain(`${category} {`)
        }
      }
    }
    expect(androidLocaleDir('ru')).toBe('values-ru')
    expect(iosLocale('ru')).toBe('ru')
  })
})

describe('Ukrainian catalog', () => {
  test('covers every English key and preserves named and positional placeholders', async () => {
    const en = (await import('../../locales/en.json')).default
    const uk = (await import('../../locales/uk.json')).default
    expect(() => validateCatalogs({ en, uk })).not.toThrow()
    for (const key of Object.keys(en) as (keyof typeof en)[]) {
      expect(uk[key].match(/%\d+\$[sd]/g) ?? []).toEqual(en[key].match(/%\d+\$[sd]/g) ?? [])
      if (en[key].includes(', plural,')) {
        for (const category of ['one', 'few', 'many', 'other']) {
          expect(uk[key]).toContain(`${category} {`)
        }
      }
    }
    expect(androidLocaleDir('uk')).toBe('values-uk')
    expect(iosLocale('uk')).toBe('uk')
  })
})

describe('Hungarian catalog', () => {
  test('covers every English key and preserves named and positional placeholders', async () => {
    const en = (await import('../../locales/en.json')).default
    const hu = (await import('../../locales/hu.json')).default
    expect(() => validateCatalogs({ en, hu })).not.toThrow()
    for (const key of Object.keys(en) as (keyof typeof en)[]) {
      expect(hu[key].match(/%\d+\$[sd]/g) ?? []).toEqual(en[key].match(/%\d+\$[sd]/g) ?? [])
      if (en[key].includes(', plural,')) {
        for (const category of ['one', 'other']) {
          expect(hu[key]).toContain(`${category} {`)
        }
      }
    }
  })
})

describe('Dutch and Indonesian catalogs', () => {
  test('covers every English key and preserves named and positional placeholders', async () => {
    const en = (await import('../../locales/en.json')).default
    const nl = (await import('../../locales/nl.json')).default
    const id = (await import('../../locales/id.json')).default
    expect(() => validateCatalogs({ en, nl, id })).not.toThrow()
    for (const key of Object.keys(en) as (keyof typeof en)[]) {
      expect(nl[key].match(/%\d+\$[sd]/g) ?? []).toEqual(en[key].match(/%\d+\$[sd]/g) ?? [])
      expect(id[key].match(/%\d+\$[sd]/g) ?? []).toEqual(en[key].match(/%\d+\$[sd]/g) ?? [])
    }
    expect(androidLocaleDir('nl')).toBe('values-nl')
    expect(iosLocale('nl')).toBe('nl')
    expect(androidLocaleDir('id')).toBe('values-id')
    expect(iosLocale('id')).toBe('id')
  })
})
