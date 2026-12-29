package jp.nonbili.meron.ui

import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarResult
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.RssThreadParams
import jp.nonbili.meron.shared.TaskClearCompletedParams
import jp.nonbili.meron.shared.TaskCreateParams
import jp.nonbili.meron.shared.TaskDeleteParams
import jp.nonbili.meron.shared.TaskForThreadParams
import jp.nonbili.meron.shared.TaskItemsParams
import jp.nonbili.meron.shared.TaskListCreateParams
import jp.nonbili.meron.shared.TaskListDeleteParams
import jp.nonbili.meron.shared.TaskListRenameParams
import jp.nonbili.meron.shared.TaskListSummary
import jp.nonbili.meron.shared.TaskReorderParams
import jp.nonbili.meron.shared.TaskRestoreParams
import jp.nonbili.meron.shared.TaskSetDoneParams
import jp.nonbili.meron.shared.TaskSummary
import jp.nonbili.meron.shared.TaskUpdateParams
import jp.nonbili.meron.shared.ThreadReadParams
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.folderIsTrash
import jp.nonbili.meron.shared.parseNotificationThreadId
import jp.nonbili.meron.shared.parseTaskListsResponse
import jp.nonbili.meron.shared.parseTaskRestorePayload
import jp.nonbili.meron.shared.parseTasksResponse
import jp.nonbili.meron.shared.parseThreadReadPage
import jp.nonbili.meron.shared.requireCoreOk
import jp.nonbili.meron.shared.threadIdIsRss
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/*
 * The Tasks screen's state transitions.
 *
 * Every question about what a task *is* — ordering, which list a new one lands
 * in, when a completed task disappears — is answered by meron-core, the same
 * way it answers them for desktop. This file only asks and repaints.
 */

/**
 * Run one core call off the main thread, returning null when it fails.
 *
 * A failed task read or write is not worth a dialog: the list simply doesn't
 * change, and the next action tries again. Callers that do have something to
 * say — "added to Tasks" — check the result themselves.
 */
private suspend fun <T> MeronMobileState.onCore(block: suspend (MobileMailCommandClient) -> T): T? = runCatching { withContext(ioDispatcher) { block(MobileMailCommandClient(core)) } }.getOrNull()

/** Open the Tasks screen, on [listId] or the list the core defaults to. */
internal suspend fun MeronMobileState.openTasks(listId: String = "") {
    val response = onCore { requireCoreOk(it.taskLists()) } ?: return
    val parsed = parseTaskListsResponse(response)
    taskLists = parsed.lists
    val target =
        parsed.lists.firstOrNull { it.id == listId }?.id
            ?: parsed.lists.firstOrNull { it.id == activeTaskListId }?.id
            ?: parsed.defaultListId
    if (target.isBlank()) return
    activeTaskListId = target
    screen = Screen.Tasks
    loadTasks(target)
}

internal suspend fun MeronMobileState.selectTaskList(listId: String) {
    if (listId == activeTaskListId) return
    activeTaskListId = listId
    loadTasks(listId)
}

/** Re-read one list. The core owns the order, so the result is never re-sorted. */
internal suspend fun MeronMobileState.loadTasks(listId: String = activeTaskListId) {
    if (listId.isBlank()) return
    tasksLoading = true
    try {
        val response =
            onCore {
                requireCoreOk(it.taskItems(TaskItemsParams(listId, includeCompleted = true)))
            } ?: return
        // A list the user switched away from while this was in flight must not
        // paint over the one they are now looking at.
        if (activeTaskListId != listId) return
        tasks = parseTasksResponse(response)
    } finally {
        tasksLoading = false
    }
}

internal suspend fun MeronMobileState.addTask(title: String) {
    val listId = activeTaskListId
    if (listId.isBlank() || title.isBlank()) return
    onCore { requireCoreOk(it.createTask(TaskCreateParams(listId = listId, title = title.trim()))) }
    loadTasks(listId)
}

