package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.MobileCommand
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.protocol.Correspondent
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlin.concurrent.Volatile
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class CustomViewsTest {
    private val orders = CustomViewFolder("a", "Orders")
    private val bills = CustomViewFolder("a", "Bills")
    private val club = CustomViewFolder("b", "Club")
    private val view = CustomView("v1", "Addresses", listOf(orders, bills, club))
    private val account = viewAccountId("v1")

    @Test
    fun onlyAViewIdAddressesAView() {
        assertEquals("v1", viewIdOf("view:v1"))
        assertFalse(isViewAccount("view:"))
        assertFalse(isViewAccount(UNIFIED_ACCOUNT_ID))
        assertTrue(isMergedAccount(UNIFIED_ACCOUNT_ID))
        assertTrue(isMergedAccount("view:v1"))
        assertFalse(isMergedAccount("a"))
    }

    @Test
    fun readsTheRowDesktopWritesAndRefusesOneItCannot() {
        val row = encodeCustomViews(listOf(view))
        assertEquals(listOf(view), parseCustomViews("""{"result":{"prefs":{"custom_views":$row}}}"""))
        assertEquals(emptyList(), parseCustomViews("""{"result":{"prefs":{}}}"""))
        assertEquals(emptyList(), parseCustomViews("""{"result":{"prefs":{"custom_views":null}}}"""))
        assertFailsWith<Exception> { parseCustomViews("""{"result":{"prefs":{"custom_views":{"version":2}}}}""") }
    }

    @Test
    fun leavesOutAccountsAndFoldersThatAreNotHere() {
        val accounts = listOf(accountSummary("a"))
        assertEquals(listOf(orders, bills), shownViewFolders(view, accounts, emptyMap()))
        val listed = mapOf("a" to listOf(FolderSummary("a", "INBOX", 0, role = "inbox"), FolderSummary("a", "Orders", 0)))
        assertEquals(listOf(orders), shownViewFolders(view, accounts, listed))
    }

    @Test
    fun unreadAddsUpTheViewsFolders() {
        val folders = listOf(FolderSummary("a", "Orders", 2), FolderSummary("a", "Other", 9), FolderSummary("b", "Club", 3))
        assertEquals(5, viewUnread(view, folders))
    }

    @Test
    fun theEditorStillOffersAFolderTheListLacks() {
        val choices = customViewFolderChoices(accountSummary("a"), listOf(FolderSummary("a", "Orders", 0)), view)
        assertEquals(listOf("Orders", "Bills"), choices.map { it.name })
    }

    @Test
    fun everyRowOfAViewNamesItsFolder() {
        val row = ThreadSummary(id = "a#INBOX#1", accountId = "a", folder = "INBOX", subject = "", sender = "", unread = false)
        assertEquals("Inbox", foreignFolderLabel(row, account, INBOX_FOLDER, emptyList(), emptyMap(), emptyList(), "Inbox"))
    }

    @Test
    fun accountListKeepsAStoredViewAndDropsADeletedOne() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view)))
            val state = state(core, this, selected = account)
            state.coreAccounts = emptyList()
            state.listAccounts()?.join()
            assertEquals(account, state.selectedCoreAccountId)
            assertEquals(listOf(view), state.customViews)

            val gone = state(ViewsCore("[]"), this, selected = account)
            gone.coreAccounts = emptyList()
            gone.listAccounts()?.join()
            assertEquals(UNIFIED_ACCOUNT_ID, gone.selectedCoreAccountId)
        }

    @Test
    fun openingAViewFetchesEachFolderNeverSynced() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view)))
            core.unsynced = """[{"account_id":"a","folder_id":"Orders"},{"account_id":"a","folder_id":"Bills"}]"""
            val state = loaded(core, this)
            state.openCoreMailbox(account)
            waitUntil { !state.syncing }
            assertEquals(listOf("a/Orders", "a/Bills"), core.synced)
            assertEquals(account, core.listed.last())
            assertEquals("One", state.coreThreads.single().subject)
        }

    @Test
    fun refreshingFetchesEveryFolderAndOneFailureLeavesTheRest() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view)))
            core.failing = "a/Orders"
            val state = loaded(core, this, selected = account)
            // The other accounts' quiet fetch is not under test.
            state.otherAccountsSyncing = true
            state.syncCoreThreads()
            waitUntil { !state.syncing }
            assertEquals(setOf("a/Orders", "a/Bills", "b/Club"), core.synced.toSet())
            assertEquals("One", state.coreThreads.single().subject)
            assertEquals("a", state.syncError?.accountId)
        }

    @Test
    fun refreshingFindsAFolderMadeOnAnotherDevice() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view.copy(folders = listOf(club)))))
            val state = loaded(core, this, selected = account)
            state.foldersByAccount += "b" to listOf(FolderSummary("b", "INBOX", 0, role = "inbox"), FolderSummary("b", "Old", 0))
            assertEquals(emptyList(), state.viewFoldersOf(account))
            state.otherAccountsSyncing = true
            state.syncCoreThreads()
            waitUntil { !state.syncing }
            assertEquals(listOf("b/inbox", "b/Club"), core.synced)
            assertEquals(listOf(club), state.viewFoldersOf(account))
        }

    @Test
    fun knownFoldersAreFetchedEvenIfAMissingOneCannotBeLookedUp() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view))).apply { failing = "a/inbox" }
            val state = loaded(core, this, selected = account)
            state.foldersByAccount += "a" to listOf(FolderSummary("a", "INBOX", 0, role = "inbox"), FolderSummary("a", "Orders", 0))
            state.otherAccountsSyncing = true
            state.syncCoreThreads()
            waitUntil { !state.syncing }
            assertTrue("a/Orders" in core.synced)
            assertEquals("a", state.syncError?.accountId)
        }

    @Test
    fun aPartlyFailedMarkReadShowsWhatTheStoreHas() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view))).apply { failMark = true }
            val state = loaded(core, this, selected = account)
            state.markVisibleMailboxAllRead()
            waitUntil { core.listed.isNotEmpty() && !state.syncing }
            // The store's folders, which this core lists with nothing unread.
            assertEquals(0, viewUnread(view, state.foldersByAccount.values.flatten()))
            assertTrue("Server offline" in state.status, state.status)
        }

    @Test
    fun onlyEventsForAViewsFoldersReloadIt() =
        runBlocking {
            val state = loaded(ViewsCore(encodeCustomViews(listOf(view))), this, selected = account)
            assertTrue(state.mailEventAffectsVisibleMailbox("a", "Orders"))
            assertTrue(state.mailEventAffectsVisibleMailbox("b", ""))
            assertFalse(state.mailEventAffectsVisibleMailbox("a", "INBOX"))
            assertFalse(state.mailEventAffectsVisibleMailbox("b", "Orders"))
        }

    @Test
    fun markingAViewReadLeavesSearchResultsFromElsewhereUnread() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view)))
            val state = loaded(core, this, selected = account)
            val inside = ThreadSummary(id = "a#Orders#1", accountId = "a", folder = "Orders", subject = "", sender = "", unread = true)
            state.coreThreads = listOf(inside, inside.copy(id = "a#Archive#2", folder = "Archive"))
            state.markVisibleMailboxAllRead()
            assertEquals(listOf(false, true), state.coreThreads.map { it.unread })
            assertTrue(
                state.foldersByAccount
                    .getValue("a")
                    .filter { it.name in setOf("Orders", "Bills") }
                    .all { it.unread == 0 },
            )
            assertEquals(4, folderUnread(state.foldersByAccount["a"], INBOX_FOLDER))
            waitUntil { core.markedRead.isNotEmpty() }
            assertEquals(listOf(account), core.markedRead)
        }

    @Test
    fun aSavedSearchKeepsItsQueryAndHasNoUnreadCount() {
        val search = view.copy(id = "v2", query = "from:boss")
        val row = encodeCustomViews(listOf(view, search))
        assertFalse(row.substringBefore("},{\"id\"").contains("query"))
        assertEquals(listOf(view, search), parseCustomViews("""{"result":{"prefs":{"custom_views":$row}}}"""))
        assertEquals(0, viewUnread(search, listOf(FolderSummary("a", "Orders", 2))))
        // An edit keeps a query changed elsewhere unless it changed the query itself.
        assertEquals("from:ceo", mergeCustomViewEdit(search.copy(query = "from:ceo"), search, search.copy(name = "Boss")).query)
        assertEquals("from:team", mergeCustomViewEdit(search.copy(query = "from:ceo"), search, search.copy(query = "from:team")).query)
    }

    @Test
    fun markingASavedSearchReadMarksOnlyItsMatches() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view.copy(query = "from:boss"))))
            val state = loaded(core, this, selected = account)
            val match = ThreadSummary(id = "a#Orders#1", accountId = "a", folder = "Orders", subject = "", sender = "", unread = true)
            state.coreThreads = listOf(match)
            val before = folderUnread(state.foldersByAccount["a"], "Orders")
            // Until its search answers, the rows on screen are the last list's.
            state.visibleMailboxKey = null
            state.markVisibleMailboxAllRead()
            assertEquals(listOf(true), state.coreThreads.map { it.unread })
            state.visibleMailboxKey =
                mailboxCacheKey(account, state.selectedCoreFolder, state.mailSearch, state.mailFilter, state.mailAttachmentsOnly, state.mailSearchScope)
            state.markVisibleMailboxAllRead()
            assertEquals(listOf(false), state.coreThreads.map { it.unread })
            // Its folder is not marked folder-wide.
            assertEquals(before, folderUnread(state.foldersByAccount["a"], "Orders"))
            waitUntil { core.markedRead.isNotEmpty() }
            assertEquals(listOf(match.backendThreadId()), core.markedRead)
        }

    @Test
    fun savingEditsWhatTheStoreHoldsAndOpensANewView() =
        runBlocking {
            val core = ViewsCore("[]")
            val state = loaded(core, this)
            // Another device's view arrived since the views were read.
            core.views = encodeCustomViews(listOf(view))
            val added = CustomView("v2", " Work ", listOf(club))
            state.customViewEditor = CustomViewEditor(added, isNew = true)
            state.saveCustomView(added)
            waitUntil { !state.customViewSaving && !state.syncing }
            assertEquals(listOf(view, added.copy(name = "Work")), state.customViews)
            assertEquals(encodeCustomViews(state.customViews), core.views)
            assertEquals(viewAccountId("v2"), state.selectedCoreAccountId)
            assertNull(state.customViewEditor)
        }

    @Test
    fun savingKeepsWhatChangedElsewhereSinceTheEditorOpened() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view)))
            val state = loaded(core, this)
            state.customViewEditor = CustomViewEditor(view, isNew = false)
            // "Bills" was renamed and "Club" taken out while the editor was open.
            val renamed = CustomViewFolder("a", "Invoices")
            core.views = encodeCustomViews(listOf(view.copy(folders = listOf(orders, renamed))))
            val inbox = CustomViewFolder("b", "INBOX")
            state.saveCustomView(view.copy(name = "Mine", folders = listOf(bills, club, inbox)))
            waitUntil { !state.customViewSaving }
            assertEquals(listOf(CustomView("v1", "Mine", listOf(renamed, inbox))), state.customViews)
        }

    @Test
    fun savingAViewDeletedElsewhereDoesNotBringItBack() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view)))
            val state = loaded(core, this)
            state.customViewEditor = CustomViewEditor(view, isNew = false)
            core.views = "[]"
            state.saveCustomView(view.copy(name = "Mine"))
            waitUntil { !state.customViewSaving }
            assertEquals("[]", core.views)
            assertNull(state.customViewEditor)
        }

    @Test
    fun aPageReadForAViewsOldFoldersIsDropped() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view)))
            val state = loaded(core, this, selected = account)
            state.mailboxCursor = "older"
            core.holdPages = CompletableDeferred()
            state.loadMoreCoreThreads()
            waitUntil { core.listed.isNotEmpty() }
            core.views = encodeCustomViews(listOf(view.copy(folders = listOf(club))))
            state.reloadCustomViews()
            // Nothing to page by until the new list is in.
            assertEquals("", state.mailboxCursor)
            waitUntil { !state.syncing }
            state.coreThreads = emptyList()
            core.holdPages?.complete(Unit)
            waitUntil { !state.loadingMoreThreads }
            assertEquals(emptyList(), state.coreThreads)
        }

    @Test
    fun aViewOfPeopleReadsThemWithTheSearchAndFilterOnScreen() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view.copy(groupBy = GROUP_BY_PERSON))))
            val state = loaded(core, this)
            state.mailSearch = " linus "
            state.mailFilter = FilterMode.Unread
            state.openCoreMailbox(account)
            waitUntil { !state.syncing && !state.people.loading }
            assertEquals(PeopleListKey(account, "linus", unreadOnly = true), state.people.listed)
            assertEquals(listOf("linus@example.net"), state.listedPeople().map { it.addr })
            // What is typed since is not searched for until it is submitted.
            state.mailSearch = "linus fi"
            state.reloadPeople()
            waitUntil { !state.people.loading }
            assertEquals("linus", state.people.listed?.query)
            // Its folders are read for their mail, not for what the search matches.
            assertEquals("", state.visibleMailboxKey?.query)
            // The starred filter is one of threads.
            assertEquals(FilterMode.All, peopleFilter(FilterMode.Starred))
            // A reply in Sent is the last mail with someone.
            assertTrue(state.mailEventAffectsVisibleMailbox("a", "Sent"))
            assertFalse(state.mailEventAffectsVisibleMailbox("c", "INBOX"))
        }

    @Test
    fun aViewThatNoLongerListsPeopleClosesTheOpenOne() =
        runBlocking {
            val people = view.copy(groupBy = GROUP_BY_PERSON)
            val core = ViewsCore(encodeCustomViews(listOf(people)))
            val state = loaded(core, this, selected = account)
            state.loadPeople()
            waitUntil { !state.people.loading }
            state.openPerson(state.listedPeople().single())
            assertEquals(Screen.Person, state.screen)
            // Another name leaves the conversation open.
            core.views = encodeCustomViews(listOf(people.copy(name = "Friends")))
            state.reloadCustomViews()
            assertEquals("linus@example.net", state.people.open?.addr)
            assertEquals(0, state.people.conversation)
            // Without one of its accounts, that one's mail is not to be seen.
            core.views = encodeCustomViews(listOf(people.copy(folders = people.folders.filter { it.accountId == "a" })))
            state.reloadCustomViews()
            assertEquals("linus@example.net", state.people.open?.addr)
            assertEquals(1, state.people.conversation)
            core.views = encodeCustomViews(listOf(people))
            state.reloadCustomViews()
            assertEquals(2, state.people.conversation)
            // With newsletters taken in, there may be more of it.
            core.views = encodeCustomViews(listOf(people.copy(include = listOf(INCLUDE_NEWSLETTERS))))
            state.reloadCustomViews()
            assertEquals("linus@example.net", state.people.open?.addr)
            assertEquals(3, state.people.conversation)
            core.views = encodeCustomViews(listOf(people.copy(groupBy = GROUP_BY_PERSON_ACCOUNT)))
            state.reloadCustomViews()
            assertNull(state.people.open)
            waitUntil { !state.syncing && !state.people.loading }
        }

    @Test
    fun aThreadOpenedFromAConversationGoesBackToIt() =
        runBlocking {
            val state = loaded(ViewsCore(encodeCustomViews(listOf(view.copy(groupBy = GROUP_BY_PERSON)))), this, selected = account)
            state.loadPeople()
            waitUntil { !state.people.loading }
            state.openPerson(state.listedPeople().single())
            state.people.loadMessages()
            waitUntil { state.people.messagesRead }
            state.coreThreads =
                listOf(ThreadSummary(id = "a#INBOX#t.one", accountId = "a", folder = "INBOX", subject = "Pots", sender = "Linus", starred = true, tags = listOf("Garden"), unread = true, unreadCount = 3))
            state.openPersonThread(state.people.messages.single())
            assertEquals(true, state.selectedCoreThread?.starred)
            assertEquals(listOf("Garden", "Later"), state.selectedCoreThread?.tags)
            assertEquals(3, state.selectedCoreThread?.unreadCount)
            assertEquals(Screen.Thread, state.screen)
            assertEquals(Screen.Person, state.previousTopScreen)
            assertEquals("a#Sent#t.one", state.selectedCoreThread?.id)
            assertEquals("Sent", state.selectedCoreThread?.folder)
        }

    @Test
    fun onlyAViewWithoutASearchListsPeople() {
        assertFalse(view.listsPeople)
        assertTrue(view.copy(groupBy = GROUP_BY_PERSON).listsPeople)
        assertTrue(view.copy(groupBy = GROUP_BY_PERSON_ACCOUNT).listsPeople)
        assertFalse(view.copy(groupBy = GROUP_BY_PERSON, query = "from:boss").listsPeople)
        assertFalse(view.copy(groupBy = "something newer").listsPeople)
    }

    @Test
    fun anEditedGroupingIsTheOneChosenAndANewerOneStays() {
        assertEquals(GROUP_BY_PERSON, editedGroupBy("", people = true, apart = false))
        assertEquals(GROUP_BY_PERSON_ACCOUNT, editedGroupBy(GROUP_BY_PERSON, people = true, apart = true))
        assertEquals("", editedGroupBy(GROUP_BY_PERSON_ACCOUNT, people = false, apart = true))
        assertEquals("newer", editedGroupBy("newer", people = false, apart = false))
    }

    @Test
    fun theMailTakenInIsWhatWasChosenAndNewerKindsStay() {
        val before = listOf("newer", INCLUDE_NEWSLETTERS)
        val chosen = editedInclude(before, mapOf(INCLUDE_AUTOMATED to true, INCLUDE_NEWSLETTERS to false))
        assertEquals(listOf("newer", INCLUDE_AUTOMATED), chosen)
        val stored = view.copy(include = before)
        assertEquals(before, mergeCustomViewEdit(stored, view, view.copy(name = "Friends")).include)
        assertEquals(chosen, mergeCustomViewEdit(stored, stored, stored.copy(include = chosen)).include)
        // Each is a choice of its own: one made elsewhere meanwhile stays.
        assertEquals(
            listOf(INCLUDE_NEWSLETTERS, INCLUDE_AUTOMATED),
            mergeCustomViewEdit(view.copy(include = listOf(INCLUDE_NEWSLETTERS)), view, view.copy(include = listOf(INCLUDE_AUTOMATED))).include,
        )
    }

    @Test
    fun anEditOfWhatAViewListsReplacesOneMadeElsewhere() {
        val people = view.copy(groupBy = GROUP_BY_PERSON)
        val searching = view.copy(query = "from:boss")
        // Chosen here, over a search another device added meanwhile.
        assertTrue(mergeCustomViewEdit(searching, view, people).listsPeople)
        // Only renamed here.
        assertTrue(mergeCustomViewEdit(people, view, view.copy(name = "Friends")).listsPeople)
        assertEquals("", mergeCustomViewEdit(people, people, view).groupBy)
    }

    @Test
    fun aNewListOfPeopleOpensWithoutTheSearchItWasMadeFrom() =
        runBlocking {
            val state = loaded(ViewsCore("[]"), this)
            state.mailSearch = "from:boss"
            state.customViewEditor = CustomViewEditor(view.copy(query = "from:boss"), isNew = true)
            state.saveCustomView(view.copy(groupBy = GROUP_BY_PERSON))
            waitUntil { !state.customViewSaving && !state.syncing && !state.people.loading }
            assertEquals("", state.mailSearch)
            assertTrue(state.showsPeople())
            assertEquals(PeopleListKey(account), state.people.listed)
        }

    /** A state with Linus on screen, who has two unread messages. */
    private suspend fun listingPeople(
        core: ViewsCore,
        scope: CoroutineScope,
    ): MeronMobileState {
        core.views = encodeCustomViews(listOf(view.copy(groupBy = GROUP_BY_PERSON)))
        return loaded(core, scope, selected = account).also { state ->
            state.loadPeople()
            waitUntil { !state.people.loading }
        }
    }

    private var whileSigningIn: () -> Unit = {}

    /** Until everything an action reads again was. */
    private suspend fun settled(state: MeronMobileState) {
        waitUntil { !state.people.loading && !state.readMarkMutex.isLocked }
        delay(700)
        waitUntil { !state.syncing && !state.people.loading }
    }

    @Test
    fun markingAPersonReadMarksOnlyTheirMail() =
        runBlocking {
            val core = ViewsCore("[]")
            val state = listingPeople(core, this)
            val linus = state.listedPeople().single()
            assertEquals(2, linus.unread)
            core.peopleUnread = 0
            state.markPeopleRead(linus)
            // At once, before the core answers.
            assertEquals(listOf(0L), state.listedPeople().map { it.unread })
            assertEquals(0L, state.people.unread[account])
            settled(state)
            val sent = core.peopleCalls.single().second
            assertEquals("linus@example.net", sent["addr"]?.jsonPrimitive?.content)
            assertEquals(account, sent["account_id"]?.jsonPrimitive?.content)
            // The folder-wide mark would take newsletters along.
            assertEquals(emptyList(), core.markedRead)
            state.markPeopleRead()
            settled(state)
            assertNull(
                core.peopleCalls
                    .last()
                    .second["addr"]
                    ?.jsonPrimitive
                    ?.contentOrNull,
            )
        }

    @Test
    fun aPersonIsWrittenToFromTheAccountLastUsedWithThem() =
        runBlocking {
            val core = ViewsCore("[]")
            val state = listingPeople(core, this)
            state.appSignatureLoaded = true
            state.screen = Screen.Mail
            state.writeToPerson(Correspondent(name = "Field, Linus", addr = "linus@example.net", lastAccountId = "b"))
            waitUntil { state.screen == Screen.Compose }
            assertEquals("b", state.composeFromAccountId)
            assertEquals("\"Field, Linus\" <linus@example.net>", state.to)
            settled(state)
        }

    @Test
    fun aConversationOpenedDuringTheMarkShowsItRead() =
        runBlocking {
            val core = ViewsCore("[]")
            val state = listingPeople(core, this)
            val linus = state.listedPeople().single()
            core.messageUnread = true
            val answer = CompletableDeferred<Unit>()
            core.holdPeople = answer
            state.markPeopleRead(linus)
            state.openPerson(linus)
            state.people.loadMessages()
            waitUntil { state.people.messages.isNotEmpty() }
            assertTrue(
                state.people.messages
                    .single()
                    .body.unread,
            )
            core.messageUnread = false
            answer.complete(Unit)
            waitUntil {
                !state.people.messages
                    .single()
                    .body.unread
            }
            settled(state)
        }

    @Test
    fun aViewEditedWhileSigningInIsNotMarkedRead() =
        runBlocking {
            val core = ViewsCore("[]")
            val state = listingPeople(core, this)
            // The core would mark what the folders chosen since hold.
            whileSigningIn = { state.customViews = state.customViews.map { it.copy(folders = it.folders + club) } }
            state.markPeopleRead()
            settled(state)
            assertEquals(emptyList(), core.peopleCalls.toList())
            // What was shown as read is counted again.
            assertEquals(2L, state.people.unread[account])
        }

    @Test
    fun aFailedMarkShowsWhatIsStillUnread() =
        runBlocking {
            val core = ViewsCore("[]")
            val state = listingPeople(core, this)
            core.peopleAnswer = """{"ok":false,"updated":0,"failures":[{"account_id":"a","message":"Server offline"}]}"""
            state.markPeopleRead()
            settled(state)
            assertTrue(
                "Server offline" in
                    state.snackbarHost.currentSnackbarData
                        ?.visuals
                        ?.message
                        .orEmpty(),
            )
            state.snackbarHost.currentSnackbarData?.dismiss()
            assertEquals(listOf(2L), state.listedPeople().map { it.unread })
            assertEquals(2L, state.people.unread[account])
        }

    @Test
    fun aMovedPersonLeavesAtOnceAndCanGoBack() =
        runBlocking {
            val core = ViewsCore("[]")
            val state = listingPeople(core, this)
            val linus = state.listedPeople().single()
            state.openPerson(linus)
            state.screen = Screen.Mail
            val held = CompletableDeferred<Unit>()
            core.holdPeople = held
            core.peopleAnswer =
                """{"ok":true,"moved":2,"moves":[{"account_id":"a","folder_id":"Orders","target_folder_id":"Trash","target_uids":[8,9]}],"failures":[]}"""
            state.movePerson(linus, PersonTarget.Trash)
            assertEquals(emptyList(), state.listedPeople())
            assertEquals(0L, state.people.unread[account])
            assertNull(state.people.open)
            // Nor does a read bring them back while their mail is on its way.
            state.reloadPeople()
            waitUntil { !state.people.loading }
            assertEquals(emptyList(), state.listedPeople())
            assertEquals(0L, state.people.unread[account])
            held.complete(Unit)
            waitUntil { state.snackbarHost.currentSnackbarData != null }
            val sent = core.peopleCalls.single().second
            assertEquals("trash", sent["target_role"]?.jsonPrimitive?.content)
            assertEquals("k1", sent["placed_key"]?.jsonPrimitive?.content)
            state.snackbarHost.currentSnackbarData?.performAction()
            waitUntil { core.movedBack.isNotEmpty() }
            settled(state)
            val back = core.movedBack.single()
            assertEquals("a#Trash#8", back["thread_id"]?.jsonPrimitive?.content)
            assertEquals("Orders", back["target_folder_id"]?.jsonPrimitive?.content)
            assertEquals(listOf("8", "9"), back["message_ids"]?.jsonArray?.map { it.jsonPrimitive.content })
            state.snackbarHost.currentSnackbarData?.dismiss()
            assertEquals(1, state.listedPeople().size)
        }

    @Test
    fun aPersonWhoseMailStaysIsListedAgain() =
        runBlocking {
            val core = ViewsCore("[]")
            val state = listingPeople(core, this)
            core.peopleAnswer = """{"error":{"message":"Trash folder not found"}}"""
            state.movePerson(state.listedPeople().single(), PersonTarget.Trash)
            settled(state)
            assertTrue("Trash folder not found" in state.status)
            assertEquals(1, state.listedPeople().size)
            assertEquals(2L, state.people.unread[account])
        }

    @Test
    fun onlySeveralMessagesAreAskedAbout() {
        val stranger = Correspondent(addr = "linus@example.net", placed = 1)
        assertFalse(PersonTarget.Trash.asksFirst(stranger))
        assertTrue(PersonTarget.Junk.asksFirst(stranger.copy(placed = 2)))
        assertFalse(PersonTarget.Archive.asksFirst(stranger.copy(placed = 2)))
    }

    @Test
    fun aFailedSaveKeepsTheEditorAndTheViews() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view))).apply { failWrite = true }
            val state = loaded(core, this)
            state.customViewEditor = CustomViewEditor(view, isNew = false)
            state.saveCustomView(view.copy(name = "Renamed"))
            waitUntil { !state.customViewSaving }
            assertEquals("Disk full", state.customViewError)
            assertEquals(view, state.customViewEditor?.view)
            assertEquals(listOf(view), state.customViews)
        }

    @Test
    fun aDeletedViewGivesWayToTheUnifiedInboxAndKeepsTheOpenConversation() =
        runBlocking {
            val core = ViewsCore(encodeCustomViews(listOf(view)))
            val state = loaded(core, this, selected = account)
            val open = ThreadSummary(id = "a#Orders#1", accountId = "a", folder = "Orders", subject = "", sender = "", unread = false)
            state.selectedCoreThread = open
            state.deleteCustomView(view)
            waitUntil { state.customViews.isEmpty() && !state.syncing }
            assertEquals(UNIFIED_ACCOUNT_ID, state.selectedCoreAccountId)
            assertEquals(open, state.selectedCoreThread)
            assertEquals("[]", core.views)
        }

    private suspend fun waitUntil(condition: () -> Boolean) =
        withTimeout(5_000) {
            while (!condition()) delay(5)
        }

    private suspend fun loaded(
        core: ViewsCore,
        scope: CoroutineScope,
        selected: String = UNIFIED_ACCOUNT_ID,
    ): MeronMobileState =
        state(core, scope, UNIFIED_ACCOUNT_ID).apply {
            reloadCustomViews()
            selectedCoreAccountId = selected
        }

    private fun state(
        core: MeronCore,
        scope: CoroutineScope,
        selected: String,
    ): MeronMobileState =
        MeronMobileState(
            scope = scope,
            core = core,
            coreLoaded = true,
            prefs = MemoryAppPreferences(),
            kanbanPrefs = MemoryAppPreferences(),
            services = NoopPlatformServices(),
            locale = NoopLocaleController(),
            mobileHost =
                object : MobileHost by DefaultMobileHost() {
                    override suspend fun refreshManagedGoogleToken(
                        accountId: String,
                        force: Boolean,
                    ): ManagedTokenRefresh {
                        whileSigningIn()
                        return ManagedTokenRefresh.NotNeeded
                    }
                },
            settingsMirror = SettingsMirror(core, MemoryAppPreferences()) { true },
        ).apply {
            coreAccounts = listOf(accountSummary("a"), accountSummary("b"))
            selectedCoreAccountId = selected
            selectedCoreFolder = INBOX_FOLDER
            initialThreadsLoaded = true
            foldersByAccount =
                mapOf(
                    "a" to
                        listOf(
                            FolderSummary("a", "INBOX", 4, role = "inbox"),
                            FolderSummary("a", "Orders", 2),
                            FolderSummary("a", "Bills", 1),
                        ),
                    "b" to listOf(FolderSummary("b", "INBOX", 0, role = "inbox"), FolderSummary("b", "Club", 3)),
                )
        }

    private fun accountSummary(id: String) =
        AccountSummary(
            id = id,
            email = "$id@example.com",
            imapHost = "127.0.0.1",
            imapPort = 1143,
            smtpHost = "127.0.0.1",
            smtpPort = 1025,
            tls = false,
            starttls = true,
            smtpTls = false,
            smtpStarttls = true,
        )

    /** Holds the `custom_views` row, and notes what is listed, synced and marked read. */
    private class ViewsCore(
        var views: String,
    ) : MeronCore {
        var unsynced = "[]"
        var failing = ""
        var failWrite = false
        var failMark = false

        var peopleUnread = 2
        var peopleAnswer = """{"ok":true,"failures":[]}"""
        val peopleCalls = Recorded<Pair<String, JsonObject>>()

        /** Whether mail with the person reads as unread. */
        @Volatile
        var messageUnread = false
        val movedBack = Recorded<JsonObject>()

        /** Holds what changes the mail of people open. */
        var holdPeople: CompletableDeferred<Unit>? = null

        /** Holds reads of older pages open. */
        var holdPages: CompletableDeferred<Unit>? = null
        val synced = Recorded<String>()
        val listed = Recorded<String>()
        val markedRead = Recorded<String>()

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String {
            val params = Json.parseToJsonElement(payloadJson.ifBlank { "{}" }).jsonObject

            fun text(key: String) = params[key]?.jsonPrimitive?.content.orEmpty()
            return when (command) {
                MobileCommand.AppPrefsGet -> {
                    """{"prefs":{"custom_views":$views}}"""
                }

                MobileCommand.AppPrefsSet -> {
                    if (failWrite) error("Disk full")
                    if (text("key") == CUSTOM_VIEWS_SETTING_KEY) views = params.getValue("value").toString()
                    """{"ok":true}"""
                }

                MobileCommand.AccountList -> {
                    """{"accounts":[{"id":"a","email":"a@example.com","engine":"mail"}]}"""
                }

                MobileCommand.FolderList -> {
                    val id = text("account_id")
                    val names = if (id == "a") listOf("Orders", "Bills") else listOf("Club")
                    val rows = (listOf("INBOX") + names).joinToString { """{"account_id":"$id","id":"$it","name":"$it"}""" }
                    """{"folders":[$rows]}"""
                }

                MobileCommand.ThreadList -> {
                    listed += text("account_id")
                    if (text("before_cursor") == "older") holdPages?.await()
                    """{"threads":[{"id":"a#Orders#1","account_id":"a","folder_id":"Orders","subject":"One"}],"unsynced_folders":$unsynced}"""
                }

                "mail.people" -> {
                    """{"people":[{"name":"Linus Field","addr":"linus@example.net","date":10,"unread":$peopleUnread,"placed":2,"placed_key":"k1"}],"unread":$peopleUnread,"more":false}"""
                }

                "mail.markPeopleRead", "mail.movePerson" -> {
                    peopleCalls += command to params
                    holdPeople?.await()
                    peopleAnswer
                }

                "mail.move" -> {
                    movedBack += params
                    """{"ok":true,"moved":2}"""
                }

                "mail.personMessages" -> {
                    """{"accounts":["a"],"messages":[{"id":"a#Sent#7","account_id":"a","thread_id":"a#Sent#t.one","folder_id":"Sent","subject":"Pots","date":10,"unread":$messageUnread,"tags":["Later"]}]}"""
                }

                MobileCommand.Sync -> {
                    val target = "${text("account_id")}/${text("folder_id")}"
                    synced += target
                    if (target == failing) error("Server offline")
                    unsynced = "[]"
                    """{"ok":true}"""
                }

                MobileCommand.MarkRead -> {
                    markedRead += text("thread_id")
                    """{"ok":true}"""
                }

                MobileCommand.MarkAllRead -> {
                    markedRead += text("account_id")
                    if (failMark) """{"ok":false,"failures":[{"account_id":"b","message":"Server offline"}]}""" else """{"ok":true}"""
                }

                else -> {
                    "{}"
                }
            }
        }

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle = CloseableHandle {}
            }

        override suspend fun protocolVersion(): Int = 0
    }

    private class NoopPlatformServices : PlatformServices {
        override fun openUrl(url: String) {}

        override fun openOAuthUrl(
            url: String,
            callbackScheme: String,
            onCallback: (String) -> Unit,
            onFailure: (String) -> Unit,
        ) {}

        override fun copyText(
            label: String,
            value: String,
        ) {}

        override fun copyImage(
            bytes: ByteArray,
            mimeType: String,
            label: String,
        ) {}

        override fun shareFile(
            bytes: ByteArray,
            fileName: String,
            mimeType: String,
        ) {}

        override fun saveFile(
            bytes: ByteArray,
            fileName: String,
            mimeType: String,
        ) {}

        override fun pickFile(
            mimeTypes: List<String>,
            onPicked: (PickedFile?) -> Unit,
        ) {}

        override fun pickImage(onPicked: (PickedFile?) -> Unit) {}
    }

    private class NoopLocaleController : LocaleController {
        override fun systemLanguageTag(): String = ""

        override fun applySystem(tag: String) {}

        override fun deviceLanguageTag(): String = "en-US"

        override fun displayName(tag: String): String = tag
    }
}
