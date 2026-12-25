import { useValue } from '@legendapp/state/react'
import { useEffect, useState } from 'react'
import { ChatDialogs } from './components/chats/ChatDialogs'
import { ChatPane } from './components/chats/ChatPane'
import { chatText } from './components/chats/labels'
import { AppConfirm } from './components/dialog/AppConfirm'
import { AppToast } from './components/toast/AppToast'
import { invoke, invokeRetryingTimeout } from './lib/bridge'
import type { ChatWindowRef } from './lib/chatWindow'
import { configurationRefresh } from './lib/configurationRefresh'
import { errorMessage } from './lib/errors'
import i18n, { resolveI18nLanguageFromWebLocale, useTranslation } from './lib/i18n'
import { isMac, setWindowShortcuts } from './lib/shortcuts'
import { closeTopEscapeLayer } from './lib/useEscapeKey'
import { chatKey, chats$, openChat, openChatSearch, timeline$, titleOf, watchChats } from './states/chats'
import { addAttachments } from './states/chatFiles'
import { saveDrafts } from './states/chatDrafts'
import { hydrateSettings, SETTINGS_DB_KEYS, settings$, watchSystemAppearance } from './states/settings'
import { modalOpen, ui$ } from './states/ui'

/** A chat in a window of its own. */
export function ChatWindow({ session }: { session: string }) {
  const { t } = useTranslation()
  const [ready, setReady] = useState(false)
  const [error, setError] = useState('')
  const [attempt, setAttempt] = useState(0)
  const language = useValue(settings$.language)
  const selected = useValue(chats$.selected)
  const title = useValue(() => {
    const chat = timeline$.chat.get()
    return chat ? titleOf(chatText, chat) : ''
  })

  useEffect(() => {
    void i18n.changeLanguage(language || resolveI18nLanguageFromWebLocale(navigator.language) || 'en')
  }, [language])
  useEffect(() => {
    document.title = title ? `${title} — Meron` : 'Meron'
  }, [title])
  useEffect(() => {
    void invoke('threadWindow.setReady', { session, ready, error }).catch(console.error)
  }, [session, ready, error])

  useEffect(() => {
    let disposed = false
    const show = ({ account_id, chat_id, files }: ChatWindowRef) => {
      const chat = { account_id, id: chat_id }
      if (files?.length) addAttachments(chatKey(chat), files)
      if (chats$.selected.peek() !== chatKey(chat)) void openChat(chat)
    }
    // Current is for chats here, and nothing else is.
    ui$.chatsOpen.set(true)
    void Promise.all([
      invoke<{ chat: ChatWindowRef }>('threadWindow.get', { session }),
      invokeRetryingTimeout<{ prefs: Record<string, unknown> }>('app.prefsGet', { keys: SETTINGS_DB_KEYS }),
    ])
      .then(([{ chat }, { prefs }]) => {
        if (disposed) return
        hydrateSettings(prefs)
        show(chat)
        setError('')
        setReady(true)
      })
      .catch((reason) => {
        if (!disposed) setError(errorMessage(reason, ''))
      })
    const refresh = configurationRefresh()
    const eventsOn = (window as any).runtime?.EventsOn
    const stops = [
      watchChats(),
      watchSystemAppearance(),
      eventsOn?.('threadWindow.showChat', (detail?: { session?: string; chat?: ChatWindowRef }) => {
        if (detail?.session === session && detail.chat) show(detail.chat)
      }),
      eventsOn?.('configuration.changed', (detail?: { keys?: string[] }) => {
        void refresh.refresh(detail).catch(console.error)
      }),
    ]
    return () => {
      disposed = true
      refresh.dispose()
      stops.forEach((stop) => stop?.())
    }
  }, [session, attempt])

  const close = async () => {
    await saveDrafts()
    await invoke('threadWindow.close', { session })
  }
  // Left, or its account was removed.
  useEffect(() => {
    if (ready && !selected) void close().catch(console.error)
  }, [ready, selected])

  useEffect(() => {
    const stop = (window as any).runtime?.EventsOn?.(
      'threadWindow.closeRequested',
      (detail: { session?: string; request?: number }) => {
        if (detail?.session !== session) return
        void invoke('threadWindow.closeResponded', { session, request: detail.request }).catch(console.error)
        void close().catch(console.error)
      },
    )
    const onKeyDown = (event: KeyboardEvent) => {
      const mod = isMac ? event.metaKey : event.ctrlKey
      if (mod && !event.altKey && !event.shiftKey && event.key.toLowerCase() === 'w') {
        event.preventDefault()
        void close().catch(console.error)
      } else if (mod && !event.altKey && !event.shiftKey && event.key.toLowerCase() === 'f' && !modalOpen()) {
        event.preventDefault()
        openChatSearch()
      } else if (event.key === 'Escape' && closeTopEscapeLayer()) event.preventDefault()
    }
    setWindowShortcuts([], ['tab.close', 'search.thread'])
    window.addEventListener('keydown', onKeyDown)
    return () => {
      stop?.()
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [session])

  return (
    <main className="relative flex h-full flex-col bg-chat text-primary">
      {error && (
        <div role="alert" className="p-5 text-sm text-red-500">
          {error}
          <button className="ml-3 cursor-pointer underline" onClick={() => setAttempt((value) => value + 1)}>
            {t('chat.retry')}
          </button>
        </div>
      )}
      {!ready && !error && (
        <div role="status" className="p-5 text-sm text-secondary">
          {t('common.loading')}
        </div>
      )}
      {ready && (
        <div className="flex min-h-0 flex-1">
          <ChatPane />
        </div>
      )}
      <ChatDialogs />
      <AppConfirm />
      <AppToast />
    </main>
  )
}
