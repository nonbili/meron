import { test, type Locator, type Page } from '@playwright/test'

/** The key the app's shortcuts take: Playwright's WebKit passes for Safari on a Mac,
 *  and the other browsers tell where they run. */
export const modKey = () => {
  const onMac = process.platform === 'darwin' && !process.env.PW_TEST_CONNECT_WS_ENDPOINT
  return onMac || test.info().project.name === 'webkit' ? 'Meta' : 'Control'
}

/** Calls a backend command through the page's own bridge (lib/bridge.ts). */
export async function invoke<T = unknown>(page: Page, command: string, payload: Record<string, unknown> = {}) {
  await page.waitForFunction(() => typeof (window as any).go?.main?.App?.Invoke === 'function')
  return page.evaluate(
    ([command, payload]) => (window as any).go.main.App.Invoke(command, payload),
    [command, payload] as const,
  ) as Promise<T>
}

export interface ThreadSettings {
  /** Seconds before a read message is marked read; 0 at once, -1 never. */
  markAsReadAfter: number
  /** Messages at full height, the conversation scrolling, or capped bubbles. */
  fullMessages: boolean
}

export interface OpenThread {
  scroller: Locator
  messages: Locator
  /** Just before the click: nothing in the thread was read before this. */
  openedAt: number
}

/** Applies `settings`, reloads, and opens the thread with `subject` from the list. */
export async function openThread(page: Page, subject: string, settings: ThreadSettings): Promise<OpenThread> {
  await page.goto('/')
  await invoke(page, 'app.prefsSet', { key: 'mark_as_read_after', value: settings.markAsReadAfter })
  await invoke(page, 'app.prefsSet', { key: 'chat_full_messages', value: settings.fullMessages })
  await page.reload()
  const thread = page.getByText(subject, { exact: false }).first()
  await thread.waitFor()
  const openedAt = Date.now()
  await thread.click()
  const scroller = page.locator('.message-scroll')
  const messages = scroller.locator('[data-message-id]')
  await messages.first().waitFor()
  return { scroller, messages, openedAt }
}

/** Where `element` sits relative to the top of the conversation's scroll view. */
export async function offsetInView(scroller: Locator, element: Locator) {
  const [view, box] = await Promise.all([scroller.boundingBox(), element.boundingBox()])
  if (!view || !box) throw new Error('not laid out')
  return { top: box.y - view.y, bottom: box.y + box.height - view.y, height: box.height, viewHeight: view.height }
}

/** Scrolls the conversation the way a reader does, with the wheel over it. */
export async function wheel(page: Page, scroller: Locator, deltaY: number) {
  const view = await scroller.boundingBox()
  if (!view) throw new Error('not laid out')
  await page.mouse.move(view.x + view.width / 2, view.y + view.height / 2)
  await page.mouse.wheel(0, deltaY)
}
