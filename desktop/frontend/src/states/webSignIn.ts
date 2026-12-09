import { observable } from '@legendapp/state'

/** A sign-in in progress in the web version, whose dialog this tab shows
 *  (lib/webSignIn, oauth_web.go); null when there is none. */
export type WebSignIn = { url: string; state: string; provider: string }

export const webSignIn$ = observable<WebSignIn | null>(null)
