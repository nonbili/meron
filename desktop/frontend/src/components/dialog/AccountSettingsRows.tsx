import type { ReactNode } from 'react'
import { RotateCcw } from 'lucide-react'
import { InfoTip } from '../tooltip/InfoTip'
import { SelectInput, TextInput } from '../field/Field'

// iOS/chat-style switch, matching the look used across the settings UI.
export function Switch({
  checked,
  disabled,
  onChange,
  label,
}: {
  checked: boolean
  disabled?: boolean
  onChange: () => void
  label?: string
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={onChange}
      className={`relative inline-flex h-5.5 w-10 shrink-0 cursor-pointer items-center rounded-full border border-transparent transition-colors duration-200 ease-in-out focus-visible:outline-2 focus-visible:outline-accent/50 focus-visible:outline-offset-2 disabled:cursor-default disabled:opacity-50 ${
        checked ? 'bg-accent' : 'bg-active'
      }`}
    >
      {/* Slides by margin, not translate: WebKitGTK's accelerated transform
          transitions paint the start position for one frame as they finish. */}
      <span
        className={`pointer-events-none inline-block h-4.5 w-4.5 rounded-full bg-white shadow ring-0 transition-[margin] duration-200 ease-in-out ${
          checked ? 'ml-4.5' : 'ml-0.5'
        }`}
      />
    </button>
  )
}

// A settings section: compact heading + one card whose rows are separated by
// thin dividers. Rows inside should be SettingRow-based.
export function SettingsGroup({
  title,
  overflowVisible = false,
  titleOfRow = false,
  children,
}: {
  title: string
  /** For a group holding a popup that must reach past the card's edge. */
  overflowVisible?: boolean
  /** For a group with a row of the same title, which is the one to reveal. */
  titleOfRow?: boolean
  children: ReactNode
}) {
  return (
    <section data-setting-title={titleOfRow ? undefined : title}>
      <h3 className="mb-2 px-1 text-[0.75rem] font-semibold text-secondary">{title}</h3>
      <div
        className={`rounded-2xl bg-raised/80 border border-border/60 divide-rows-border/40 shadow-sm shadow-black/[0.03] dark:shadow-black/30 ${
          overflowVisible ? '' : 'overflow-hidden'
        }`}
      >
        {children}
      </div>
    </section>
  )
}

// One flat row inside a SettingsGroup card: title (+ optional info tooltip) on
// the left, the control on the right. No inline hint text.
export function SettingRow({
  title,
  hint,
  control,
}: {
  icon?: ReactNode
  title: string
  hint?: string
  control: ReactNode
}) {
  return (
    <div data-setting-title={title} className="flex min-h-11 items-center justify-between gap-4 px-3.5 py-2">
      <div className="flex min-w-0 items-center gap-2.5">
        <span className="truncate text-xs font-normal text-primary">{title}</span>
        <InfoTip hint={hint} />
      </div>
      <div data-setting-control="" className="flex shrink-0 items-center">
        {control}
      </div>
    </div>
  )
}

export function ToggleRow({
  icon,
  title,
  hint,
  checked,
  disabled,
  onChange,
}: {
  icon?: ReactNode
  title: string
  hint?: string
  checked: boolean
  disabled?: boolean
  onChange: () => void
}) {
  // The row's title is the switch's only visible label, so it names the control
  // for assistive tech too.
  return (
    <SettingRow
      icon={icon}
      title={title}
      hint={hint}
      control={<Switch disabled={disabled} checked={checked} onChange={onChange} label={title} />}
    />
  )
}

/** One of a few options, side by side. `fill` spreads them over the width. */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  disabled,
  fill = false,
  label,
}: {
  value: T
  options: { value: T; label: string; icon?: ReactNode; title?: string }[]
  onChange: (value: T) => void
  disabled?: boolean
  fill?: boolean
  label?: string
}) {
  return (
    <div role="group" aria-label={label} className="flex items-center gap-0.5 rounded-lg bg-active/70 p-0.5">
      {options.map((opt) => (
        <button
          key={opt.value}
          type="button"
          title={opt.title}
          aria-pressed={value === opt.value}
          disabled={disabled}
          onClick={() => onChange(opt.value)}
          className={`rounded-md px-2.5 py-1 text-xs font-semibold transition-colors cursor-pointer focus-visible:outline-2 focus-visible:outline-accent/50 disabled:cursor-default disabled:opacity-50 ${
            fill ? 'flex min-w-0 flex-1 items-center justify-center gap-1.5 py-1.5' : ''
          } ${
            value === opt.value
              ? 'bg-chats text-accent shadow-sm dark:shadow-black/10'
              : 'text-secondary hover:text-primary'
          }`}
        >
          {opt.icon}
          {opt.label}
        </button>
      ))}
    </div>
  )
}

