package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.MeronCore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.delay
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
 * drives it. A notice with Undo is the snackbar; one without is the status line.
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
                assertEquals(null, state.snackbarHost.currentSnackbarData, "$label: no Undo notice")
                assertEquals("", state.status, "$label: no notice")
            } else {
                val text =
                    notice.jsonObject
                        .getValue("text")
                        .jsonPrimitive.content
                if (notice.jsonObject
                        .getValue("undo")
                        .jsonPrimitive.content
                        .toBoolean()
                ) {
                    awaitState { state.snackbarHost.currentSnackbarData != null }
                    assertEquals(
                        text,
                        state.snackbarHost.currentSnackbarData
                            ?.visuals
                            ?.message,
                        "$label: notice",
                    )
                } else {
                    assertEquals(null, state.snackbarHost.currentSnackbarData, "$label: no Undo")
                    assertEquals(text, state.status, "$label: notice")
                }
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

    /** A core holding one list, where a task keeps its place through every change. */
    private class TaskListCore(
        open: List<String>,
        completed: List<String>,
        private val undoable: Boolean,
    ) : MeronCore {
        private data class Task(
            val title: String,
            val done: Boolean,
        )

        private var stored = open.map { Task(it, false) } + completed.map { Task(it, true) }
        private val removed = mutableMapOf<String, Pair<Int, Task>>()
        var undone = false

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String {
            val payload = Json.parseToJsonElement(payloadJson.ifBlank { "{}" }).jsonObject
            val id = payload["task_id"]?.jsonPrimitive?.content.orEmpty()
            return when (command) {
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
                    stored = stored.map { if (it.title == id) it.copy(done = done) else it }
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
        }

        private fun items(): String =
            buildJsonObject {
                put("list_id", "list")
                put(
                    "tasks",
                    buildJsonArray {
                        stored.forEach { task ->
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
