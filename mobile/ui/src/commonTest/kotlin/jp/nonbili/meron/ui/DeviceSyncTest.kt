package jp.nonbili.meron.ui

import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlin.io.encoding.Base64
import kotlin.io.encoding.ExperimentalEncodingApi
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class DeviceSyncTest {
    @Test
    fun statusShowsRelativeTimeAndPrefersRemovalAndWebDavErrors() {
        val now = 180_000L
        val synced = DeviceSyncStatus(enabled = true, lastSyncMs = 60_000L)
        assertEquals("Not synced yet", DeviceSyncStatus().line(now, "en"))
        assertEquals("Synced 2 min ago", synced.line(now, "en"))
        assertEquals("Synced just now", synced.copy(lastSyncMs = now + 1).line(now, "en"))
        assertEquals("Waiting for Study", synced.copy(waiting = true, waitingFor = "Study").line(now, "en"))
        assertEquals("Waiting for confirmation", synced.copy(waiting = true).line(now, "en"))
        val failure = synced.copy(lastError = "connection error", errorKind = "unreachable")
        assertEquals("Can't reach the WebDAV server", failure.line(now, "en"))
        assertEquals("WebDAV sign-in failed", failure.copy(errorKind = "auth").line(now, "en"))
        assertEquals("This device was removed from the sync group.", failure.copy(removed = true).line(now, "en"))
    }

    @Test
    fun warningsUseEffectiveChoicesAndIgnorePendingDevices() {
        val pinned = JsonObject(mapOf("tasks" to JsonPrimitive(false), "pgp_own" to JsonPrimitive(true), "openpgp" to JsonPrimitive(false)))
        val defaults = JsonObject(emptyMap())
        val devices =
            listOf(
                SyncDevice("local", "Study", "desktop", true, choices = defaults, pending = false),
                SyncDevice("phone", "Phone", "mobile", false, choices = defaults, pending = false),
                SyncDevice("tablet", "Tablet", "mobile", false, choices = defaults, pending = false),
                SyncDevice("pending", "Pending", "mobile", false, choices = pinned, pending = true),
            )
        assertEquals(
            listOf("Tasks only sync between Phone and Tablet.", "OpenPGP only sync between Phone and Tablet."),
            syncChoiceWarnings(devices, pinned, "en"),
        )
        assertEquals(emptyList(), syncChoiceWarnings(devices, defaults, "en"))
        assertEquals(
            listOf("Tasks is only enabled on Phone.", "OpenPGP is only enabled on Phone."),
            syncChoiceWarnings(devices.take(2), pinned, "en"),
        )
    }

    @OptIn(ExperimentalEncodingApi::class)
    @Test
    fun joinCodePrefillsWebDavAndDetectsPasswordAndFolder() {
        fun code(json: String): String = "meron1-" + Base64.UrlSafe.withPadding(Base64.PaddingOption.ABSENT).encode(json.encodeToByteArray())

        val location = """{"type":"webdav","url":"https://dav.example.test/storage","username":"félicité"}"""
        val expected = SyncJoinLocation.WebDav("https://dav.example.test/storage", "félicité", false)
        assertEquals(expected, syncJoinLocation("  ${code("""{"location":$location}""")}\n"))
        assertEquals(expected.copy(includesPassword = true), syncJoinLocation(code("""{"location":$location,"password":"fictional"}""")))
        assertEquals(SyncJoinLocation.Folder, syncJoinLocation(code("""{"location":{"type":"folder"}}""")))
        assertNull(syncJoinLocation(code("""{"location":{"type":"webdav","url":42,"username":""}}""")))
        assertNull(syncJoinLocation("meron1-invalid!"))
        assertNull(syncJoinLocation("meron1-" + "A".repeat(16_385)))
    }
}
