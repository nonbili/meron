// The service worker of the page meron-server serves (lib/gatewayNotifications.ts):
// it shows new-mail notifications and reminders, both those the gateway
// pushes while no page is open (with the setting on) and those an open page
// hears on its event stream, and opens the thread of the one clicked. The desktop app
// ships this file in its build too, and never registers it.

const CACHE = 'meron-sw'
// What the page last gave for notifications: its language's labels and the
// logo's address (gatewayNotifications.ts storeNotificationLabels). Signing
// out deletes it, and pushes aren't shown without it: one the push service
// still held for the user who left must not show to the next.
const LABELS = '/meron-sw/labels'
// The keys of the reminders shown last.
const REMINDED = '/meron-sw/reminded'

const fallbackLabels = {
  language: 'en',
  newMessage: 'New message',
  newMessageCount: '{count, plural, one {1 new message} other {{count} new messages}}',
  noSubject: '(No subject)',
  unknownSender: 'Unknown sender',
  calendar: 'Calendar',
  tasks: 'Tasks',
  icon: '',
}

self.addEventListener('install', () => self.skipWaiting())
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()))

self.addEventListener('push', (event) => {
  let message = null
  try {
    message = event.data ? event.data.json() : null
  } catch {
    return
  }
  const show = message && { 'mail.newMessages': showNewMail, 'reminder.due': showReminder }[message.event]
  if (show) event.waitUntil(show(message.detail, message.user || '', true))
})

self.addEventListener('message', (event) => {
  const data = event.data
  const show = data && { 'meron.newMessages': showNewMail, 'meron.reminder': showReminder }[data.type]
  if (show) event.waitUntil(show(data.detail, data.user || '', false))
})

self.addEventListener('notificationclick', (event) => {
  event.notification.close()
  const data = event.notification.data || {}
  event.waitUntil(openThread(data.threadId || '', data.user || ''))
})

// The page's labels, or null when none were given since the last sign-out.
async function storedLabels() {
  try {
    const cache = await caches.open(CACHE)
    const response = await cache.match(LABELS)
    if (response) return { ...fallbackLabels, ...(await response.json()) }
  } catch {
    // No cache storage.
  }
  return null
}

// user: whose mail it is. Shown only if it is the user a page last stored
// labels for: the push service may hold a push from before a sign-out, or
// another user signing in, and a page left open may be a user's since
// signed out. pushed: from the push service, which needs stored labels; a
// page open now that can't store them still has its own shown.
async function showNewMail(detail, user, pushed) {
  if (!detail || typeof detail !== 'object' || detail.muted) return
  const stored = await storedLabels()
  if (stored ? stored.user !== user : pushed) return
  const l = stored ?? fallbackLabels
  const text = (value) => (typeof value === 'string' ? value : '')
  const count = typeof detail.count === 'number' && detail.count > 0 ? detail.count : 1
  const account = text(detail.account)
  let accountName = text(detail.accountName) || account
  // Mail outside the inbox names where it landed, as the desktop app does.
  if (text(detail.folderName)) accountName = `${accountName} / ${text(detail.folderName)}`
  const from = text(detail.from)
  const subject = text(detail.subject)
  const preview = text(detail.preview)
  const code = count === 1 ? text(detail.code) : ''

  let title
  let body = ''
  if (count === 1) {
    title = from || accountName || l.newMessage
    body = subject || l.noSubject
    if (preview) body = `${body} — ${preview}`
    if (code) body = `${code} · ${body}`
    if (accountName && title !== accountName) title = `${title} - ${accountName}`
  } else {
    title = plural(l.newMessageCount, count, l.language)
    if (accountName) title = `${title} - ${accountName}`
    if (from || subject) {
      body = from || l.unknownSender
      if (subject) body = `${body} — ${subject}`
    }
  }

  const threadId = notificationThreadId(account, text(detail.folder), text(detail.threadKey))
  // One per thread: the same mail heard by several tabs, or pushed while a
  // tab heard it too, replaces rather than piles up.
  const tag = threadId || `meron-${account}`
  // Whose it is: a page another user starts closes it (gatewayNotifications.ts).
  const options = { body, tag, data: { threadId, user } }
  if (l.icon) options.icon = l.icon
  await self.registration.showNotification(title, options)
}

