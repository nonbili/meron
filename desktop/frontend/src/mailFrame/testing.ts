import { act } from '@testing-library/react'
import { startAgent } from './agent'
import type { FrameMessage, HostMessage } from './protocol'

/** Stands in for the browser loading a mail's frame, which the tests' DOM
 *  doesn't do: runs the frame's own script on a document parsed from the
 *  frame's, joined to the app by messages alone. */
export function loadMailFrame(
  frame: HTMLIFrameElement,
  { doc = parseFrame(frame), state = 'interactive' }: { doc?: Document; state?: DocumentReadyState } = {},
) {
  const id = /^<!--(.*?)-->/.exec(frame.getAttribute('srcdoc') ?? '')![1]
  Object.defineProperty(doc, 'readyState', { configurable: true, value: state })
  Object.defineProperty(doc.documentElement, 'clientWidth', { configurable: true, value: 300 })
  const sent: FrameMessage[] = []
  const received: HostMessage[] = []
  const early: HostMessage[] = []
  let agent: ReturnType<typeof startAgent> | undefined
  const win = {
    postMessage({ frame: to, message }: { frame: string; message: HostMessage }) {
      if (to !== id) return
      received.push(message)
      if (agent) agent.receive(message)
      else early.push(message)
    },
  }
  Object.defineProperty(frame, 'contentWindow', { configurable: true, get: () => win })
  /** A message as the frame would send it, or as whatever took it over might. */
  const say = (message: unknown, from: unknown = win, as = id) => {
    const event = new MessageEvent('message', { data: { frame: as, message } })
    Object.defineProperty(event, 'source', { value: from })
    window.dispatchEvent(event)
  }
  act(() => {
    agent = startAgent(doc, (message) => {
      sent.push(message)
      say(message)
    })
    early.forEach((message) => agent!.receive(message))
  })
  return { doc, sent, received, say, agent: agent! }
}

export function parseFrame(frame: HTMLIFrameElement): Document {
  // The mail alone: the tests' DOM has our script and policy ahead of it land in
  // the body, where a browser puts them in the head.
  const mail = frame.getAttribute('srcdoc')!.replace(/^<!--.*?--><script .*?<\/script><meta .*?>/, '')
  return new DOMParser().parseFromString(mail, 'text/html')
}
