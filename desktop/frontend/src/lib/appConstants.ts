import constants from '../../../../meron-core/src/app/constants.json'

/** A color offered as a one-click swatch, labeled by `colors.<id>`. */
export type ColorPreset = { id: string; hex: string }
/** A way to support development, labeled by `about.<id>`. */
export type DonateLink = { id: string; url: string }

/** The project's links and color presets, which the core keeps for every app
 *  (meron-core/src/app/constants.json). Bundled at build time, so they are
 *  there from the first render; mobile asks the core with `app.constants`. */
export const APP_CONSTANTS: { source_url: string; donate: DonateLink[]; colors: ColorPreset[] } = constants