/**
 * File a message in the chosen list, retaining the mail link. Callers without
 * an explicit destination use the remembered list or the core default. With
 * [remindAt], in epoch seconds, the task is due then, which reminds of the mail.
 */
internal suspend fun MeronMobileState.addTaskFromMessage(
    title: String,
    account: String,
    threadId: String,
    messageId: String = "",
    listId: String = activeTaskListId,
    remindAt: Long = 0,
) {
    val created =
        onCore {
            requireCoreOk(
                it.createTask(
                    TaskCreateParams(
                        listId = listId,
                        title = title,
                        account = account,
                        threadId = threadId,
                        messageId = messageId,
                        dueAt = remindAt,
                        dueHasTime = remindAt > 0,
                    ),
                ),
            )
        }
    if (created != null) {
        status =
            if (remindAt > 0) {
                reminderSetStatus(remindAt)
            } else {
                trs("tasks.addedFromMessage")
            }
    }
    if (screen == Screen.Tasks) loadTasks()
    if (created != null && selectedCoreThread?.id == threadId) loadThreadTask(threadId)
}

internal suspend fun MeronMobileState.setTaskDone(
    taskId: String,
    done: Boolean,
) {
    val latest = startTaskChange()
    val changed = onCore { requireCoreOk(it.setTaskDone(TaskSetDoneParams(taskId, done))) }
    loadTasks()
    // Ticked off, the task drops into the folded Completed section, out of
    // sight: say so, and offer it back, as a delete does (spec/tasks.json).
    if (changed == null || !latest()) return
    if (done) {
        offerTaskUndo(trs("tasks.taskCompleted")) { requireCoreOk(it.setTaskDone(TaskSetDoneParams(taskId, false))) }
    } else {
        // Taking a task back says nothing, but it is the latest change now: an
        // Undo still up would answer an earlier one.
        taskNotice?.cancel()
    }
}

internal suspend fun MeronMobileState.updateTask(
    taskId: String,
    title: String? = null,
    notes: String? = null,
    dueAt: Long? = null,
    dueHasTime: Boolean? = null,
) {
    onCore { requireCoreOk(it.updateTask(TaskUpdateParams(taskId, title, notes, dueAt, dueHasTime = dueHasTime))) }
    loadTasks()
}

internal suspend fun MeronMobileState.deleteTask(taskId: String) {
    val latest = startTaskChange()
    val response = onCore { requireCoreOk(it.deleteTask(TaskDeleteParams(taskId))) }
    loadTasks()
    if (latest()) offerTaskUndo(trs("tasks.taskDeleted"), restoring(response))
}

/**
 * Show a message in a snackbar, with an Undo that takes the change back if
 * there is a way back.
 *
 * Only the latest change keeps its notice: it replaces whatever snackbar is on
 * screen instead of queuing behind it, so ticking off several tasks in a row
 * doesn't leave a backlog of stale snackbars.
 */
private fun MeronMobileState.offerTaskUndo(
    message: String,
    undo: (suspend (MobileMailCommandClient) -> String)?,
) {
    taskNotice?.cancel()
    taskNotice =
        scope.launch {
            snackbarHost.currentSnackbarData?.dismiss()
            val result =
                snackbarHost.showSnackbar(
                    message = message,
                    actionLabel = undo?.let { trs("buttons.undo") },
                    duration = if (undo != null) SnackbarDuration.Long else SnackbarDuration.Short,
                )
            // Outside this job, so the next change's snackbar can't cancel the undo.
            if (undo != null && result == SnackbarResult.ActionPerformed) scope.launch { undoTaskChange(undo) }
        }
}

/**
 * Start a change that may end in a notice. The returned check is true while no
 * later change has started: two quick ticks can finish out of order, and the
 * Undo on screen has to be the one for the latest, not whichever came back last.
 */
private fun MeronMobileState.startTaskChange(): () -> Boolean {
    val change = ++taskChanges
    return { change == taskChanges }
}

