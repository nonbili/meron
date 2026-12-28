import type { ReactNode } from 'react'
import type { SetupMode } from '../../states/ui'
import { useTranslation } from '../../lib/i18n'
import { useValue } from '@legendapp/state/react'
import { chats$ } from '../../states/chats'
import { serviceName } from '../chats/labels'
import { ServiceIcon } from '../chats/ServiceIcon'
import type { ProviderDef } from './providerIcons'

// Above the form in a narrow dialog.
const RAIL =
  'w-44 shrink-0 border-r border-border/70 p-3 flex flex-col gap-1 bg-raised overflow-y-auto @max-[30rem]:w-full @max-[30rem]:border-r-0 @max-[30rem]:border-b'

// The mail tab's provider picker: a vertical rail (mirrors the Settings
// dialog nav). Selecting one swaps the form shown in the panel to its right, so
// "pick a type -> fill in details" reads as one flow.
export function AccountProviderRail({
  providers,
  mode,
  setMode,
}: {
  providers: ProviderDef[]
  mode: SetupMode
  setMode: (mode: SetupMode) => void
}) {
  const { t } = useTranslation()
  return (
    <nav className={RAIL}>
      {providers.map((p) => (
        <RailItem
          key={p.id}
          active={p.isActive(mode)}
          icon={p.icon(16)}
          label={p.label}
          description={t(p.descriptionKey, { defaultValue: p.defaultDescription })}
          onClick={() => setMode(p.mode)}
        />
      ))}
    </nav>
  )
}

/** The same for the chat tab. */
export function ChatServiceRail() {
  const services = useValue(chats$.services)
  const adding = useValue(chats$.adding)
  return (
    <nav className={RAIL}>
      {services.map((service) => (
        <RailItem
          key={service}
          active={adding === service}
          icon={<ServiceIcon service={service} />}
          label={serviceName(service)}
          onClick={() => chats$.adding.set(service)}
        />
      ))}
    </nav>
  )
}

function RailItem({
  active,
  icon,
  label,
  description,
  onClick,
}: {
  active: boolean
  icon: ReactNode
  label: string
  description?: string
  onClick: () => void
}) {
  return (
    <button
      onClick={onClick}
      aria-current={active ? 'true' : undefined}
      className={`flex items-center gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors cursor-pointer ${
        active ? 'bg-accent/10' : 'hover:bg-hover'
      }`}
    >
      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-border/50 bg-raised">
        {icon}
      </span>
      <span className="flex min-w-0 flex-col leading-tight">
        <span className={`truncate text-[0.75rem] font-bold ${active ? 'text-accent' : 'text-primary'}`}>{label}</span>
        {description && <span className="truncate text-[0.59375rem] font-medium text-secondary">{description}</span>}
      </span>
    </button>
  )
}
