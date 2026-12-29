package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.TaskSummary
import jp.nonbili.meron.shared.ThreadSummary
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.delay
import kotlinx.coroutines.job
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals

private const val TASK_THREAD_ID = "account#INBOX#t.dGhyZWFk"

class TasksStateTest {
    private val taskWithMail =
        TaskSummary(
            id = "task-1",
            listId = "list-1",
            title = "Pay the rent",
            account = "account",
            threadId = TASK_THREAD_ID,
        )

    @Test
    fun mailUsesTheSelectedListEvenFromTheThreadScreen() =
        runBlocking {
            val core = RecordingCore()
            val state = testState(core, this)
            state.activeTaskListId = "list-2"
            state.screen = Screen.Thread
            state.addTaskFromMessage("Follow up", "account", "thread", "message")
            val payload = Json.parseToJsonElement(core.createdPayload).jsonObject
            assertEquals("list-2", payload["list_id"]?.jsonPrimitive?.content)
            assertEquals("account", payload["account"]?.jsonPrimitive?.content)
            assertEquals("thread", payload["thread_id"]?.jsonPrimitive?.content)
            assertEquals("message", payload["message_id"]?.jsonPrimitive?.content)
            assertEquals(Screen.Thread, state.screen)
        }

    @Test
    fun mailUsesTheCoreDefaultBeforeAnyListIsSelected() =
        runBlocking {
            val core = RecordingCore()
            val state = testState(core, this)
            state.addTaskFromMessage("Follow up", "account", "thread")
            val payload = Json.parseToJsonElement(core.createdPayload).jsonObject
            assertEquals("", payload["list_id"]?.jsonPrimitive?.content)
        }

    @Test
    fun aLongPressWaitsForAnExplicitChoice() =
        runBlocking {
            val core = RecordingCore()
            val state = testState(core, this)
            state.activeTaskListId = "list-1"
            val thread = ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender")
            state.openMailTaskMenu(thread)
            assertEquals("", core.createdPayload)
            assertEquals(thread, state.pendingTaskThread)
            state.pickMailTaskList("list-2")
            assertEquals(null, state.pendingTaskThread)
            val payload = Json.parseToJsonElement(core.createdPayload).jsonObject
            assertEquals("list-2", payload["list_id"]?.jsonPrimitive?.content)
            assertEquals("thread", payload["thread_id"]?.jsonPrimitive?.content)
        }

