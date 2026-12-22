import { defineConfig, devices } from '@playwright/test'

const viewport = { width: 1280, height: 800 }
const BROWSERS = {
  webkit: { name: 'webkit', use: { ...devices['Desktop Safari'], viewport } },
  chromium: { name: 'chromium', use: { ...devices['Desktop Chrome'], viewport } },
  firefox: { name: 'firefox', use: { ...devices['Desktop Firefox'], viewport } },
}

// WebKit, the engine the desktop app runs on (WebKitGTK, WKWebView), unless
// MERON_E2E_BROWSER names another for the web version.
const browser = BROWSERS[(process.env.MERON_E2E_BROWSER || 'webkit') as keyof typeof BROWSERS]

export default defineConfig({
  testDir: './tests',
  globalSetup: './global-setup.ts',
  // The apps and one mailbox are shared by the run: tests that change mail
  // state must not race each other.
  workers: 1,
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  // A retry would find its message already read: seeded state is not reset.
  retries: 0,
  timeout: 60_000,
  reporter: process.env.CI ? [['list'], ['html', { open: 'never' }]] : 'list',
  use: {
    trace: 'retain-on-failure',
  },
  projects: [
    // Addresses and sessions are set by global-setup.ts, once each app is
    // listening and signed in to.
    {
      ...browser,
      testIgnore: ['server/**'],
      use: {
        ...browser.use,
        baseURL: process.env.MERON_E2E_BASE_URL,
        storageState: process.env.MERON_E2E_STORAGE_STATE,
      },
    },
    // The multi-user gateway (server/): only the tests of what it does itself,
    // as the app it serves is the same. In Chromium: Playwright's WebKit sends
    // the session's cookie from a mail's frame, which hides a script the
    // gateway wrongly keeps from it, and freezes once the page registers its
    // service worker.
    {
      name: 'server',
      testMatch: ['mail-frame.spec.ts', 'sign-out.spec.ts', 'server/**'],
      use: {
        ...BROWSERS.chromium.use,
        baseURL: process.env.MERON_E2E_SERVER_BASE_URL,
        storageState: process.env.MERON_E2E_SERVER_STORAGE_STATE,
      },
    },
  ],
})
