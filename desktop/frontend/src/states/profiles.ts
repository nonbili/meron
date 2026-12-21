import { observable } from '@legendapp/state'
import { invoke } from '../lib/bridge'

// The desktop app's profiles (profile_commands.go), one list for Settings ›
// Profiles and the side navigation's switcher: a change in one shows in the
// other without the page loading again.

export type ProfileEntry = {
  id: string
  url: string
  signed_in_as: string
  name: string
  server_name: string
  label: string
  signed_out: boolean
}

export type ProfileList = { active: string; profiles: ProfileEntry[] }

/** Null until loaded. */
export const profiles$ = observable<ProfileList | null>(null)

/** Loads the list again, as Go keeps it. */
export async function loadProfiles() {
  const list = await invoke<ProfileList>('profile.list')
  profiles$.set(list)
  return list
}
