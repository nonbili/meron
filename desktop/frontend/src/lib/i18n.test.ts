import { afterEach, describe, expect, it } from 'bun:test'
import russian from '../generated/locales/ru.json'
import i18n, { normalizeI18nLanguage, resolveI18nLanguageFromWebLocale, t } from './i18n'

describe('i18n', () => {
  afterEach(async () => {
    await i18n.changeLanguage('en')
  })

  it('resolves web locales to supported catalog ids', () => {
    expect(resolveI18nLanguageFromWebLocale('ru-RU')).toBe('ru')
    expect(resolveI18nLanguageFromWebLocale('ru_BY')).toBe('ru')
    expect(resolveI18nLanguageFromWebLocale('RU')).toBe('ru')
    expect(normalizeI18nLanguage('ru')).toBe('ru')
    expect(resolveI18nLanguageFromWebLocale('nl-NL')).toBe('nl')
    expect(resolveI18nLanguageFromWebLocale('uk-UA')).toBe('uk')
    expect(resolveI18nLanguageFromWebLocale('id-ID')).toBe('id')
    expect(resolveI18nLanguageFromWebLocale('pt-BR')).toBe('pt_BR')
    expect(resolveI18nLanguageFromWebLocale('zh-TW')).toBe('zh_Hant')
    expect(resolveI18nLanguageFromWebLocale('zh-Hans-CN')).toBe('zh_Hans')
  })

  it('formats ICU plurals from the generated catalog', async () => {
    await i18n.changeLanguage('en')
    expect(t('chat.showImages', { count: 1 })).toBe('Show image')
    expect(t('chat.showImages', { count: 3 })).toBe('Show 3 images')

    await i18n.changeLanguage('de')
    expect(t('chat.showImages', { count: 2 })).toBe('2 Bilder anzeigen')
  })

  it('switches to Russian and formats all Russian plural categories', async () => {
    await i18n.changeLanguage('ru')
    expect(i18n.language).toBe('ru')
    expect(t('buttons.cancel')).toBe('Отмена')
    expect(t('about.version', { version: '1.2.3' })).toBe('Версия 1.2.3')
    for (const [count, ending] of [
      [0, 'писем'],
      [1, 'письмо'],
      [2, 'письма'],
      [4, 'письма'],
      [5, 'писем'],
      [11, 'писем'],
      [12, 'писем'],
      [14, 'писем'],
      [21, 'письмо'],
      [22, 'письма'],
      [25, 'писем'],
      [101, 'письмо'],
      [111, 'писем'],
      [1.5, 'письма'],
    ] as const) {
      expect(t('chat.messagesCount', { count })).toBe(`${count} ${ending}`)
    }
    expect(t('mobile.refresh.failed', { failed: 22 })).toBe('Не удалось обновить 22 аккаунта')
    expect(t('mobile.refresh.refreshedWithFailures', { refreshed: 21, failed: 2 })).toBe(
      'Обновлён 21 аккаунт, с ошибками: 2',
    )
    await i18n.changeLanguage('en')
    expect(t('buttons.cancel')).toBe('Cancel')
  })

  it('formats every Russian message with its required arguments', async () => {
    await i18n.changeLanguage('ru')
    for (const [key, message] of Object.entries(russian)) {
      const values: Record<string, string | number> = {}
      for (const match of message.matchAll(/\{([A-Za-z][A-Za-z0-9_]*)(?:\s*,\s*(number|plural))?\s*[,}]/g)) {
        values[match[1]] = match[2] ? 22 : 'пример'
      }
      // Inner {count} occurrences must retain the numeric plural argument.
      for (const match of message.matchAll(/\{([A-Za-z][A-Za-z0-9_]*)\s*,\s*(?:number|plural)/g)) {
        values[match[1]] = 22
      }
      expect(() => t(key, values)).not.toThrow()
      expect(t(key, values)).not.toContain('{')
    }
  })

  it('localizes scheduled sending and preserves its placeholders and platform-specific wording', async () => {
    await i18n.changeLanguage('es')
    expect(t('scheduled.sendLater')).toBe('Programar envío')
    expect(t('scheduled.tomorrowMorning')).toBe('Mañana por la mañana')
    expect(t('scheduled.sent', { to: 'test@example.com' })).toBe('Mensaje programado enviado a test@example.com')
    expect(t('scheduled.sendsAt', { time: '10:00' })).toBe('Se envía 10:00')
    expect(t('scheduled.noSubject')).toBe('¿Programar este mensaje sin asunto?')
    expect(t('scheduled.mobileNoSubject')).toBe('(Sin asunto)')
    expect(t('scheduled.androidTiming')).toContain('Android')
    expect(t('scheduled.timing')).not.toContain('Android')
  })

  it('shows the language asked for last, whichever loads first', async () => {
    await Promise.all([i18n.changeLanguage('it'), i18n.changeLanguage('en')])
    expect(i18n.language).toBe('en')
    await Promise.all([i18n.changeLanguage('sv'), i18n.changeLanguage('it')])
    expect(i18n.language).toBe('it')
  })

  it('uses defaultValue for compatibility when a key is missing', () => {
    expect(t('missing.key', { defaultValue: 'Fallback' })).toBe('Fallback')
  })
})
