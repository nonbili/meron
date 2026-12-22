import { beforeEach, expect, it } from 'bun:test'
import { webSignIn$ } from '../states/webSignIn'
import { mailboxSignIn } from './gatewayMailboxSignIn'

const calls: [string, unknown][] = []
let refusal = ''
let begins = 0
const added = { ok: true, account: { id: 'mail-1', email: 'ada@example.com' } }

const answers = () =>
  mailboxSignIn(async (command, payload) => {
    calls.push([command, payload])
    if (command.endsWith('Begin')) return { url: 'https://provider.example.com/', state: `s${++begins}` }
    if (command === 'oauth.completeRedirect') {
      if (refusal) throw new Error(refusal)
      return added
    }
    return { ok: true }
  })

beforeEach(() => {
  calls.length = 0
  refusal = ''
  begins = 0
  webSignIn$.set(null)
})

it('asks for the address, and hears of the mailbox once the gateway has added it', async () => {
  const signIn = answers()
  expect(await signIn['oauth.gmailBegin']({})).toEqual({
    url: 'https://provider.example.com/',
    state: 's1',
    needs_external_browser: true,
  })
  expect(webSignIn$.peek()).toEqual({ url: 'https://provider.example.com/', state: 's1', provider: 'gmail' })
  expect(signIn['oauth.gmailPollProfile']({ state: 's1' })).toEqual({ exchanged: false })

  // A refused address leaves the sign-in waiting for another.
  refusal = 'Paste the whole address'
  const refused = Promise.resolve(signIn['oauth.completeRedirect']({ url: 'x' }))
  await expect(refused).rejects.toThrow('Paste the whole address')
  expect(signIn['oauth.gmailPollProfile']({ state: 's1' })).toEqual({ exchanged: false })

  refusal = ''
  await signIn['oauth.completeRedirect']({ url: 'http://127.0.0.1:20000/?state=s1&code=c' })
  expect(signIn['oauth.gmailPollProfile']({ state: 's1' })).toEqual({ exchanged: true, added })
})

it('names the mailbox to reconnect as the gateway takes it', async () => {
  await answers()['oauth.outlookBegin']({ reconnect_id: 'mail-1' })
  expect(calls).toEqual([['oauth.outlookBegin', { id: 'mail-1' }]])
})

it('ends a cancelled sign-in, here and on the gateway', async () => {
  const signIn = answers()
  await signIn['oauth.gmailBegin']({})
  await signIn['oauth.cancelRedirect']({ state: 's1' })
  expect(webSignIn$.peek()).toBeNull()
  expect(calls.at(-1)).toEqual(['oauth.cancelRedirect', { state: 's1' }])
  expect(signIn['oauth.gmailPollProfile']({ state: 's1' })).toEqual({
    exchanged: false,
    error: 'Sign-in was canceled',
  })
})

it("tells an earlier sign-in's poll that a newer one took its place", async () => {
  const signIn = answers()
  await signIn['oauth.gmailBegin']({})
  await signIn['oauth.gmailBegin']({})
  expect(signIn['oauth.gmailPollProfile']({ state: 's1' })).toEqual({
    exchanged: false,
    error: "A newer sign-in took this one's place.",
  })
  // Cancelling it leaves the newer one's dialog open.
  await signIn['oauth.cancelRedirect']({ state: 's1' })
  expect(webSignIn$.peek()?.state).toBe('s2')
})
