import type { Page } from '@playwright/test'

/** Calls a backend command through the page's own Wails bridge (lib/bridge.ts). */
export async function invoke<T = unknown>(page: Page, command: string, payload: Record<string, unknown> = {}) {
  await page.waitForFunction(() => typeof (window as any).go?.main?.App?.Invoke === 'function')
  return page.evaluate(
    ([command, payload]) => (window as any).go.main.App.Invoke(command, payload),
    [command, payload] as const,
  ) as Promise<T>
}
