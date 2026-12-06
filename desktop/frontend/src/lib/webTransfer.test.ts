import { afterEach, beforeEach, expect, it } from 'bun:test'
import { clientId } from '@wailsio/runtime'
import { downloadFile, forThisTab, pickFiles as pickFilesWith, type PickUi } from './webTransfer'

let confirmed = true
let confirmCalls = 0
const ui: PickUi = {
  confirmAction: () => {
    confirmCalls++
    return Promise.resolve(confirmed)
  },
  showToast: () => {},
}
const pickFiles = (request: Parameters<typeof pickFilesWith>[0]) => pickFilesWith(request, ui)

type Sent = { url: string; files: File[]; cancel: boolean }
let sent: Sent[] = []
const realFetch = globalThis.fetch
const realClick = HTMLInputElement.prototype.click
let choose: (input: HTMLInputElement) => void

beforeEach(() => {
  sent = []
  confirmed = true
  confirmCalls = 0
  ;(navigator as any).userActivation = { isActive: true }
  globalThis.fetch = (async (url: string, init: RequestInit) => {
    const form = init.body as FormData
    sent.push({ url, files: form.getAll('file') as File[], cancel: form.has('cancel') })
    return new Response(null, { status: 204 })
  }) as typeof fetch
  HTMLInputElement.prototype.click = function (this: HTMLInputElement) {
    choose(this)
  }
})

afterEach(() => {
  globalThis.fetch = realFetch
  HTMLInputElement.prototype.click = realClick
})

const request = { url: '/transfer/upload/t', title: 'Import', accept: '.ics', multiple: false }

it('uploads the chosen file', async () => {
  let accept = ''
  choose = (input) => {
    accept = input.accept
    Object.defineProperty(input, 'files', { value: [new File(['x'], 'a.ics')] })
    input.dispatchEvent(new Event('change'))
  }
  await pickFiles(request)
  expect(accept).toBe('.ics')
  expect(sent).toHaveLength(1)
  expect(sent[0].url).toBe('/transfer/upload/t')
  expect(sent[0].files.map((file) => file.name)).toEqual(['a.ics'])
  expect(confirmCalls).toBe(0)
})

it('tells the server when the chooser is cancelled', async () => {
  choose = (input) => input.dispatchEvent(new Event('cancel'))
  await pickFiles(request)
  expect(sent).toEqual([{ url: '/transfer/upload/t', files: [], cancel: true }])
})

it('asks for a click first when the last one no longer counts', async () => {
  ;(navigator as any).userActivation = { isActive: false }
  confirmed = false
  choose = () => {
    throw new Error('chooser shown without a click')
  }
  await pickFiles(request)
  expect(confirmCalls).toBe(1)
  expect(sent[0].cancel).toBe(true)
})

it('cancels the pick when the upload fails', async () => {
  let toasts = 0
  globalThis.fetch = (async (url: string, init: RequestInit) => {
    const form = init.body as FormData
    sent.push({ url, files: form.getAll('file') as File[], cancel: form.has('cancel') })
    if (!form.has('cancel')) throw new TypeError('network error')
    return new Response(null, { status: 204 })
  }) as typeof fetch
  choose = (input) => {
    Object.defineProperty(input, 'files', { value: [new File(['x'], 'a.ics')] })
    input.dispatchEvent(new Event('change'))
  }
  await pickFilesWith(request, { ...ui, showToast: () => void toasts++ })
  expect(sent.map((s) => s.cancel)).toEqual([false, true])
  expect(toasts).toBe(1)
})

it("takes only events for this tab's own commands", () => {
  expect(forThisTab({ client: clientId })).toBe(true)
  expect(forThisTab({ client: 'another-tab' })).toBe(false)
  expect(forThisTab({})).toBe(false)
})

it('downloads an offered file through a link', () => {
  const clicked: { href: string; download: string }[] = []
  const realAnchorClick = HTMLAnchorElement.prototype.click
  HTMLAnchorElement.prototype.click = function (this: HTMLAnchorElement) {
    clicked.push({ href: this.getAttribute('href') ?? '', download: this.download })
  }
  try {
    downloadFile({ url: '/transfer/download/t', name: 'backup.json' })
  } finally {
    HTMLAnchorElement.prototype.click = realAnchorClick
  }
  expect(clicked).toEqual([{ href: '/transfer/download/t', download: 'backup.json' }])
})