export function SegmentedRow<T extends string>({
  icon,
  title,
  hint,
  value,
  options,
  onChange,
  disabled,
}: {
  icon?: ReactNode
  title: string
  hint?: string
  value: T
  options: { value: T; label: string }[]
  onChange: (value: T) => void
  disabled?: boolean
}) {
  return (
    <SettingRow
      icon={icon}
      title={title}
      hint={hint}
      control={<Segmented label={title} value={value} options={options} onChange={onChange} disabled={disabled} />}
    />
  )
}

export function NumberRow({
  icon,
  title,
  hint,
  value,
  min,
  max,
  step,
  suffix,
  onChange,
  onBlur,
  reset,
  invalid = false,
  note,
}: {
  icon?: ReactNode
  title: string
  hint?: string
  value: string
  min: number
  max: number
  step: number
  suffix: string
  onChange: (value: string) => void
  /** Fires when editing ends, for rows that hold a half-typed value while focused. */
  onBlur?: () => void
  /** Optional one-click way back to the default, shown only while off it. */
  reset?: { title: string; onReset: () => void }
  /**
   * Flags the field and shows `note` beside it — for a value the row won't keep
   * as typed, so the correction the row makes on blur isn't a silent one.
   */
  invalid?: boolean
  note?: string
}) {
  return (
    <SettingRow
      icon={icon}
      title={title}
      hint={hint}
      control={
        <div className="flex items-center gap-2">
          {note && (
            <span className={`text-[0.65625rem] font-semibold ${invalid ? 'text-rose-500' : 'text-secondary'}`}>
              {note}
            </span>
          )}
          {reset && (
            <button
              type="button"
              onClick={reset.onReset}
              title={reset.title}
              aria-label={reset.title}
              className="flex h-6 w-6 items-center justify-center rounded-lg text-secondary hover:bg-active hover:text-primary cursor-pointer transition-colors"
            >
              <RotateCcw size={13} />
            </button>
          )}
          <label className="flex items-center gap-1.5">
            <TextInput
              type="number"
              min={min}
              max={max}
              step={step}
              value={value}
              onChange={(event) => onChange(event.target.value)}
              onBlur={onBlur}
              invalid={invalid}
              aria-invalid={invalid}
              className="w-20 font-semibold"
            />
            <span className="text-[0.65625rem] font-bold text-secondary">{suffix}</span>
          </label>
        </div>
      }
    />
  )
}

export function TextRow({
  icon,
  title,
  hint,
  value,
  placeholder,
  type = 'text',
  onChange,
}: {
  icon?: ReactNode
  title: string
  hint?: string
  value: string
  placeholder?: string
  type?: 'text' | 'password'
  onChange: (value: string) => void
}) {
  return (
    <SettingRow
      icon={icon}
      title={title}
      hint={hint}
      control={
        <TextInput
          type={type}
          value={value}
          placeholder={placeholder}
          onChange={(event) => onChange(event.target.value)}
          className="w-44 font-semibold"
        />
      }
    />
  )
}

export function SelectRow({
  icon,
  title,
  hint,
  value,
  options,
  onChange,
}: {
  icon?: ReactNode
  title: string
  hint?: string
  value: string
  options: { value: string; label: string }[]
  onChange: (value: string) => void
}) {
  return (
    <SettingRow
      icon={icon}
      title={title}
      hint={hint}
      control={
        <SelectInput
          value={value}
          onChange={(event) => onChange(event.target.value)}
          className="w-44 rounded-xl py-1.5 pl-3 font-semibold"
        >
          {options.map((opt) => (
            <option key={opt.value} value={opt.value} className="bg-chats text-primary">
              {opt.label}
            </option>
          ))}
        </SelectInput>
      }
    />
  )
}
