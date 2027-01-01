package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.protocol.Correspondent

// Smart folders that list people, on the Mail screen: what is asked of
// [PeopleState], and when.

/** Whether the list on screen is one of people. */
internal fun MeronMobileState.showsPeople(accountId: String = selectedCoreAccountId): Boolean = customViewFor(accountId)?.listsPeople == true

/** Whether only people with unread mail are asked for. The other filters are
 *  for threads, and can be left on from a list of those. */
internal fun peopleFilter(filter: FilterMode): FilterMode = if (filter == FilterMode.Unread) filter else FilterMode.All

/** What the list on screen is asked for. */
internal fun MeronMobileState.peopleKey(): PeopleListKey = PeopleListKey(selectedCoreAccountId, mailSearch.trim(), unreadOnly = peopleFilter(mailFilter) == FilterMode.Unread)

/** The people to show: those of the smart folder on screen, whatever it was
 *  narrowed to when they were read. */
internal fun MeronMobileState.listedPeople(): List<Correspondent> = if (people.listed?.viewAccount == selectedCoreAccountId) people.list else emptyList()

/** Read the people on screen, if the list is one of people. With [onlyNew],
 *  not again those that are listed or on their way. */
internal fun MeronMobileState.loadPeople(onlyNew: Boolean = false) {
    if (!coreLoaded || !showsPeople()) return
    val key = peopleKey()
    if (!onlyNew || people.wanted != key) people.load(key)
}

/** Read the people on screen again by what was last searched for, which the
 *  search field can be ahead of. */
internal fun MeronMobileState.reloadPeople() {
    if (!coreLoaded || !showsPeople()) return
    people.load(people.wanted?.takeIf { it.viewAccount == selectedCoreAccountId } ?: peopleKey())
}

internal fun MeronMobileState.openPerson(person: Correspondent) {
    people.openPerson(selectedCoreAccountId, person)
    // Its route reads the messages, as it does on coming back from a thread.
    screen = Screen.Person
}

/** Open the thread [message] is in, over the conversation with the person. */
internal fun MeronMobileState.openPersonThread(message: PersonMessage) {
    val body = message.body
    if (message.threadId.isBlank()) return
    // The folders' own threads are loaded along with the people, and know more.
    val listed = coreThreads.filter { threadKeyOf(it.accountId, it.backendThreadId()) == message.threadKey }
    val shown = people.messages.filter { it.threadKey == message.threadKey }
    readCoreThread(
        ThreadSummary(
            id = message.threadId,
            threadId = message.threadId,
            accountId = message.accountId,
            folder = body.folderId,
            folderRole = body.folderRole.ifBlank { cachedFolderRole(message.accountId, body.folderId) },
            subject = body.subject,
            sender = body.from,
            senderAddr = body.fromAddr,
            dateEpochSeconds = body.dateEpochSeconds,
            starred = listed.any { it.starred } || shown.any { it.body.starred },
            tags = (listed.flatMap { it.tags } + shown.flatMap { it.tags }).distinct().sorted(),
            unread = listed.any { it.unread } || shown.any { it.body.unread },
            unreadCount = maxOf(listed.maxOfOrNull { it.unreadCount } ?: 0, shown.count { it.body.unread }),
        ),
    )
}

/** Mail of [eventAccount] changed, in any folder: a conversation also has mail
 *  from outside the smart folder's own. */
internal fun MeronMobileState.refreshPersonFor(eventAccount: String) {
    // One under a thread is read again on coming back to it.
    if (screen != Screen.Person) return
    val person = people.open ?: return
    val accounts = person.accountId?.let(::listOf) ?: viewFoldersOf(person.viewAccount).map { it.accountId }
    if (eventAccount.isBlank() || eventAccount in accounts) people.messagesChanged()
}

/** Mail of [eventAccount] changed: whom a smart folder lists, and so what its
 *  badge counts, can change without its folders' own counts. */
internal fun MeronMobileState.recountPeopleFor(eventAccount: String) {
    val views = customViews.filter { it.listsPeople }
    if (eventAccount.isBlank() || views.any { view -> view.folders.any { it.accountId == eventAccount } }) recountPeople()
}

/** Bring the badges of the smart folders that list people up to date. */
internal fun MeronMobileState.recountPeople() {
    if (!coreLoaded || customViews.none { it.listsPeople }) return
    people.recount { customViews.filter { it.listsPeople }.map { viewAccountId(it.id) } }
}

/** Bodies of [eventAccount] came in, which tell more about who wrote and what. */
internal fun MeronMobileState.refreshPeopleFor(eventAccount: String) {
    if (screen != Screen.Mail || !showsPeople()) return
    if (eventAccount.isBlank() || viewFoldersOf(selectedCoreAccountId).any { it.accountId == eventAccount }) people.listChanged()
}

/** Leave the open person if their smart folder is gone, or lists no such row
 *  anymore. One that has other accounts than it did [before], or takes in other
 *  kinds of mail, has other mail. */
internal fun MeronMobileState.closeUnlistedPerson(before: CustomView?) {
    val person = people.open ?: return
    val view = customViewFor(person.viewAccount)
    val accounts = view?.accountIds().orEmpty()
    when {
        view?.listsPeople != true || view.keepsAccountsApart != (person.accountId != null) -> people.close()
        person.accountId != null && person.accountId !in accounts -> people.close()
        view.include != before?.include -> people.startOver()
        person.accountId != null -> Unit
        accounts != before?.accountIds() -> people.startOver()
    }
}

private fun CustomView.accountIds(): Set<String> = folders.map { it.accountId }.toSet()

/** Renew the sign-ins the conversation with [person] may fetch bodies with. */
internal suspend fun MeronMobileState.signInForPerson(person: OpenPerson) {
    val client = MobileMailCommandClient(core)
    val accounts = person.accountId?.let(::listOf) ?: viewFoldersOf(person.viewAccount).map { it.accountId }.distinct()
    accounts.forEach { ensureManagedGoogleToken(client, it) }
}
