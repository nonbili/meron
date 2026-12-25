package jp.nonbili.meron.ui

import androidx.compose.material3.SnackbarDuration
import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.MeronCore
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

/**
 * Replays spec/tasks.json, what every frontend's My Tasks says when a task is
 * ticked off or deleted, against [MeronMobileState] the way the Tasks screen
 * drives it. A notice is a snackbar, with an Undo action or without one.
 */
class TasksSpecTest {
    private val spec: JsonObject by lazy {
        // Gradle runs host tests from the module; walk up to the repository.
        val file =
            generateSequence(File("").absoluteFile) { it.parentFile }
                .map { File(it, "spec/tasks.json") }
                .first { it.exists() }
        Json.parseToJsonElement(file.readText()).jsonObject
    }

    private fun JsonObject.appliesToMobile() = (this["frontends"] as? JsonArray)?.any { it.jsonPrimitive.content == "mobile" } ?: true

    private fun JsonObject.titles(name: String) = getValue(name).jsonArray.map { it.jsonPrimitive.content }

    @Test
    fun replaysEveryScenarioForMobile() {
        val scenarios = spec.getValue("scenarios").jsonArray.map { it.jsonObject }
        var replayed = 0
        scenarios.forEach { scenario ->
            if (!scenario.appliesToMobile()) return@forEach
            runBlocking { replay(scenario) }
            replayed++
        }
        assertEquals(scenarios.count { it.appliesToMobile() }, replayed)
    }

    /** The replay dismisses each notice before the next step; here nothing does. */
    @Test
    fun aNewUndoReplacesTheOneOnScreen() {
        runBlocking {
            val core = TaskListCore(listOf("Call Ann", "Buy milk"), emptyList(), true)
            val state = testState(core, this)
            state.activeTaskListId = "list"
            state.loadTasks()
            state.setTaskDone("Call Ann", true)
            awaitState { state.snackbarHost.currentSnackbarData != null }
            val first = state.snackbarHost.currentSnackbarData
            state.setTaskDone("Buy milk", true)
            // Queued, the second would wait out the first's long timeout.
            awaitState { state.snackbarHost.currentSnackbarData.let { it != null && it !== first } }
            state.snackbarHost.currentSnackbarData!!.dismiss()
            delay(100)
            assertEquals(null, state.snackbarHost.currentSnackbarData, "no stale Undo left behind")
            coroutineContext.cancelChildren()
        }
    }

    @Test
    fun aNoticeWithoutUndoClearsTheUndoOnScreen() {
        runBlocking {
            val core = TaskListCore(listOf("Call Ann", "Buy milk"), emptyList(), undoable = false)
            val state = testState(core, this)
            state.activeTaskListId = "list"
            state.loadTasks()
            state.setTaskDone("Call Ann", true)
            awaitState { state.snackbarHost.currentSnackbarData != null }
            state.deleteTask("Buy milk")
            // Left up, its Undo would take back the tick, not the latest change.
            awaitState {
                state.snackbarHost.currentSnackbarData
                    ?.visuals
                    ?.message == "Task deleted"
            }
            assertEquals(
                null,
                state.snackbarHost.currentSnackbarData!!
                    .visuals.actionLabel,
                "no Undo",
            )
            coroutineContext.cancelChildren()
        }
    }

    @Test
    fun anEarlierTickAnsweringLastKeepsTheLatestUndo() {
        runBlocking {
            val core = TaskListCore(listOf("Call Ann", "Buy milk"), emptyList(), true)
            val state = testState(core, this)
            state.activeTaskListId = "list"
            state.loadTasks()
            val annHeld = CompletableDeferred<Unit>()
            core.hold = { command, id -> if (command == "tasks.setDone" && id == "Call Ann") annHeld.await() }
            val ann = launch(start = CoroutineStart.UNDISPATCHED) { state.setTaskDone("Call Ann", true) }
            state.setTaskDone("Buy milk", true)
            annHeld.complete(Unit)
            ann.join()
            awaitState { state.snackbarHost.currentSnackbarData != null }
            state.snackbarHost.currentSnackbarData!!.performAction()
            awaitState { core.undone }
            awaitState { state.openTitles() == listOf("Buy milk") }
            coroutineContext.cancelChildren()
        }
    }

    @Test
    fun anUndoReplacesAPlainNoticeOnScreen() {
        runBlocking {
            val core = TaskListCore(listOf("Call Ann"), emptyList(), true)
            val state = testState(core, this)
            state.activeTaskListId = "list"
            state.loadTasks()
            // As the app shows `status`: an error stays up until dismissed.
            launch { state.snackbarHost.showSnackbar("Could not sync", duration = SnackbarDuration.Indefinite) }
            awaitState { state.snackbarHost.currentSnackbarData != null }
            state.setTaskDone("Call Ann", true)
            awaitState {
                state.snackbarHost.currentSnackbarData
                    ?.visuals
                    ?.message == "Task completed"
            }
            coroutineContext.cancelChildren()
        }
    }

