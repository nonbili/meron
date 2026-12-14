package jp.nonbili.meron.ui

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

/**
 * Replays spec/long-message-fold.json, the scenarios every frontend's fold
 * follows, against [LongBodyFold] the way the bubbles drive it: the quote's
 * state in [QuoteFoldMemory], a sent reply's server copy through [SentCopyKeys].
 */
class LongMessageFoldSpecTest {
    private val spec: JsonObject by lazy {
        // Gradle runs host tests from the module; walk up to the repository.
        val file =
            generateSequence(File("").absoluteFile) { it.parentFile }
                .map { File(it, "spec/long-message-fold.json") }
                .first { it.exists() }
        Json.parseToJsonElement(file.readText()).jsonObject
    }

    private fun JsonObject.string(name: String) = this[name]?.jsonPrimitive?.contentOrNull

    private fun JsonObject.appliesToMobile() = (this["frontends"] as? JsonArray)?.any { it.jsonPrimitive.content == "mobile" } ?: true

    @Test
    fun replaysEveryScenarioForMobile() {
        val scenarios = spec.getValue("scenarios").jsonArray.map { it.jsonObject }
        var replayed = 0
        scenarios.forEachIndexed { index, scenario ->
            if (!scenario.appliesToMobile()) return@forEachIndexed
            replay("spec-$index", scenario)
            replayed++
        }
        // The spec's desktop-only scenarios are the only ones left out.
        assertEquals(scenarios.count { it.appliesToMobile() }, replayed)
    }

    private fun replay(
        id: String,
        scenario: JsonObject,
    ) {
        val name = scenario.string("name")
        val mail = scenario.getValue("mail").jsonObject
        val answerLong = mail.string("answer") == "long"
        val quoteLong = mail.string("quote") == "long"
        var bubbleId = id
        var key = SentCopyKeys.keyFor(bubbleId)
        if (mail["quoteOpen"]?.jsonPrimitive?.booleanOrNull == true) QuoteFoldMemory.setOpen(key, true)
        var searching = false

        fun bubble() =
            LongBodyFold(key).also { fold ->
                fold.quoteCloser = { QuoteFoldMemory.setOpen(key, false) }
            }
        var fold = bubble()

        fun check(
            expected: JsonObject,
            label: String,
        ) {
            val quoteOpen = QuoteFoldMemory.isOpen(key)
            val long = answerLong || (quoteLong && quoteOpen)
            expected.string("body")?.let {
                val body =
                    when {
                        fold.folded(long, searching) -> "folded"
                        fold.open && long -> "open"
                        else -> "whole"
                    }
                assertEquals("$name, $label: body $it", "$name, $label: body $body")
            }
            expected.string("quote")?.let {
                val quote = if (quoteOpen) "open" else "closed"
                assertEquals("$name, $label: quote $it", "$name, $label: quote $quote")
            }
        }

        check(scenario.getValue("start").jsonObject, "start")
        scenario.getValue("steps").jsonArray.map { it.jsonObject }.filter { it.appliesToMobile() }.forEachIndexed { index, step ->
            val action = step.string("do")
            when (action) {
                "more" -> {
                    fold.more()
                }

                "less" -> {
                    fold.less(searching)
                }

                "quote" -> {
                    val open = !QuoteFoldMemory.isOpen(key)
                    if (open) fold.quoteOpened()
                    QuoteFoldMemory.setOpen(key, open)
                }

                // Mobile's search steps from message to message: it only
                // arrives when it was elsewhere.
                "search" -> {
                    if (!searching) {
                        searching = true
                        LongBodyFoldMemory.searchMoved()
                        fold.searchArrived()
                    }
                }

                "searchAway", "searchEnd" -> {
                    searching = false
                    LongBodyFoldMemory.searchMoved()
                }

                "sentCopy" -> {
                    val copyId = "$bubbleId-copy"
                    SentCopyKeys.record(copyId, bubbleId)
                    bubbleId = copyId
                    key = SentCopyKeys.keyFor(bubbleId)
                    fold = bubble()
                }

                else -> {
                    error("unknown step $action")
                }
            }
            check(step, "step $index ($action)")
        }
    }
}
