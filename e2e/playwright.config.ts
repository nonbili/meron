import { defineConfig, devices } from '@playwright/test'

const viewport = { width: 1280, height: 800 }
const BROWSERS = {
  webkit: { name: 'webkit', use: { ...devices['Desktop Safari'], viewport } },
  chromium: { name: 'chromium', use: { ...devices['Desktop Chrome'], viewport } },
  firefox: { name: 'firefox', use: { ...devices['Desktop Firefox'], viewport } },
}

export default defineConfig({
  testDir: './tests',
  globalSetup: './global-setup.ts',
  // One app and one mailbox are shared by the run: tests that change mail
  // state must not race each other.
  workers: 1,
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  // A retry would find its message already read: seeded state is not reset.
  retries: 0,
  timeout: 60_000,
  reporter: process.env.CI ? [['list'], ['html', { open: 'never' }]] : 'list',
  use: {
    // Set by global-setup.ts once the web app is listening and signed in to.
    baseURL: process.env.MERON_E2E_BASE_URL,
    storageState: process.env.MERON_E2E_STORAGE_STATE,
    trace: 'retain-on-failure',
  },
  projects: [
    // WebKit, the engine the desktop app runs on (WebKitGTK, WKWebView), unless
    // MERON_E2E_BROWSER names another for the web version.
    { ...BROWSERS[(process.env.MERON_E2E_BROWSER || 'webkit') as keyof typeof BROWSERS] },
  ],
})
