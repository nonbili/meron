package jp.nonbili.meron.shared

import jp.nonbili.meron.shared.protocol.ComposeDefaults

// The Reply-To, Cc and Bcc an account's new mail starts with, and taking them
// back out of a draft that moves to another account. Mirrors desktop's
// `lib/composeDefaults.ts`.

/** Where a message goes, as the composer's fields hold it. */
data class Addressing(
    val to: String = "",
    val cc: String = "",
    val bcc: String = "",
    val replyTo: String = "",
)

/** What a draft got from its account's defaults, as opposed to what it was
 *  seeded with or the user typed. A null [replyTo] is the user's own choice,
 *  a cleared one included. */
data class AddedDefaults(
    val replyTo: String? = "",
    val cc: List<String> = emptyList(),
    val bcc: List<String> = emptyList(),
)

/** Whether [entry] is a whole address, with or without a name: one that isn't
 *  is never added as a default. */
fun isCompleteRecipient(entry: String): Boolean = entry.trim().let { isBareRecipientEmail(it) || namedRecipientPattern.matches(it) }

/** A field's whole recipients, and what is still being typed after them. */
private fun settledRecipients(value: String): Pair<List<String>, String> {
    val parts = splitRecipientEntries(value)
    val entries = parts.dropLast(1).map { it.trim() }.filter { it.isNotEmpty() }
    val tail = parts.last().trim()
    return if (isCompleteRecipient(tail)) entries + tail to "" else entries to tail
}

private fun recipientKeys(value: String): List<String> {
    val (entries, tail) = settledRecipients(value)
    return (entries + tail).map { bareAddress(it).lowercase() }.filter { it.isNotEmpty() }
}

/** Whether two address lists name the same people, whatever their order. */
fun sameRecipients(
    one: String,
    other: String,
): Boolean = recipientKeys(one).toSet() == recipientKeys(other).toSet()

private fun withEntries(
    value: String,
    added: List<String>,
): String {
    if (added.isEmpty()) return value
    val (entries, tail) = settledRecipients(value)
    return joinRecipientEntries(entries + added + tail)
}

private fun withoutEntries(
    value: String,
    removed: List<String>,
): String {
    val keys = removed.map { bareAddress(it).lowercase() }.toSet()
    val (entries, tail) = settledRecipients(value)
    val kept = entries.filterNot { bareAddress(it).lowercase() in keys }
    return if (kept.size == entries.size) value else joinRecipientEntries(kept + tail)
}

/** These addresses with the account's defaults added: nobody the message
 *  already goes to is added again, and a Reply-To of its own is kept. */
fun Addressing.withDefaults(defaults: ComposeDefaults?): Pair<Addressing, AddedDefaults> {
    if (defaults == null) return this to AddedDefaults()
    val reached = listOf(to, cc, bcc).flatMap(::recipientKeys).toMutableSet()

    fun missing(list: String) = settledRecipients(list).first.filter { isCompleteRecipient(it) && reached.add(bareAddress(it).lowercase()) }

    val added =
        AddedDefaults(
            replyTo = if (replyTo.isBlank()) defaults.replyTo else null,
            cc = missing(defaults.cc),
            bcc = missing(defaults.bcc),
        )
    return copy(
        cc = withEntries(cc, added.cc),
        bcc = withEntries(bcc, added.bcc),
        replyTo = added.replyTo?.ifBlank { null } ?: replyTo,
    ) to added
}

/** Trade the defaults these addresses got from one account ([before]) for
 *  another's. What the user typed, a Reply-To they changed or cleared
 *  included, stays. */
fun Addressing.withDefaultsSwapped(
    before: AddedDefaults,
    defaults: ComposeDefaults?,
): Pair<Addressing, AddedDefaults> {
    val untouched = replyTo == before.replyTo
    val own = copy(cc = withoutEntries(cc, before.cc), bcc = withoutEntries(bcc, before.bcc), replyTo = "")
    val (next, added) = own.withDefaults(defaults)
    return if (untouched) next to added else next.copy(replyTo = replyTo) to added.copy(replyTo = null)
}

/** A reply that goes out without passing the composer, with the defaults of
 *  the account it is sent from. */
fun SendMailParams.withDefaults(defaults: ComposeDefaults?): SendMailParams {
    val (addressed, added) = Addressing(to, cc, bcc, replyTo).withDefaults(defaults)
    if (added == AddedDefaults()) return this

    fun finished(value: String) = joinRecipientEntries(settledRecipients(value).let { (entries, tail) -> entries + tail }.filter { it.isNotEmpty() })
    return copy(cc = finished(addressed.cc), bcc = finished(addressed.bcc), replyTo = addressed.replyTo)
}