private suspend fun MeronMobileState.undoTaskChange(undo: suspend (MobileMailCommandClient) -> String) {
    onCore { undo(it) }
    // A restored list has to reappear in the picker, not just its tasks.
    refreshTaskLists()
    if (activeTaskListId.isBlank()) {
        taskLists.firstOrNull()?.let { activeTaskListId = it.id }
    }
    loadTasks()
}

/**
 * The way back from a removal: the core's restore blob, if it gave one. The blob
 * is opaque — whatever the removal returned goes back untouched.
 */
private fun restoring(response: String?): (suspend (MobileMailCommandClient) -> String)? {
    val restore = response?.let(::parseTaskRestorePayload) ?: return null
    return { requireCoreOk(it.restoreTasks(TaskRestoreParams(restore))) }
}

/**
 * Save a new order for the open tasks, as left by a drag. Completed tasks are
 * ordered by when they were ticked, not by hand, so only the open ones take part.
 */
internal suspend fun MeronMobileState.reorderTasks(ids: List<String>) {
    val listId = activeTaskListId
    if (listId.isBlank()) return
    onCore { requireCoreOk(it.reorderTasks(TaskReorderParams(listId, ids))) }
    loadTasks(listId)
}

internal suspend fun MeronMobileState.clearCompletedTasks() {
    val listId = activeTaskListId
    if (listId.isBlank()) return
    val latest = startTaskChange()
    val cleared = onCore { requireCoreOk(it.clearCompletedTasks(TaskClearCompletedParams(listId))) }
    loadTasks(listId)
    if (latest()) offerTaskUndo(trs("tasks.completedCleared"), restoring(cleared))
}

internal suspend fun MeronMobileState.createTaskList(title: String) {
    onCore { requireCoreOk(it.createTaskList(TaskListCreateParams(title))) }
    val response = onCore { requireCoreOk(it.taskLists()) } ?: return
    val parsed = parseTaskListsResponse(response)
    taskLists = parsed.lists
    // The new list sorts last, so that is the one to open.
    parsed.lists.lastOrNull()?.let { selectTaskList(it.id) }
}

internal suspend fun MeronMobileState.renameTaskList(
    listId: String,
    title: String,
) {
    if (title.isBlank()) return
    onCore { requireCoreOk(it.renameTaskList(TaskListRenameParams(listId, title.trim()))) }
    refreshTaskLists()
}

internal suspend fun MeronMobileState.deleteTaskList(listId: String) {
    val name = taskLists.firstOrNull { it.id == listId }?.title.orEmpty()
    val latest = startTaskChange()
    val response = onCore { requireCoreOk(it.deleteTaskList(TaskListDeleteParams(listId))) }
    refreshTaskLists()
    val next = taskLists.firstOrNull()?.id.orEmpty()
    activeTaskListId = next
    if (next.isBlank()) tasks = emptyList() else loadTasks(next)
    if (latest()) offerTaskUndo(trs("tasks.listDeleted", mapOf("name" to name)), restoring(response))
}

/**
 * Re-read after a `tasks.changed` from elsewhere. A sync can add, rename or
 * take away synced lists, so those re-read the lists too, and move off one
 * that is gone; a task filed from mail re-reads the open list.
 */
internal suspend fun MeronMobileState.refreshTasksAfterChange(method: String) {
    if (method.startsWith("caldav.") || method.startsWith("googleTasks.")) {
        reloadTaskListsAndTasks()
    } else if (method == "tasks.create") {
        loadTasks()
    }
}

internal suspend fun MeronMobileState.reloadTaskListsAndTasks() {
    val response = onCore { requireCoreOk(it.taskLists()) } ?: return
    val parsed = parseTaskListsResponse(response)
    taskLists = parsed.lists
    if (parsed.lists.none { it.id == activeTaskListId }) {
        activeTaskListId = parsed.defaultListId
    }
    loadTasks()
}

private suspend fun MeronMobileState.refreshTaskLists() {
    val response = onCore { requireCoreOk(it.taskLists()) } ?: return
    taskLists = parseTaskListsResponse(response).lists
}

