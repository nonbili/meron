import { forgetPersistedTabs } from '../states/messageTabs'
import { savedDraftTabs, saveOpenDrafts } from '../states/openDrafts'
import { forgetRecentReactions } from '../states/reactions'
import { forgetRecentThreadTransfers } from '../states/recentThreadTransfers'
import { servedByGateway } from './gateway'

// Signing out of the web version (web_sign_in.go). The server ends the
// session; before that, every Meron tab of the browser saves what is being
// written in it, and once signed out no mail is left in the browser's storage.

type Message =
  // From the tab signing out: save your drafts, and then: go to the sign-in
  // page, or carry on after all.
  | { type: 'save' }
  | { type: 'hold' } // Still signing out: stay frozen.
  | { type: 'leave' }
  | { type: 'stay' }
  // From the others: one that is saving, and how that went, with the compose
  // tabs whose message is in Drafts.
  | { type: 'saving'; tab: string }
  | { type: 'saved'; tab: string; ok: boolean; drafts: string[] }

// A tab the browser has put to sleep doesn't answer, so it isn't waited for.
const ANSWER_MS = 500
const SAVE_MS = 15_000
// For the server to answer whether the session has ended.
const ANSWER_WAIT_MS = 10_000
// For the gateway page's notifications to be forgotten.
const FORGET_MS = 3_000

const thisTab = Math.random().toString(36).slice(2)
let channel: BroadcastChannel | null = null
let onAnswer: ((message: Message) => void) | null = null
let left = false

const post = (message: Message) => channel?.postMessage(message)

// Nothing can be typed from the moment the drafts are saved until the page is
// left, or it would be lost.
let thaw: ReturnType<typeof setTimeout> | undefined
function freeze(frozen: boolean, byAnotherTab = false) {
  clearTimeout(thaw)
  document.body.inert = frozen
  // The tab signing out may be gone by then.
  if (frozen && byAnotherTab) thaw = setTimeout(() => freeze(false), 2 * (ANSWER_MS + SAVE_MS))
}

/** Saves this tab's drafts; false when that fails or takes too long. */
function saveInTime(savedElsewhere?: Set<string>): Promise<boolean> {
  return Promise.race([
    saveOpenDrafts(savedElsewhere).catch(() => false),
    new Promise<boolean>((resolve) => setTimeout(() => resolve(false), SAVE_MS)),
  ])
}

function saveOtherTabs(): Promise<{ ok: boolean; drafts: Set<string> }> {
  const drafts = new Set<string>()
  if (!channel) return Promise.resolve({ ok: true, drafts })
  return new Promise((resolve) => {
    const saving = new Set<string>()
    let ok = true
    let answered = false
    const finish = (result: boolean) => {
      onAnswer = null
      clearTimeout(timer)
      resolve({ ok: result, drafts })
    }
    const timer = setTimeout(() => finish(false), ANSWER_MS + SAVE_MS)
    const check = () => answered && saving.size === 0 && finish(ok)
    onAnswer = (message) => {
      if (message.type === 'saving') saving.add(message.tab)
      if (message.type === 'saved') {
        saving.delete(message.tab)
        ok &&= message.ok
        for (const id of message.drafts) drafts.add(id)
        check()
      }
    }
    setTimeout(() => {
      answered = true
      check()
    }, ANSWER_MS)
    post({ type: 'save' })
  })
}

function forgetMail() {
  left = true
  forgetPersistedTabs()
  forgetRecentReactions()
  forgetRecentThreadTransfers()
}

export function installWebSignOut() {
  channel = new BroadcastChannel('meron-sign-out')
  channel.onmessage = async ({ data }: MessageEvent<Message>) => {
    if (data.type === 'save') {
      post({ type: 'saving', tab: thisTab })
      freeze(true, true)
      const ok = await saveInTime()
      post({ type: 'saved', tab: thisTab, ok, drafts: savedDraftTabs() })
    } else if (data.type === 'hold') {
      freeze(true, true)
    } else if (data.type === 'stay') {
      freeze(false)
    } else if (data.type === 'leave') {
      forgetMail()
      window.location.assign('/sign-in')
    } else onAnswer?.(data)
  }
  // The Back button can bring the page back as it was, mail and all, without
  // asking the server.
  window.addEventListener('pageshow', async (event) => {
    if (!event.persisted) return
    // Another tab may have signed out while this page was away, so nothing
    // shows until the server says otherwise.
    const { style } = document.documentElement
    style.visibility = 'hidden'
    if (!left && (await sessionStatus()) === 200) style.visibility = ''
    else window.location.reload()
  })
}

/** How the server answers for the app: 200 signed in, 401 signed out, 0 when it
 *  can't be reached. */
async function sessionStatus(): Promise<number> {
  try {
    const signal = AbortSignal.timeout(ANSWER_WAIT_MS)
    return (await fetch('/', { method: 'HEAD', cache: 'no-store', signal })).status
  } catch {
    return 0
  }
}

async function endSession(): Promise<boolean> {
  try {
    const signal = AbortSignal.timeout(ANSWER_WAIT_MS)
    const answer = await fetch('/sign-out', { method: 'POST', signal })
    // It sends the way to the sign-in page, which the fetch follows.
    if (answer.ok && answer.redirected) return true
  } catch {
    // The answer may be all that got lost.
  }
  return (await sessionStatus()) === 401
}

/**
 * Signs this browser out: saves the drafts open in all of its tabs, which
 * can't be typed in meanwhile, ends the session, clears the mail kept in the
 * browser and takes every tab to the sign-in page. `confirmLoss` is asked when
 * some drafts couldn't be saved. Without a yes, or when the server can't be
 * reached ('failed'), the tabs carry on as they were.
 */
export async function signOutEverywhere(confirmLoss: () => Promise<boolean>): Promise<'left' | 'stayed' | 'failed'> {
  const holding = setInterval(() => post({ type: 'hold' }), SAVE_MS)
  const carryOn = () => {
    freeze(false)
    post({ type: 'stay' })
  }
  try {
    freeze(true)
    // The others first, so a draft open in several tabs is saved by one.
    const others = await saveOtherTabs()
    const saved = (await saveInTime(others.drafts)) && others.ok
    if (!saved) {
      // This tab has the question to answer.
      freeze(false)
      if (!(await confirmLoss())) {
        carryOn()
        return 'stayed'
      }
      freeze(true)
    }
    if (!(await endSession())) {
      carryOn()
      return 'failed'
    }
    // Best done, and not waited on for long: a worker that never starts
    // mustn't keep the mail on screen.
    if (servedByGateway()) {
      const forgetting = import('./gatewayNotifications').then((m) => m.forgetGatewayNotifications())
      await Promise.race([forgetting.catch(() => {}), new Promise((resolve) => setTimeout(resolve, FORGET_MS))])
    }
    forgetMail()
    post({ type: 'leave' })
    window.location.assign('/sign-in')
    return 'left'
  } finally {
    clearInterval(holding)
  }
}
