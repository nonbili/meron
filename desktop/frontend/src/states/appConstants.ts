import { observable } from '@legendapp/state'
import { useValue } from '@legendapp/state/react'
import { useEffect } from 'react'
import { invoke } from '../lib/bridge'

/** A color offered as a one-click swatch, labeled by `colors.<id>`. */
export type ColorPreset = { id: string; hex: string }
/** A way to support development, labeled by `about.<id>`. */
export type DonateLink = { id: string; url: string }

/** The project's links and color presets, which the core keeps for every app
 *  (meron-core/src/app/constants.json). */
export type AppConstants = { source_url: string; donate: DonateLink[]; colors: ColorPreset[] }

export const appConstants$ = observable<AppConstants>({ source_url: '', donate: [], colors: [] })

let loading: Promise<void> | null = null

/** Ask the core for the constants once; a failed ask is tried again next time. */
export function loadAppConstants(): Promise<void> {
  if (appConstants$.source_url.peek()) return Promise.resolve()
  loading ??= invoke<AppConstants>('app.constants')
    .then((constants) => appConstants$.set(constants))
    .catch(() => {
      loading = null
    })
  return loading
}

/** The constants, loaded on first use. Empty until the core has answered. */
export function useAppConstants(): AppConstants {
  useEffect(() => void loadAppConstants(), [])
  return useValue(appConstants$)
}
