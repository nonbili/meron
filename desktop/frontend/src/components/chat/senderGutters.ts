import type { Message } from '../../types'

/** What the gutter beside an incoming bubble holds: its sender's avatar, or the
 *  room for it under the avatar of the bubble above. */
export type SenderGutter = 'avatar' | 'empty'

// Some services send for many people from one address (GitHub notifications),
// so the name counts too.
const senderKey = (message: Message) =>
  JSON.stringify([message.from_addr.trim().toLowerCase(), message.from_name.trim()])

/**
 * The gutters of a chat-style conversation, by message id. As in a group chat,
 * the avatar is on the first message of each run by one sender. Empty when at
 * most one other person wrote: their avatar would only take width.
 */
export function senderGutters(
  messages: Message[],
  isOutgoing: (message: Message) => boolean,
  /** Whether a date divider separates the message from the one before it. */
  startsDay: (message: Message, previous: Message) => boolean,
): Map<string, SenderGutter> {
  const gutters = new Map<string, SenderGutter>()
  const senders = new Set<string>()
  let previousSender = ''
  messages.forEach((message, index) => {
    const sender = isOutgoing(message) ? '' : senderKey(message)
    if (sender) {
      senders.add(sender)
      const first = sender !== previousSender || startsDay(message, messages[index - 1])
      gutters.set(message.id, first ? 'avatar' : 'empty')
    }
    previousSender = sender
  })
  return senders.size > 1 ? gutters : new Map()
}
