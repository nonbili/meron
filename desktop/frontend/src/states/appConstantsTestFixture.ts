import constants from '../../../../meron-core/src/app/constants.json'
import { appConstants$ } from './appConstants'

/** Fill in the constants from the core's own file, as if it had answered
 *  `app.constants`, for tests that render without a core. */
export function seedAppConstants() {
  appConstants$.set(constants)
}
