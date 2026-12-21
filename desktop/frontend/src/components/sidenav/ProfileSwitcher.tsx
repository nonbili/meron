import { useEffect, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import { Check, Cloud, Monitor, Settings2 } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { openProfile } from '../../lib/profileStorage'
import { showToast, ui$ } from '../../states/ui'
import { MenuItem } from '../menu/MenuItem'
import { FloatingContextMenu } from '../menu/FloatingContextMenu'
import { switchProfile } from '../dialog/ProfilesSettingsPanel'
import { loadProfiles, profiles$ } from '../../states/profiles'

const LOCAL = 'local'

/**
 * The open profile, a click from switching to another, as Android's drawer
 * title has it: shown once there is a server to switch to. Signing in and
 * out stay in Settings › Profiles. The setup screen, a profile with no
 * account, shows it too (`setup`): named, as it stands alone there, and
 * without the way to Settings, which that screen hasn't.
 */
export function ProfileSwitcher({
  className,
  dividerClassName,
  setup = false,
}: {
  className: string
  dividerClassName?: string
  setup?: boolean
}) {
  const { t } = useTranslation()
  // The profile this page is on, not the one chosen to open next.
  const open = openProfile()
  // Shared with Settings › Profiles: a server added or signed out of there
  // shows here at once.
  const list = useValue(profiles$)
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)

  const load = () => loadProfiles().catch(() => {})
  useEffect(() => {
    if (open !== null) void load()
  }, [open])

  if (open === null || !list || list.profiles.length === 0) return null
  const server = list.profiles.find((profile) => profile.id === open)
  const label = server ? server.label : t('profiles.local')
  const switchTo = (id: string) => {
    setMenu(null)
    // Go may refuse (servers.json not written): said, as Settings says it.
    if (id !== open)
      void switchProfile(id).catch((err) => showToast(err instanceof Error ? err.message : String(err), 'error'))
  }

  return (
    <>
      {dividerClassName && <div className={dividerClassName} />}
      <button
        type="button"
        className={className}
        title={`${label} — ${t('profiles.switch')}`}
        aria-label={`${label} — ${t('profiles.switch')}`}
        aria-haspopup="menu"
        aria-expanded={!!menu}
        onClick={(event) => {
          // A server may have signed this app out meanwhile.
          void load()
          const rect = event.currentTarget.getBoundingClientRect()
          setMenu({ x: rect.right + 8, y: rect.top })
        }}
      >
        {server ? <Cloud size={18} /> : <Monitor size={18} />}
        {setup && <span className="truncate">{label}</span>}
      </button>
      {menu && (
        <FloatingContextMenu
          x={menu.x}
          y={menu.y - 4}
          placement="up"
          onClose={() => setMenu(null)}
          overlay
          className="fixed z-50 max-h-[calc(100dvh-16px)] w-64 overflow-y-auto rounded-lg p-2"
        >
          <MenuItem
            icon={<Monitor size={13} className="text-secondary" />}
            label={t('profiles.local')}
            trailing={open === LOCAL ? <Check size={13} className="text-accent" /> : undefined}
            onClick={() => switchTo(LOCAL)}
          />
          {list.profiles.map((profile) => (
            <MenuItem
              key={profile.id}
              icon={<Cloud size={13} className="text-secondary" />}
              label={
                <span className="flex min-w-0 flex-col gap-0.5">
                  <span className="truncate">{profile.label}</span>
                  <span className="truncate text-[0.625rem] text-secondary">
                    {profile.signed_out
                      ? t('profiles.signedOutLabel')
                      : t('profiles.signedInAs', { name: profile.signed_in_as })}
                  </span>
                </span>
              }
              // Two lines: the row grows past the menu's one-line h-8.
              className="h-auto! py-1.5"
              // Signed in to again in Settings › Profiles.
              disabled={profile.signed_out}
              trailing={profile.id === open ? <Check size={13} className="text-accent" /> : undefined}
              onClick={() => switchTo(profile.id)}
            />
          ))}
          {!setup && (
            <>
              <div className="my-1 h-px bg-border" />
              <MenuItem
                icon={<Settings2 size={13} className="text-secondary" />}
                label={t('profiles.title')}
                onClick={() => {
                  setMenu(null)
                  ui$.accountSettingsId.set('profiles')
                  ui$.settingsOpen.set(true)
                }}
              />
            </>
          )}
        </FloatingContextMenu>
      )}
    </>
  )
}