    @Test
    fun aPlainTaskNoticeReplacesAnotherSnackbarOnScreen() {
        runBlocking {
            val core = TaskListCore(listOf("Call Ann"), emptyList(), undoable = false)
            val state = testState(core, this)
            state.activeTaskListId = "list"
            state.loadTasks()
            // Say, a mail Undo left up when switching to Tasks.
            launch { state.snackbarHost.showSnackbar("Archived", actionLabel = "Undo", duration = SnackbarDuration.Indefinite) }
            awaitState { state.snackbarHost.currentSnackbarData != null }
            state.deleteTask("Call Ann")
            awaitState {
                state.snackbarHost.currentSnackbarData
                    ?.visuals
                    ?.message == "Task deleted"
            }
            coroutineContext.cancelChildren()
        }
    }

    @Test
    fun takingATaskBackClearsTheUndoOnScreen() {
        runBlocking {
            val core = TaskListCore(listOf("Call Ann"), listOf("Pay rent"), true)
            val state = testState(core, this)
            state.activeTaskListId = "list"
            state.loadTasks()
            state.setTaskDone("Call Ann", true)
            awaitState { state.snackbarHost.currentSnackbarData != null }
            state.setTaskDone("Pay rent", false)
            awaitState { state.snackbarHost.currentSnackbarData == null }
            coroutineContext.cancelChildren()
        }
    }

    private suspend fun CoroutineScope.replay(scenario: JsonObject) {
        val name = scenario.getValue("name").jsonPrimitive.content
        val start = scenario.getValue("start").jsonObject
        val core = TaskListCore(start.titles("open"), start.titles("completed"), scenario["undoable"]?.jsonPrimitive?.booleanOrNull ?: true)
        val state = testState(core, this)
        state.activeTaskListId = "list"
        state.loadTasks()
        assertEquals(start.titles("open"), state.openTitles(), "$name: start open")
        assertEquals(start.titles("completed"), state.completedTitles(), "$name: start completed")

        scenario.getValue("steps").jsonArray.forEachIndexed { index, element ->
            val step = element.jsonObject
            val action = step.getValue("do").jsonPrimitive.content
            val label = "$name, step ${index + 1} ($action)"
            val task = step["task"]?.jsonPrimitive?.content.orEmpty()
            val shown = state.snackbarHost.currentSnackbarData
            // Each step's notice is its own; Undo answers the one before.
            if (action != "undo") {
                shown?.dismiss()
                state.status = ""
            }
            when (action) {
                "tick" -> {
                    state.setTaskDone(task, true)
                }

                "untick" -> {
                    state.setTaskDone(task, false)
                }

                "delete" -> {
                    state.deleteTask(task)
                }

                "undo" -> {
                    // An untick earlier in the scenario also sets it.
                    core.undone = false
                    shown!!.performAction()
                    awaitState { state.snackbarHost.currentSnackbarData == null && core.undone }
                    core.undone = false
                }

                else -> {
                    error("unknown step $action")
                }
            }
            val notice = step["notice"]
            if (notice == null || notice is JsonNull) {
                awaitState { state.openTitles() == step.titles("open") && state.completedTitles() == step.titles("completed") }
                assertEquals(null, state.snackbarHost.currentSnackbarData, "$label: no notice")
                assertEquals("", state.status, "$label: no status")
            } else {
                val text =
                    notice.jsonObject
                        .getValue("text")
                        .jsonPrimitive.content
                val undo =
                    notice.jsonObject
                        .getValue("undo")
                        .jsonPrimitive.content
                        .toBoolean()
                awaitState { state.snackbarHost.currentSnackbarData != null }
                val visuals = state.snackbarHost.currentSnackbarData!!.visuals
                assertEquals(text, visuals.message, "$label: notice")
                assertEquals(undo, visuals.actionLabel != null, "$label: Undo")
            }
            assertEquals(step.titles("open"), state.openTitles(), "$label: open")
            assertEquals(step.titles("completed"), state.completedTitles(), "$label: completed")
        }
        state.snackbarHost.currentSnackbarData?.dismiss()
        coroutineContext.cancelChildren()
    }

    private fun MeronMobileState.openTitles() = tasks.filter { !it.done }.map { it.title }

