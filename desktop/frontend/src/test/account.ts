import type { Account } from '../types'

/**
 * An account as the core lists a freshly added mail account, for tests to
 * override only what they are about. Defaults are the core's own, so a test
 * sees the shape the app does.
 */
export function testAccount(overrides: Partial<Account> = {}): Account {
  const email = overrides.email ?? 'me@example.com'
  return {
    id: 'account',
    email,
    display_name: 'Me',
    sender_name: '',
    avatar_url: '',
    provider: 'custom',
    engine: 'meron_mail',
    auth_type: 'password',
    // The login, which the core reports and is usually the address.
    username: email,
    imap_host: 'imap.example.com',
    imap_port: 993,
    smtp_host: 'smtp.example.com',
    smtp_port: 587,
    tls: true,
    starttls: false,
    smtp_tls: true,
    smtp_starttls: false,
    load_remote_images: false,
    included_in_unified: true,
    muted: false,
    paused: false,
    conversation_html: true,
    save_sent_copy: null,
    chat_wallpaper: null,
    color: null,
    from_sync: false,
    sort_order: 0,
    invite_calendar: null,
    compose_defaults: null,
    aliases: [],
    signature: null,
    proxy: { mode: 'global' },
    cert_pin: null,
    smtp_cert_pin: null,
    ...overrides,
  }
}
