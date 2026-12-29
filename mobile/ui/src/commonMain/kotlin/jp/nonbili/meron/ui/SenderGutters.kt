package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.MessageBody

/** What the gutter beside an incoming bubble holds: its sender's avatar, or the
 *  room for it under the avatar of the bubble above. */
internal enum class SenderGutter { Avatar, Empty }

/** The gutters of a chat-style conversation, by message id. As in a group chat,
 *  the avatar is on the first message of each run by one sender. Empty when at
 *  most one other person wrote: their avatar would only take width. */
internal fun senderGutters(
    messages: List<MessageBody>,
    accountEmail: String,
): Map<String, SenderGutter> {
    val gutters = mutableMapOf<String, SenderGutter>()
    val senders = mutableSetOf<Pair<String, String>>()
    var previous: Pair<String, String>? = null
    for (message in messages) {
        // Some services send for many people from one address (GitHub
        // notifications), so the name counts too.
        val sender =
            if (isOutgoing(message, accountEmail)) null else message.fromAddr.trim().lowercase() to message.from.trim()
        if (sender != null) {
            senders += sender
            gutters[message.id] = if (sender == previous) SenderGutter.Empty else SenderGutter.Avatar
        }
        previous = sender
    }
    return if (senders.size > 1) gutters else emptyMap()
}