    private fun MeronMobileState.completedTitles() = tasks.filter { it.done }.map { it.title }

    private suspend fun awaitState(reached: () -> Boolean) {
        withTimeout(5_000) {
            while (!reached()) delay(5)
        }
    }

    /**
     * A core holding one list, where a task keeps its place through every change.
     * Like the real one, it lists the open tasks first, then the completed ones,
     * most recently ticked first.
     */
    private class TaskListCore(
        open: List<String>,
        completed: List<String>,
        private val undoable: Boolean,
    ) : MeronCore {
        private data class Task(
            val title: String,
            val done: Boolean,
            val tickedAt: Int = 0,
        )

        // `start` lists the completed tasks most recent first.
        private var ticks = completed.size
        private var stored = open.map { Task(it, false) } + completed.mapIndexed { index, title -> Task(title, true, completed.size - index) }
        private val removed = mutableMapOf<String, Pair<Int, Task>>()
        var undone = false

        /** Runs after a command takes effect, before it answers. */
        var hold: suspend (command: String, taskId: String) -> Unit = { _, _ -> }

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String {
            val payload = Json.parseToJsonElement(payloadJson.ifBlank { "{}" }).jsonObject
            val id = payload["task_id"]?.jsonPrimitive?.content.orEmpty()
            return answer(command, id, payload).also { hold(command, id) }
        }

        // Two changes at once run on threads of their own.
        @Synchronized
        private fun answer(
            command: String,
            id: String,
            payload: JsonObject,
        ): String =
            when (command) {
                "tasks.lists" -> {
                    """{"lists":[{"id":"list","title":"Tasks"}],"default_list_id":"list"}"""
                }

                "tasks.items" -> {
                    items()
                }

                "tasks.setDone" -> {
                    val done =
                        payload
                            .getValue("done")
                            .jsonPrimitive.content
                            .toBoolean()
                    stored = stored.map { if (it.title == id) it.copy(done = done, tickedAt = if (done) ++ticks else 0) else it }
                    if (!done) undone = true
                    "{}"
                }

                "tasks.delete" -> {
                    val at = stored.indexOfFirst { it.title == id }
                    removed[id] = at to stored[at]
                    stored = stored.filterNot { it.title == id }
                    if (undoable) """{"ok":true,"restore":{"task_id":${JsonPrimitive(id)}}}""" else """{"ok":true,"restore":null}"""
                }

                "tasks.restore" -> {
                    val key =
                        payload
                            .getValue("restore")
                            .jsonObject
                            .getValue("task_id")
                            .jsonPrimitive.content
                    val (at, task) = removed.getValue(key)
                    stored = stored.take(at) + task + stored.drop(at)
                    undone = true
                    """{"ok":true,"restored":1}"""
                }

                else -> {
                    "{}"
                }
            }

        private fun items(): String =
            buildJsonObject {
                put("list_id", "list")
                put(
                    "tasks",
                    buildJsonArray {
                        (stored.filter { !it.done } + stored.filter { it.done }.sortedByDescending { it.tickedAt }).forEach { task ->
                            add(
                                buildJsonObject {
                                    put("id", task.title)
                                    put("list_id", "list")
                                    put("title", task.title)
                                    put("done", task.done)
                                },
                            )
                        }
                    },
                )
            }.toString()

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
            prefs = MemoryPreferences(),
            kanbanPrefs = MemoryPreferences(),
            services = NoopPlatformServices(),
            locale = NoopLocaleController(),
            mobileHost = DefaultMobileHost(),
            settingsMirror = SettingsMirror(core, MemoryPreferences()) { true },
        )

    private class MemoryPreferences : AppPreferences {
        private val values = mutableMapOf<String, Any>()

        override fun getString(
            key: String,
            default: String,
        ): String = values[key] as? String ?: default

        override fun putString(
            key: String,
            value: String,
        ) {
            values[key] = value
        }

        override fun getBoolean(
            key: String,
            default: Boolean,
        ): Boolean = values[key] as? Boolean ?: default

        override fun putBoolean(
            key: String,
            value: Boolean,
        ) {
            values[key] = value
        }

        override fun getInt(
            key: String,
            default: Int,
        ): Int = values[key] as? Int ?: default

        override fun putInt(
            key: String,
            value: Int,
        ) {
            values[key] = value
        }

        @Suppress("UNCHECKED_CAST")
        override fun getStringSet(
            key: String,
            default: Set<String>,
        ): Set<String> = values[key] as? Set<String> ?: default

        override fun putStringSet(
            key: String,
            value: Set<String>,
        ) {
            values[key] = value
        }

        override fun remove(key: String) {
            values.remove(key)
        }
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