/**
 * Follow a task back to the message it was made from.
 *
 * The task keeps only the composite thread id, which the core's thread read
 * resolves by itself — across the account's folders, so a mail that has since
 * been archived or trashed still opens. Nothing here loads a mailbox: the
 * conversation is shown over whatever the user was looking at, as a
 * notification tap-through does.
 */
internal fun MeronMobileState.openTaskThread(task: TaskSummary) {
    openLinkedThread(task.threadId, task.account)
}

/** Open by composite id, independently of the mailbox's page or current folder. */
internal fun MeronMobileState.openLinkedThread(
    threadId: String,
    fallbackAccountId: String,
    onOpened: (ThreadSummary) -> Unit = {},
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    if (threadId.isBlank()) return
    // Only for the account to authenticate with and a folder to fall back on:
    // the read itself resolves the thread across the account's folders, so a
    // message that was merely moved (archived, trashed) still opens.
    val parsed = parseNotificationThreadId(threadId)
    val accountId = parsed?.accountId?.takeIf { it.isNotBlank() } ?: fallbackAccountId
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                val response =
                    if (threadIdIsRss(threadId)) {
                        client.readRssThread(RssThreadParams(threadId = threadId))
                    } else {
                        withManagedGoogleAuth(client, accountId) {
                            client.readThread(ThreadReadParams(threadId = threadId))
                        }
                    }
                parseThreadReadPage(response).messages
            }
        }.onSuccess { messages ->
            val newest = messages.maxByOrNull { it.dateEpochSeconds }
            if (newest == null) {
                // The mail is gone, not merely elsewhere. Nothing is remembered
                // about that: a sync can bring the conversation back, and the
                // entry is worth pressing again then.
                status = trs("tasks.mailNotFound")
                return@onSuccess
            }
            val folder = newest.folderId.ifBlank { parsed?.folder.orEmpty() }
            val thread =
                ThreadSummary(
                    id = threadId,
                    threadId = threadId,
                    accountId = accountId,
                    folder = folder,
                    folderRole = newest.folderRole.ifBlank { cachedFolderRole(accountId, folder) },
                    subject = newest.subject,
                    sender = newest.fromAddr.ifBlank { newest.from },
                    senderAddr = newest.fromAddr,
                    dateEpochSeconds = newest.dateEpochSeconds,
                )
            readCoreThread(thread)
            onOpened(thread)
        }.onFailure {
            status = trsError("mobile.status.openMessageFailed", it)
        }
    }
}

/** The core's role for [folder] from the cached folder list, for a thread with
 * no card of its own there to carry one (a Kanban hit opened under its column's
 * folder, a linked thread whose read reply named no role). Delete labels and the
 * draft editor go by it; before the folders load, the name is all there is. */
internal fun MeronMobileState.cachedFolderRole(
    accountId: String,
    folder: String,
): String =
    foldersByAccount[accountId]?.firstOrNull { it.name == folder }?.role
        ?: when {
            folderIsDrafts(folder) -> "drafts"
            folderIsTrash(folder) -> "trash"
            else -> "folder"
        }

/** A due date as `YYYY-MM-DD` for the edit field, blank when there is none. */
internal fun formatTaskDueInput(epochSeconds: Long): String = if (epochSeconds <= 0) "" else formatDate(epochSeconds * 1000, DateStyle.IsoDate)

/** The inverse: a typed `YYYY-MM-DD` as epoch seconds, 0 for blank or invalid. */
internal fun parseTaskDueInput(value: String): Long {
    val parts = value.trim().split("-")
    if (parts.size != 3) return 0
    val year = parts[0].toIntOrNull() ?: return 0
    val month = parts[1].toIntOrNull() ?: return 0
    val day = parts[2].toIntOrNull() ?: return 0
    if (month !in 1..12 || day !in 1..31) return 0
    return epochSecondsForLocalDate(year, month, day)
}

