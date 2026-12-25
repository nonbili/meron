import { afterEach, beforeEach, expect, it } from 'bun:test'
import { clientId } from '@wailsio/runtime'
import {
  browserNotificationsSupported,
  closeWebNotification,
  showWebNotification,
  type WebNotification,
} from './webNotifications'

class FakeNotification {
  static permission = 'granted'
  static all: FakeNotification[] = []
  onclick: (() => void) | null = null
  onclose: (() => void) | null = null
  closed = false
  constructor(
    public title: string,
    public options: NotificationOptions,
  ) {
    FakeNotification.all.push(this)
  }
  close() {
    this.closed = true
    this.onclose?.()
  }
}

const realNotification = (globalThis as any).Notification
const realSecure = window.isSecureContext
let opened: string[] = []
const open = (threadId: string) => opened.push(threadId)
const notice = (more: Partial<WebNotification> = {}): WebNotification => ({
  client: clientId,
  tag: 'web-1',
  title: 'Ada',
  body: 'Hello',
  account: 'acc',
  threadId: 'thread-1',
  ...more,
})

beforeEach(() => {
  FakeNotification.all = []
  FakeNotification.permission = 'granted'
  opened = []
  localStorage.clear()
  ;(globalThis as any).Notification = FakeNotification
  Object.defineProperty(window, 'isSecureContext', { value: true, configurable: true })
})

afterEach(() => {
  ;(globalThis as any).Notification = realNotification
  Object.defineProperty(window, 'isSecureContext', { value: realSecure, configurable: true })
})

it('shows a notification meant for this tab and opens its conversation on click', () => {
  showWebNotification(notice(), open)
  const [shown] = FakeNotification.all
  expect(shown.title).toBe('Ada')
  expect(shown.options.body).toBe('Hello')
  shown.onclick?.()
  expect(opened).toEqual(['thread-1'])
  expect(shown.closed).toBe(true)
})

it('leaves notifications for other tabs, and any the browser does not allow', () => {
  showWebNotification(notice({ client: 'another-tab' }), open)
  FakeNotification.permission = 'denied'
  showWebNotification(notice(), open)
  expect(FakeNotification.all).toEqual([])
})

it('only brings Meron to the front for the click of a reminder of no mail', () => {
  showWebNotification(notice({ account: '__meron_reminder__', threadId: 'calendar' }), open)
  FakeNotification.all[0].onclick?.()
  expect(opened).toEqual([])
  // One of a task made from mail opens it.
  showWebNotification(notice({ account: '__meron_reminder__', threadId: 'ada#INBOX#t.cm9vdA' }), open)
  FakeNotification.all[1].onclick?.()
  expect(opened).toEqual(['ada#INBOX#t.cm9vdA'])
})

it('closes a notification once its mail is read', () => {
  showWebNotification(notice({ tag: 'web-7' }), open)
  closeWebNotification('web-7')
  expect(FakeNotification.all[0].closed).toBe(true)
  closeWebNotification('web-7')
})

it('gives up on a browser that refuses to construct notifications', () => {
  ;(globalThis as any).Notification = class extends FakeNotification {
    constructor(title: string, options: NotificationOptions) {
      super(title, options)
      throw new TypeError('Illegal constructor')
    }
  }
  expect(browserNotificationsSupported()).toBe(true)
  expect(() => showWebNotification(notice(), open)).not.toThrow()
  expect(browserNotificationsSupported()).toBe(false)
})
