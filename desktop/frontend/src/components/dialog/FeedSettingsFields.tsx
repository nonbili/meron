import { useState, type ReactNode } from 'react'
import { ChevronRight } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { clsx } from '../../lib/utils'
import type { FeedSettings } from '../../states/feeds'
import { SelectInput, TextInput } from '../field/Field'
import { InfoTip } from '../tooltip/InfoTip'
import { SettingsGroup, Switch } from './AccountSettingsRows'

export const defaultFeedSettings: FeedSettings = {
  title_allowlist: '',
  title_blocklist: '',
  fetch_full_article: false,
  retention_limit: null,
}

const labelClass = 'text-[0.6875rem] font-semibold text-secondary px-1'
const hintClass = 'text-[0.65625rem] text-secondary px-1 leading-relaxed font-medium'

// A feed's title filters, offline copies and retention, laid out like the rest
// of the feed dialogs. Adding a feed tucks them behind a disclosure (most feeds
// never need them); editing one shows them open.
export function FeedSettingsFields({
  settings,
  onChange,
  disabled,
  collapsible = false,
  inputClassName,
  labelClassName,
  accountRetention = 0,
}: {
  settings: FeedSettings
  onChange: (settings: FeedSettings) => void
  disabled?: boolean
  collapsible?: boolean
  /** The account dialog's own field skin, so the filters match its other fields. */
  inputClassName?: string
  labelClassName?: string
  /** The account's limit, which the feed follows unless it sets its own. */
  accountRetention?: number
}) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(!collapsible)
  const limit = settings.retention_limit
  const retentionMode = limit === null ? 'default' : limit === 0 ? 'all' : 'custom'
  // The number as typed: blank or 0 is no limit of its own, so it never
  // replaces the last one (0 would mean "keep all"), and leaving the field
  // puts that back.
  const [customText, setCustomText] = useState(limit ? String(limit) : '')

  return (
    <div className="flex flex-col gap-5">
      {collapsible && (
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen((value) => !value)}
          className="flex items-center gap-1 self-start px-1 text-[0.6875rem] font-semibold text-secondary hover:text-primary transition-colors cursor-pointer"
        >
          <ChevronRight size={12} className={`transition-transform ${open ? 'rotate-90' : ''}`} />
          {t('feeds.settings.title')}
        </button>
      )}

      {open && (
        <fieldset className="flex flex-col gap-5 min-w-0" disabled={disabled}>
          {/* Title filters */}
          <div className="flex flex-col gap-2">
            <label
              className={labelClassName ? clsx(labelClassName, 'px-1') : labelClass}
              htmlFor="feed-title-allowlist"
            >
              {t('feeds.settings.allowlist')}
            </label>
            <FilterInput
              id="feed-title-allowlist"
              className={inputClassName}
              value={settings.title_allowlist}
              onChange={(value) => onChange({ ...settings, title_allowlist: value })}
            />
            <label
              className={clsx(labelClassName ? clsx(labelClassName, 'px-1') : labelClass, 'mt-1')}
              htmlFor="feed-title-blocklist"
            >
              {t('feeds.settings.blocklist')}
            </label>
            <FilterInput
              id="feed-title-blocklist"
              className={inputClassName}
              value={settings.title_blocklist}
              onChange={(value) => onChange({ ...settings, title_blocklist: value })}
            />
            <p className={hintClass}>{t('feeds.settings.filterHint')}</p>
          </div>

          {/* Offline copies and retention */}
          <SettingsGroup title={t('feeds.settings.articles')}>
            <Row
              title={t('feeds.settings.offline')}
              control={
                <Switch
                  checked={settings.fetch_full_article}
                  disabled={disabled}
                  label={t('feeds.settings.offline')}
                  onChange={() => onChange({ ...settings, fetch_full_article: !settings.fetch_full_article })}
                />
              }
            />
            <Row
              title={t('feeds.settings.retention')}
              hint={t('feeds.settings.retentionHint')}
              control={
                <div className="flex items-center gap-2">
                  <SelectInput
                    aria-label={t('feeds.settings.retention')}
                    value={retentionMode}
                    onChange={(event) => {
                      const mode = event.target.value
                      const next = mode === 'default' ? null : mode === 'all' ? 0 : limit || accountRetention || 100
                      if (next) setCustomText(String(next))
                      onChange({ ...settings, retention_limit: next })
                    }}
                    className="font-semibold"
                  >
                    <option value="default">
                      {t('feeds.settings.retentionDefault', {
                        value: accountRetention ? String(accountRetention) : t('feeds.settings.all'),
                      })}
                    </option>
                    <option value="all">{t('feeds.settings.all')}</option>
                    <option value="custom">{t('feeds.settings.retentionCustom')}</option>
                  </SelectInput>
                  {retentionMode === 'custom' && (
                    <TextInput
                      inputMode="numeric"
                      aria-label={t('feeds.settings.retentionCustom')}
                      className="w-16 text-right font-semibold"
                      value={customText}
                      onChange={(event) => {
                        const value = event.target.value
                        if (!/^\d*$/.test(value) || Number(value) > 4294967295) return
                        setCustomText(value)
                        if (Number(value) > 0) onChange({ ...settings, retention_limit: Number(value) })
                      }}
                      onBlur={() => setCustomText(String(limit))}
                    />
                  )}
                </div>
              }
            />
          </SettingsGroup>
        </fieldset>
      )}
    </div>
  )
}

// SettingRow, but the title wraps: these labels run long in some languages and
// the dialog is narrower than the settings panel.
function Row({ title, hint, control }: { title: string; hint?: string; control: ReactNode }) {
  return (
    <div className="flex min-h-11 items-center justify-between gap-4 px-3.5 py-2">
      <div className="flex min-w-0 items-center gap-2.5">
        <span className="text-xs font-normal text-primary leading-snug">{title}</span>
        <InfoTip hint={hint} />
      </div>
      <div className="flex shrink-0 items-center">{control}</div>
    </div>
  )
}

// The dialog's own large field, or the account dialog's skin when it passes one
// (classes don't merge, so an override replaces the default outright).
function FilterInput({
  id,
  className,
  value,
  onChange,
}: {
  id: string
  className?: string
  value: string
  onChange: (value: string) => void
}) {
  if (className) {
    return <input id={id} className={className} value={value} onChange={(event) => onChange(event.target.value)} />
  }
  return (
    <TextInput
      id={id}
      fieldSize="lg"
      surface="hover"
      value={value}
      onChange={(event) => onChange(event.target.value)}
    />
  )
}