/**
 * A due date as the date picker holds it: UTC midnight of the same calendar
 * day, or null for none. The picker works in UTC; tasks store local midnight.
 */
internal fun taskDueToPickerMillis(epochSeconds: Long): Long? {
    val parts = formatTaskDueInput(epochSeconds).split("-").mapNotNull { it.toIntOrNull() }
    if (parts.size != 3) return null
    return daysFromCivil(parts[0], parts[1], parts[2]) * 86_400_000L
}

/** The inverse of [taskDueToPickerMillis]: the picked day at local midnight. */
internal fun pickerMillisToTaskDue(utcMillis: Long): Long {
    val (year, month, day) = civilFromDays(utcMillis.floorDiv(86_400_000L))
    return epochSecondsForLocalDate(year, month, day)
}

// Howard Hinnant's days-from-civil algorithms, proleptic Gregorian.
internal fun daysFromCivil(
    year: Int,
    month: Int,
    day: Int,
): Long {
    val y = (if (month <= 2) year - 1 else year).toLong()
    val era = y.floorDiv(400L)
    val yoe = y - era * 400
    val doy = (153 * (if (month > 2) month - 3 else month + 9) + 2) / 5 + day - 1
    val doe = yoe * 365 + yoe / 4 - yoe / 100 + doy
    return era * 146_097 + doe - 719_468
}

internal fun civilFromDays(days: Long): Triple<Int, Int, Int> {
    val z = days + 719_468
    val era = z.floorDiv(146_097L)
    val doe = z - era * 146_097
    val yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365
    val doy = doe - (365 * yoe + yoe / 4 - yoe / 100)
    val mp = (5 * doy + 2) / 153
    val day = (doy - (153 * mp + 2) / 5 + 1).toInt()
    val month = (if (mp < 10) mp + 3 else mp - 9).toInt()
    val year = (yoe + era * 400 + if (month <= 2) 1 else 0).toInt()
    return Triple(year, month, day)
}

/** A thread's task as its conversation's Tasks button sees it. */
data class ThreadTask(
    val threadId: String,
    val task: TaskSummary,
)

/** How long the tick stays lit after the button completes a thread's task. */
internal const val THREAD_TASK_FLASH_MS = 1_000L

/**
 * The task a conversation's Tasks button toggles: the thread's open task, else
 * the one it finished last, so a tap after completing one by mistake opens the
 * same task again rather than filing a copy.
 */
internal fun threadToggleTask(tasks: List<TaskSummary>): TaskSummary? = tasks.firstOrNull { !it.done } ?: tasks.filter { it.done }.maxByOrNull { it.completedAt }

/** Read the thread's task for its Tasks button. A failed read keeps what shows. */
internal suspend fun MeronMobileState.loadThreadTask(threadId: String) {
    // Reads overlap (opening, a tasks.changed, a toggle): only the latest paints.
    val read = ++threadTaskReads
    val response = onCore { requireCoreOk(it.threadTasks(TaskForThreadParams(threadId))) } ?: return
    val task = threadToggleTask(parseTasksResponse(response))
    if (read != threadTaskReads || selectedCoreThread?.id != threadId) return
    threadTask = task?.let { ThreadTask(threadId, it) }
}

/** What the open conversation's Tasks button shows for [threadId]. */
internal fun MeronMobileState.threadTaskOpen(threadId: String?): Boolean = threadId != null && threadTask?.takeIf { it.threadId == threadId }?.task?.done == false

/** Whether [threadId]'s Tasks button shows the tick of a task just completed. */
internal fun MeronMobileState.threadTaskJustDone(threadId: String?): Boolean = threadId != null && threadTaskFlash == threadId

/**
 * The conversation's Tasks button. A thread with an open task has it completed,
 * and a tick lights up for a moment; one whose task is done has that same task
 * opened again. Otherwise the thread is filed in the selected list, or, from the
 * ⋯ menu, which has no long press, [ask] has the user pick the list or when to
 * be reminded. A task in a list this device can't change is only pointed out
 * while open, and a finished one there leaves the tap to file a new task.
 */