    @Test
    fun aTapFilesInTheSelectedListAtOnce() =
        runBlocking {
            val core = RecordingCore()
            val state = testState(core, this)
            state.activeTaskListId = "list-2"
            state.requestAddMailToTasks(ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender"))
            assertEquals(null, state.pendingTaskThread)
            val payload = Json.parseToJsonElement(core.createdPayload).jsonObject
            assertEquals("list-2", payload["list_id"]?.jsonPrimitive?.content)
        }

    @Test
    fun theOverflowMenuAsksFirst() =
        runBlocking {
            val core = RecordingCore()
            val state = testState(core, this)
            val thread = ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender")
            state.requestAddMailToTasks(thread, ask = true)
            assertEquals("", core.createdPayload)
            assertEquals(thread, state.pendingTaskThread)
        }

    @Test
    fun aReminderMakesTheOpenTaskDueRatherThanCopyingIt() =
        runBlocking {
            val core = RecordingCore()
            core.threadTasks = """[{"id":"task-1","list_id":"list-1","title":"Follow up","thread_id":"thread"}]"""
            val state = testState(core, this)
            val thread = ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender")
            state.openMailTaskMenu(thread)
            val at = reminderPresets().first().at
            state.remindOfMail(thread, at)
            assertEquals("", core.createdPayload)
            val payload = Json.parseToJsonElement(core.updatedPayload).jsonObject
            assertEquals("task-1", payload["task_id"]?.jsonPrimitive?.content)
            assertEquals(at.toString(), payload["due_at"]?.jsonPrimitive?.content)
            assertEquals("true", payload["due_has_time"]?.jsonPrimitive?.content)
        }

    @Test
    fun aLongPressMovesAnOpenTaskBetweenListsOnThisDevice() =
        runBlocking {
            val core = RecordingCore()
            core.lists = """[{"id":"list-1","title":"First"},{"id":"list-2","title":"Second"},{"id":"synced","title":"Synced","provider":"caldav"}]"""
            core.threadTasks = """[{"id":"task-1","list_id":"list-1","title":"Follow up","thread_id":"thread"}]"""
            val state = testState(core, this)
            state.openMailTaskMenu(ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender"))
            assertEquals(listOf("list-1", "list-2"), mailTaskLists(state.taskLists, state.pendingTask).map { it.id })
            state.pickMailTaskList("list-2")
            assertEquals("", core.createdPayload)
            val payload = Json.parseToJsonElement(core.updatedPayload).jsonObject
            assertEquals("task-1", payload["task_id"]?.jsonPrimitive?.content)
            assertEquals("list-2", payload["list_id"]?.jsonPrimitive?.content)
        }

    @Test
    fun aReminderIsATaskDueThenInAListThatKeepsTheTime() =
        runBlocking {
            val core = RecordingCore()
            core.lists = """[{"id":"list-1","title":"Synced","read_only":true},{"id":"google","title":"My Tasks","provider":"google"},{"id":"only","title":"Only"}]"""
            val state = testState(core, this)
            state.activeTaskListId = "google"
            val thread = ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender")
            state.openMailTaskMenu(thread)
            val at = reminderPresets().first().at
            state.remindOfMail(thread, at)
            val payload = Json.parseToJsonElement(core.createdPayload).jsonObject
            assertEquals("only", payload["list_id"]?.jsonPrimitive?.content)
            assertEquals("thread", payload["thread_id"]?.jsonPrimitive?.content)
            assertEquals(at.toString(), payload["due_at"]?.jsonPrimitive?.content)
            assertEquals("true", payload["due_has_time"]?.jsonPrimitive?.content)
            assertEquals(true, state.status.startsWith("Reminder set for"))
        }

    @Test
    fun mutingFlipsTheOpenConversationAndItsRow() =
        runBlocking {
            val core = RecordingCore()
            val state = testState(core, this)
            val thread = ThreadSummary(id = TASK_THREAD_ID, accountId = "account", folder = "INBOX", subject = "Rent", sender = "sender")
            state.coreThreads = listOf(thread)
            state.selectedCoreThread = thread
            for (muted in listOf(true, false)) {
                state.toggleMute(state.selectedCoreThread!!)
                coroutineContext.job.children
                    .toList()
                    .joinAll()
                val payload = Json.parseToJsonElement(core.mutedPayload).jsonObject
                assertEquals(TASK_THREAD_ID, payload["thread_id"]?.jsonPrimitive?.content)
                assertEquals(muted.toString(), payload["muted"]?.jsonPrimitive?.content)
                assertEquals(muted, state.selectedCoreThread?.muted)
                assertEquals(muted, state.coreThreads.single().muted)
            }
        }

    @Test
    fun remindersAreOfferedLaterTodayTomorrowAndOnMonday() {
        fun offered(
            day: Int,
            hour: Int,
        ) = reminderPresets(epochSecondsForLocalDateTime(2026, 12, day, hour, 30) * 1000).map { preset ->
            val at = localDateParts(preset.at * 1000)
            Triple(preset.label.removePrefix("scheduled."), at.day, at.hour)
        }
        // December 9 is a Wednesday, 13 a Sunday and 14 a Monday.
        assertEquals(listOf(Triple("laterToday", 9, 18), Triple("tomorrowMorning", 10, 8), Triple("mondayMorning", 14, 8)), offered(9, 15))
        assertEquals(listOf(Triple("tomorrowMorning", 14, 8)), offered(13, 21))
        assertEquals(Triple("mondayMorning", 21, 8), offered(14, 9).last())
    }

    @Test
    fun aThreadWithAnOpenTaskHasItCompletedNotAddedAgain() =
        runBlocking {
            val core = RecordingCore()
            core.threadTasks = """[{"id":"task-1","list_id":"list-1","title":"Follow up","thread_id":"thread"}]"""
            val state = testState(core, this)
            val thread = ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender")
            state.selectedCoreThread = thread
            state.requestAddMailToTasks(thread)
            assertEquals(null, state.pendingTaskThread)
            assertEquals("", core.createdPayload)
            val payload = Json.parseToJsonElement(core.setDonePayload).jsonObject
            assertEquals("task-1", payload["task_id"]?.jsonPrimitive?.content)
            assertEquals("true", payload["done"]?.jsonPrimitive?.content)
            // The tick would go out after a second; the test needn't wait for it.
            state.threadTaskFlashJob?.cancel()
            assertEquals(false, state.threadTaskOpen("thread"))
            assertEquals(true, state.threadTaskJustDone("thread"))
            assertEquals(false, state.threadTaskJustDone("other"))
        }

    @Test
    fun completingOneOfTwoOpenTasksKeepsTheButtonLit() =
        runBlocking {
            val core = RecordingCore()
            core.threadTasks =
                """[{"id":"first","list_id":"list-1","title":"Follow up","thread_id":"thread"},""" +
                """{"id":"second","list_id":"list-1","title":"Follow up","thread_id":"thread"}]"""
            val state = testState(core, this)
            val thread = ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender")
            state.selectedCoreThread = thread
            state.requestAddMailToTasks(thread)
            state.threadTaskFlashJob?.cancel()
            assertEquals(true, state.threadTaskOpen("thread"))
        }

    @Test
    fun theTickStaysWithTheConversationWhoseTaskWasCompleted() =
        runBlocking {
            val core = RecordingCore()
            core.threadTasks = """[{"id":"task-1","list_id":"list-1","title":"Follow up","thread_id":"thread"}]"""
            val state = testState(core, this)
            val thread = ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender")
            state.selectedCoreThread = thread
            state.requestAddMailToTasks(thread)
            state.threadTaskFlashJob?.cancel()
            core.threadTasks = """[{"id":"task-2","list_id":"list-1","title":"Other","thread_id":"other"}]"""
            state.selectedCoreThread = thread.copy(id = "other")
            state.loadThreadTask("other")
            assertEquals(true, state.threadTaskOpen("other"))
            assertEquals(false, state.threadTaskJustDone("other"))
        }

    @Test
    fun aFailedLookupFilesNothing() =
        runBlocking {
            val core = RecordingCore()
            core.lists = """[{"id":"only","title":"Only"}]"""
            core.forThreadFails = true
            val state = testState(core, this)
            state.requestAddMailToTasks(ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender"))
            assertEquals("", core.createdPayload)
            assertEquals("", core.setDonePayload)
        }

    @Test
    fun anOpenTaskInAReadOnlyListIsOnlyPointedOut() =
        runBlocking {
            val core = RecordingCore()
            core.lists = """[{"id":"list-1","title":"Synced","read_only":true}]"""
            core.threadTasks = """[{"id":"task-1","list_id":"list-1","title":"Follow up","thread_id":"thread","done":false}]"""
            val state = testState(core, this)
            state.requestAddMailToTasks(ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender"))
            assertEquals("", core.setDonePayload)
            assertEquals("", core.createdPayload)
            assertEquals("Already in Tasks", state.status)
        }

    @Test
    fun theOpenTaskLightsTheButton() =
        runBlocking {
            val core = RecordingCore()
            core.threadTasks = """[{"id":"task-1","list_id":"list-1","title":"Follow up","thread_id":"thread","done":false}]"""
            val state = testState(core, this)
            state.selectedCoreThread = ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender")
            state.loadThreadTask("thread")
            assertEquals(true, state.threadTaskOpen("thread"))
            // A page beside the open conversation isn't lit by its task.
            assertEquals(false, state.threadTaskOpen("other"))
        }

    // The first tap is held inside its existing-task check, so the second one
    // lands while it is in flight; otherwise a fast core can finish the first tap
    // before the second starts, and this fake never reports the task it created.
    @Test
    fun aDoubleTapFilesTheThreadOnce() =
        runBlocking {
            val core = RecordingCore()
            core.lists = """[{"id":"only","title":"Only"}]"""
            core.forThreadGate = CompletableDeferred()
            val state = testState(core, this)
            val thread = ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender")
            val first = launch { state.requestAddMailToTasks(thread) }
            val second = launch { state.requestAddMailToTasks(thread) }
            withTimeout(5_000) { second.join() }
            core.forThreadGate?.complete(Unit)
            first.join()
            assertEquals(1, core.commands.count { it == "tasks.forThread" })
            assertEquals(1, core.commands.count { it == "tasks.create" })
        }

    @Test
    fun aTapWhileAReminderIsBeingSetFilesNoCopy() =
        runBlocking {
            val core = RecordingCore()
            core.forThreadGate = CompletableDeferred()
            val state = testState(core, this)
            val thread = ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender")
            val reminder = launch { state.remindOfMail(thread, reminderPresets().first().at) }
            val tap = launch { state.requestAddMailToTasks(thread) }
            withTimeout(5_000) { tap.join() }
            core.forThreadGate?.complete(Unit)
            reminder.join()
            assertEquals(1, core.commands.count { it == "tasks.create" })
        }

    @Test
    fun aThreadWhoseTaskIsDoneHasTheSameTaskOpenedAgain() =
        runBlocking {
            val core = RecordingCore()
            core.lists = """[{"id":"only","title":"Only"}]"""
            core.threadTasks =
                """[{"id":"older","list_id":"only","title":"Follow up","thread_id":"thread","done":true,"completed_at":1},""" +
                """{"id":"latest","list_id":"only","title":"Follow up","thread_id":"thread","done":true,"completed_at":5}]"""
            val state = testState(core, this)
            state.requestAddMailToTasks(ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender"))
            assertEquals("", core.createdPayload)
            val payload = Json.parseToJsonElement(core.setDonePayload).jsonObject
            assertEquals("latest", payload["task_id"]?.jsonPrimitive?.content)
            assertEquals("false", payload["done"]?.jsonPrimitive?.content)
        }

    @Test
    fun aDoneTaskInAReadOnlyListLeavesTheTapToFileANewOne() =
        runBlocking {
            val core = RecordingCore()
            core.lists = """[{"id":"synced","title":"Synced","read_only":true},{"id":"only","title":"Only"}]"""
            core.threadTasks = """[{"id":"task-1","list_id":"synced","title":"Follow up","thread_id":"thread","done":true,"completed_at":1}]"""
            val state = testState(core, this)
            state.requestAddMailToTasks(ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender"))
            assertEquals("", core.setDonePayload)
            val payload = Json.parseToJsonElement(core.createdPayload).jsonObject
            assertEquals("only", payload["list_id"]?.jsonPrimitive?.content)
        }

    @Test
    fun dismissingThePickerDoesNotCreateATask() =
        runBlocking {
            val core = RecordingCore()
            val state = testState(core, this)
            state.openMailTaskMenu(ThreadSummary(id = "thread", accountId = "account", folder = "INBOX", subject = "Follow up", sender = "sender"))
            state.pendingTaskThread = null
            state.pickMailTaskList("list-2")
            assertEquals("", core.createdPayload)
        }

    // A task's mail opens wherever it now lives: the thread id names the folder
    // it was filed from, but the read resolves it across the account.
    @Test
    fun taskMailOpensAfterItHasBeenMovedToAnotherFolder() =
        runBlocking {
            val core = RecordingCore()
            core.threadMessages = """[{"id":"m1","folder_id":"Archive","subject":"Rent","from_addr":"landlord@example.com","date":7}]"""
            val state = testState(core, this)
            state.openTaskThread(taskWithMail)
            awaitState { state.selectedCoreThread != null }
            assertEquals(TASK_THREAD_ID, state.selectedCoreThread?.threadId)
            assertEquals(Screen.Thread, state.screen)
            coroutineContext.cancelChildren()
        }

    // Deleted for good: the user is told, and nothing else about the task
    // changes — the entry stays pressable for when a sync brings the mail back.
    @Test
    fun taskMailThatIsGoneIsReported() =
        runBlocking {
            val core = RecordingCore()
            core.threadMessages = "[]"
            val state = testState(core, this)
            state.openTaskThread(taskWithMail)
            awaitState { state.status.isNotBlank() }
            assertEquals(null, state.selectedCoreThread)
            assertEquals("Message no longer available", state.status)
            coroutineContext.cancelChildren()
        }

    @Test
    fun taskMailOpensOnceItComesBack() =
        runBlocking {
            val core = RecordingCore()
            core.threadMessages = "[]"
            val state = testState(core, this)
            state.openTaskThread(taskWithMail)
            awaitState { state.status.isNotBlank() }
            core.threadMessages = """[{"id":"m1","folder_id":"INBOX","subject":"Rent","from_addr":"landlord@example.com","date":7}]"""

            state.openTaskThread(taskWithMail)
            awaitState { state.selectedCoreThread != null }

            assertEquals(TASK_THREAD_ID, state.selectedCoreThread?.threadId)
            coroutineContext.cancelChildren()
        }

    @Test
    fun oldNotificationThreadOpensDirectlyEvenAfterBeingArchived() =
        runBlocking {
            val core = RecordingCore()
            core.threadMessages = """[{"id":"m1","folder_id":"Archive","subject":"Old unread","from_addr":"ada@example.com","date":7}]"""
            val state = testState(core, this)
            state.openNotificationThread(NotificationThreadTarget(accountId = "account", folder = "INBOX", threadKey = "thread"))
            awaitState { core.commands.count { it == "mail.threadRead" } == 2 }
            assertEquals(TASK_THREAD_ID, state.selectedCoreThread?.id)
            assertEquals("Archive", state.selectedCoreThread?.folder)
            assertEquals("Old unread", state.selectedCoreThread?.subject)
            assertEquals(Screen.Thread, state.screen)
            assertEquals(emptyList(), core.commands.filter { it in listOf("mail.threadList", "mail.folderList", "mail.sync") })
            coroutineContext.cancelChildren()
        }

    @Test
    fun theMoveButtonAsksForAFolderOnceTheConversationIsOpen() =
        runBlocking {
            val core = RecordingCore()
            core.threadMessages = """[{"id":"m1","folder_id":"INBOX","subject":"Invoice","from_addr":"ada@example.com","date":7}]"""
            val state = testState(core, this)
            state.coreAccounts = listOf(AccountSummary(id = "account", email = "me@example.com", displayName = "Me"))
            state.foldersByAccount = emptyMap()
            state.initialAccountsLoaded = true
            state.openNotificationThread(
                NotificationThreadTarget(accountId = "account", folder = "INBOX", threadKey = "thread", move = true),
            )
            awaitState { state.selectedMailMoveThreads.isNotEmpty() }
            assertEquals(Screen.Thread, state.screen)
            assertEquals(listOf(TASK_THREAD_ID), state.selectedMailMoveThreads.map { it.id })
            // Another notification tapped meanwhile takes the picker down with it.
            state.openNotificationThread(NotificationThreadTarget(accountId = "account", folder = "INBOX", threadKey = "other"))
            assertEquals(emptyList(), state.selectedMailMoveThreads)
            // So does a conversation that opens after the picker came up late.
            val first = ThreadSummary(id = "first", accountId = "account", folder = "INBOX", subject = "Invoice", sender = "Ada")
            state.selectedMailMoveThreads = listOf(first)
            state.readCoreThread(first)
            assertEquals(listOf(first), state.selectedMailMoveThreads)
            state.readCoreThread(first.copy(id = "second"))
            assertEquals(emptyList(), state.selectedMailMoveThreads)
            coroutineContext.cancelChildren()
        }

    @Test
    fun theMoveButtonAsksNothingOnceTheConversationIsLeft() =
        runBlocking {
            val core = RecordingCore()
            core.threadMessages = """[{"id":"m1","folder_id":"INBOX","subject":"Invoice","from_addr":"ada@example.com","date":7}]"""
            val state = testState(core, this)
            state.coreAccounts = listOf(AccountSummary(id = "account", email = "me@example.com", displayName = "Me"))
            state.foldersByAccount = emptyMap()
            state.initialAccountsLoaded = true
            core.folderListGate = CompletableDeferred()
            state.openNotificationThread(
                NotificationThreadTarget(accountId = "account", folder = "INBOX", threadKey = "thread", move = true),
            )
            awaitState { core.commands.count { it == "mail.folderList" } > 0 }
            state.screen = Screen.Mail
            core.folderListGate?.complete(Unit)
            awaitState { state.foldersByAccount.isNotEmpty() }
            delay(20)
            assertEquals(emptyList(), state.selectedMailMoveThreads)
            coroutineContext.cancelChildren()
        }

    @Test
    fun onlyTheLatestMoveSwipeAsksForAFolderAndOnlyInItsMailbox() =
        runBlocking {
            val core = RecordingCore()
            val state = testState(core, this)
            state.coreAccounts = listOf(AccountSummary(id = "account", email = "me@example.com", displayName = "Me"))
            state.foldersByAccount = emptyMap()
            state.screen = Screen.Mail
            val first = ThreadSummary(id = "first", accountId = "account", folder = "INBOX", subject = "Invoice", sender = "Ada")
            val second = first.copy(id = "second")

            // The first swipe's folders arrive after the second's.
            val slow = CompletableDeferred<Unit>()
            core.folderListGate = slow
            state.askWhereToMoveSwipedThread(first)
            awaitState { core.commands.count { it == "mail.folderList" } == 1 }
            core.folderListGate = null
            state.askWhereToMoveSwipedThread(second)
            awaitState { state.selectedMailMoveThreads.isNotEmpty() }
            slow.complete(Unit)
            delay(50)
            assertEquals(listOf(second), state.selectedMailMoveThreads)

            // Another mailbox is opened before the folders arrive.
            state.selectedMailMoveThreads = emptyList()
            state.foldersByAccount = emptyMap()
            val gate = CompletableDeferred<Unit>()
            core.folderListGate = gate
            state.askWhereToMoveSwipedThread(first)
            state.selectedCoreFolder = "Archive"
            gate.complete(Unit)
            awaitState { state.foldersByAccount.isNotEmpty() }
            delay(20)
            assertEquals(emptyList(), state.selectedMailMoveThreads)
            coroutineContext.cancelChildren()
        }

    @Test
    fun missingNotificationThreadPerformsOneDirectReadWithoutScanningOrSyncing() =
        runBlocking {
            val core = RecordingCore()
            val state = testState(core, this)
            state.openNotificationThread(NotificationThreadTarget(accountId = "account", folder = "INBOX", threadKey = "thread"))
            awaitState { state.status.isNotBlank() }
            assertEquals(1, core.commands.count { it == "mail.threadRead" })
            assertEquals(emptyList(), core.commands.filter { it in listOf("mail.threadList", "mail.folderList", "mail.sync") })
            assertEquals(null, state.selectedCoreThread)
            assertEquals("Message no longer available", state.status)
            coroutineContext.cancelChildren()
        }

    /**
     * Wait for the state a launched open lands in. The tests cancel what is
     * left running afterwards: opening a conversation starts a wait for the
     * app signature that only a real core ever settles.
     */
    private suspend fun awaitState(reached: () -> Boolean) {
        withTimeout(5_000) {
            while (!reached()) delay(5)
        }
    }

    private class RecordingCore : MeronCore {
        val commands = Recorded<String>()
        var createdPayload = ""
        var updatedPayload = ""
        var setDonePayload = ""
        var mutedPayload = ""
        var lists = """[{"id":"list-1","title":"First"},{"id":"list-2","title":"Second"}]"""
        var threadMessages = "[]"
        var threadTasks = "[]"
        var forThreadGate: CompletableDeferred<Unit>? = null
        var forThreadFails = false
        var folderListGate: CompletableDeferred<Unit>? = null

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String {
            commands += command
            if (command == "mail.folderList") folderListGate?.await()
            if (command == "tasks.lists") return """{"lists":$lists,"default_list_id":"list-1"}"""
            if (command == "tasks.create") createdPayload = payloadJson
            if (command == "tasks.update") updatedPayload = payloadJson
            if (command == "mail.setMuted") mutedPayload = payloadJson
            if (command == "tasks.setDone") {
                setDonePayload = payloadJson
                val payload = Json.parseToJsonElement(payloadJson).jsonObject
                val id = payload["task_id"]?.jsonPrimitive?.content
                val done = payload["done"]?.jsonPrimitive?.content == "true"
                threadTasks = threadTasks.replace(""""id":"$id","list_id"""", """"id":"$id","done":$done,"list_id"""")
            }
            if (command == "mail.threadRead") return """{"messages":$threadMessages}"""
            if (command == "tasks.forThread") {
                forThreadGate?.await()
                if (forThreadFails) error("core busy")
                return """{"tasks":$threadTasks}"""
            }
            return "{}"
        }

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle = CloseableHandle {}
            }

        override suspend fun protocolVersion(): Int = 0
    }

    private fun testState(
        core: MeronCore,
        scope: CoroutineScope,
    ): MeronMobileState =
        MeronMobileState(
            scope = scope,
            core = core,
            coreLoaded = true,
            prefs = FakePreferences(),
            kanbanPrefs = FakePreferences(),
            services = FakePlatformServices(),
            locale = FakeLocaleController(),
            mobileHost = DefaultMobileHost(),
            settingsMirror = SettingsMirror(core, FakePreferences()) { true },
        )

    private class FakePlatformServices : PlatformServices {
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

    private class FakePreferences : AppPreferences {
        private val strings = mutableMapOf<String, String>()
        private val booleans = mutableMapOf<String, Boolean>()
        private val ints = mutableMapOf<String, Int>()
        private val stringSets = mutableMapOf<String, Set<String>>()

        override fun getString(
            key: String,
            default: String,
        ): String = strings[key] ?: default

        override fun putString(
            key: String,
            value: String,
        ) {
            strings[key] = value
        }

        override fun getBoolean(
            key: String,
            default: Boolean,
        ): Boolean = booleans[key] ?: default

        override fun putBoolean(
            key: String,
            value: Boolean,
        ) {
            booleans[key] = value
        }

        override fun getInt(
            key: String,
            default: Int,
        ): Int = ints[key] ?: default

        override fun putInt(
            key: String,
            value: Int,
        ) {
            ints[key] = value
        }

        override fun getStringSet(
            key: String,
            default: Set<String>,
        ): Set<String> = stringSets[key] ?: default

        override fun putStringSet(
            key: String,
            value: Set<String>,
        ) {
            stringSets[key] = value
        }

        override fun remove(key: String) {
            strings.remove(key)
            booleans.remove(key)
            ints.remove(key)
            stringSets.remove(key)
        }
    }

    private class FakeLocaleController : LocaleController {
        override fun systemLanguageTag(): String = ""

        override fun applySystem(tag: String) {}

        override fun deviceLanguageTag(): String = "en-US"

        override fun displayName(tag: String): String = tag
    }
}