// Notes that a reminder is shown, and says whether it was already. One at a
// time, for two that come together.
let noting = Promise.resolve()
function noteReminder(key) {
  const noted = noting.then(async () => {
    try {
      const cache = await caches.open(CACHE)
      const response = await cache.match(REMINDED)
      const keys = response ? await response.json() : []
      if (keys.includes(key)) return true
      await cache.put(REMINDED, new Response(JSON.stringify([...keys, key].slice(-200))))
    } catch {
      // No cache storage.
    }
    return false
  })
  noting = noted
  return noted
}

// A task's or an event's reminder, worded as the desktop app's
// (reminders.go): its title, and which of the two with the event's place. A
// click opens the mail a task was made from, and else only brings Meron to
// the front.
async function showReminder(detail, user, pushed) {
  if (!detail || typeof detail !== 'object' || typeof detail.key !== 'string') return
  const stored = await storedLabels()
  if (stored ? stored.user !== user : pushed) return
  // A page whose stream dropped is sent again what a push may have brought.
  // Browsers want each push shown.
  if ((await noteReminder(detail.key)) && !pushed) return
  const l = stored ?? fallbackLabels
  const kind = detail.kind === 'tasks' ? l.tasks : l.calendar
  const place = typeof detail.body === 'string' ? detail.body : ''
  const options = {
    body: place ? `${kind} · ${place}` : kind,
    // One, pushed or heard by however many tabs.
    tag: `meron-reminder-${detail.key}`,
    data: { threadId: typeof detail.thread_id === 'string' ? detail.thread_id : '', user },
  }
  if (l.icon) options.icon = l.icon
  await self.registration.showNotification(typeof detail.title === 'string' ? detail.title : '', options)
}

// The thread id the app opens (desktop notify.go notificationThreadID).
function notificationThreadId(account, folder, threadKey) {
  if (!account || !threadKey) return ''
  if (account.startsWith('rss-')) return `${account}#rss#${threadKey}`
  const canon = !folder || folder.toLowerCase() === 'inbox' ? 'INBOX' : folder
  const bytes = new TextEncoder().encode(threadKey)
  let binary = ''
  for (const byte of bytes) binary += String.fromCharCode(byte)
  const encoded = btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
  return `${account}#${canon}#t.${encoded}`
}

// An ICU plural message's branch for count, as the desktop app picks it
// (notify.go formatNativePlural), with the language's own plural rules.
function plural(template, count, language) {
  let selected = template
  if (template.startsWith('{count, plural,')) {
    const branches = {}
    for (const category of ['zero', 'one', 'two', 'few', 'many', 'other']) {
      const marker = `${category} {`
      let start = template.indexOf(marker)
      if (start < 0) continue
      start += marker.length
      let depth = 1
      let end = start
      while (end < template.length && depth > 0) {
        if (template[end] === '{') depth++
        else if (template[end] === '}') depth--
        end++
      }
      if (depth === 0) branches[category] = template.slice(start, end - 1)
    }
    let category = 'other'
    try {
      category = new Intl.PluralRules(String(language || 'en').replace(/_/g, '-')).select(count)
    } catch {
      // An unknown language: other.
    }
    selected = branches[category] ?? branches.other ?? template
  }
  return selected.replace(/\{count\}|#/g, String(count))
}

async function openThread(threadId, user) {
  const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true })
  // The app's, not the sign-in page or a file the gateway serves.
  const page = windows.find((client) => {
    const url = new URL(client.url)
    return url.origin === self.location.origin && !/^\/(sign-in|media|composer|api)(\/|$)/.test(url.pathname)
  })
  if (page) {
    await page.focus()
    // The page checks it is the user's (gatewayNotifications.ts).
    if (threadId) page.postMessage({ type: 'meron.openThread', threadId, user })
    return
  }
  // No page open: one that opens the thread once it has started (the
  // gateway's notification.consumePendingClicks).
  // Named as the user's: the page opens it only for them.
  const pending = new URLSearchParams({ 'meron-thread': threadId, 'meron-user': user })
  await self.clients.openWindow(threadId ? `/#${pending}` : '/')
}