internal suspend fun MeronMobileState.requestAddMailToTasks(
    thread: jp.nonbili.meron.shared.ThreadSummary,
    ask: Boolean = false,
) = withThreadTask(thread) { current, defaultListId ->
    if (current != null) {
        val readOnly = taskLists.firstOrNull { it.id == current.listId }?.readOnly == true
        if (readOnly && !current.done) {
            status = trs("tasks.alreadyInTasks")
            return@withThreadTask
        }
        if (!readOnly) {
            toggleThreadTask(thread.id, current)
            return@withThreadTask
        }
    }
    // Mail can only be filed in a list this device may change.
    val writable = taskLists.filterNot { it.readOnly }
    val target =
        writable.firstOrNull { it.id == activeTaskListId }
            ?: writable.firstOrNull { it.id == defaultListId }
            ?: writable.firstOrNull()
            ?: return@withThreadTask
    if (ask) {
        pendingTask = null
        pendingTaskThread = thread
    } else {
        addTaskFromMessage(thread.subject, thread.accountId, thread.id, listId = target.id)
    }
}

/** A long press on the Tasks button: ask for the list, or when to be reminded,
 *  whether or not the thread has a task yet. */
internal suspend fun MeronMobileState.openMailTaskMenu(thread: jp.nonbili.meron.shared.ThreadSummary) =
    withThreadTask(thread) { current, _ ->
        if (taskLists.any { !it.readOnly }) {
            pendingTask = current?.takeIf { !it.done }
            pendingTaskThread = thread
        }
    }

/** The lists the Tasks sheet offers: to file mail in, or to move its open
 *  [task] to, which only works between lists kept on this device. */
internal fun mailTaskLists(
    lists: List<TaskListSummary>,
    task: TaskSummary?,
): List<TaskListSummary> {
    val writable = lists.filterNot { it.readOnly }
    if (task == null) return writable
    val local = writable.filter { it.provider.isBlank() }
    return local.takeIf { it.size > 1 && it.any { list -> list.id == task.listId } }.orEmpty()
}

/** Run a press of the Tasks button on the thread's task, with it and the lists
 *  read afresh. */
private suspend fun MeronMobileState.withThreadTask(
    thread: jp.nonbili.meron.shared.ThreadSummary,
    run: suspend (current: TaskSummary?, defaultListId: String) -> Unit,
) {
    filingMail {
        // Not knowing whether the thread has a task, filing one could copy it.
        val existing = onCore { requireCoreOk(it.threadTasks(TaskForThreadParams(thread.id))) } ?: return@filingMail
        val current = threadToggleTask(parseTasksResponse(existing))
        val response = onCore { requireCoreOk(it.taskLists()) } ?: return@filingMail
        val parsed = parseTaskListsResponse(response)
        taskLists = parsed.lists
        run(current, parsed.defaultListId)
    }
}

/** Run one change to a thread's task from its button or sheet at a time: two
 *  both checking before either has created its task would both pass. */
private suspend fun MeronMobileState.filingMail(change: suspend () -> Unit) {
    if (filingMailToTasks) return
    filingMailToTasks = true
    try {
        change()
    } finally {
        filingMailToTasks = false
    }
}

private suspend fun MeronMobileState.toggleThreadTask(
    threadId: String,
    task: TaskSummary,
) {
    val done = !task.done
    // The latest task change now: an Undo still up would answer an earlier one.
    val latest = startTaskChange()
    onCore { requireCoreOk(it.setTaskDone(TaskSetDoneParams(task.id, done))) } ?: return
    if (latest()) taskNotice?.cancel()
    if (screen == Screen.Tasks) loadTasks()
    if (selectedCoreThread?.id != threadId) return
    threadTaskFlashJob?.cancel()
    threadTaskFlash = threadId.takeIf { done }
    if (done) {
        threadTaskFlashJob =
            scope.launch {
                delay(THREAD_TASK_FLASH_MS)
                threadTaskFlash = null
            }
    }
    // Re-read rather than assume: the thread may have another open task.
    loadThreadTask(threadId)
}

internal suspend fun MeronMobileState.pickMailTaskList(listId: String) =
    filingMail {
        val thread = pendingTaskThread ?: return@filingMail
        val task = pendingTask
        pendingTaskThread = null
        pendingTask = null
        if (task == null) {
            addTaskFromMessage(thread.subject, thread.accountId, thread.id, listId = listId)
            return@filingMail
        }
        if (task.listId == listId) return@filingMail
        onCore { requireCoreOk(it.updateTask(TaskUpdateParams(task.id, listId = listId))) } ?: return@filingMail
        if (screen == Screen.Tasks) loadTasks()
        if (selectedCoreThread?.id == thread.id) loadThreadTask(thread.id)
    }

/** Be reminded of [thread] at [at], in epoch seconds: by its open task made due
 *  then rather than copied, else by a new one, in
 *  the remembered list if this device may change it and it keeps a time of day,
 *  which Google Tasks doesn't. The core always has one of its own that does. */
internal suspend fun MeronMobileState.remindOfMail(
    thread: jp.nonbili.meron.shared.ThreadSummary,
    at: Long,
) = filingMail {
    val timed = taskLists.filterNot { it.readOnly || it.provider == "google" }
    // Not knowing whether the thread has a task, filing one could copy it.
    val existing = onCore { requireCoreOk(it.threadTasks(TaskForThreadParams(thread.id))) } ?: return@filingMail
    val open = parseTasksResponse(existing).firstOrNull { task -> !task.done && timed.any { it.id == task.listId } }
    if (open != null) {
        onCore { requireCoreOk(it.updateTask(TaskUpdateParams(open.id, dueAt = at, dueHasTime = true))) } ?: return@filingMail
        status = reminderSetStatus(at)
        if (screen == Screen.Tasks) loadTasks()
        if (selectedCoreThread?.id == thread.id) loadThreadTask(thread.id)
        return@filingMail
    }
    val list = timed.firstOrNull { it.id == activeTaskListId } ?: timed.firstOrNull()
    addTaskFromMessage(thread.subject, thread.accountId, thread.id, listId = list?.id.orEmpty(), remindAt = at)
}

private fun MeronMobileState.reminderSetStatus(at: Long): String = trs("tasks.reminderSet", mapOf("time" to formatScheduledSendTime(at, trs("calendar.today"), trs("scheduled.tomorrow"))))

/** A quick time to be reminded at: its label's key, and epoch seconds. */
internal data class ReminderPreset(
    val label: String,
    val at: Long,
)

/** The quick times to be reminded of mail at, as on desktop: a few hours from
 *  now while that is still today, tomorrow morning, and the coming Monday
 *  unless that is tomorrow. */
internal fun reminderPresets(nowMillis: Long = currentTimeMillis()): List<ReminderPreset> {
    val now = localDateParts(nowMillis)
    val noon = epochSecondsForLocalDateTime(now.year, now.month, now.day, 12, 0)

    // Noon to noon crosses a clock change without leaving the day.
    fun morning(days: Int): Long {
        val date = localDateParts((noon + days * 86_400L) * 1000)
        return epochSecondsForLocalDateTime(date.year, date.month, date.day, 8, 0)
    }
    // A week on from a Monday itself.
    val toMonday = (8 - now.weekday) % 7
    return listOfNotNull(
        if (now.hour + 3 < 24) {
            ReminderPreset("scheduled.laterToday", epochSecondsForLocalDateTime(now.year, now.month, now.day, now.hour + 3, 0))
        } else {
            null
        },
        ReminderPreset("scheduled.tomorrowMorning", morning(1)),
        if (toMonday != 1) ReminderPreset("scheduled.mondayMorning", morning(if (toMonday == 0) 7 else toMonday)) else null,
    )
}
