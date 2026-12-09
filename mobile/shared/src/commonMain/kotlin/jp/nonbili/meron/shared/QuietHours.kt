package jp.nonbili.meron.shared

/** Settings row the core reads (meron-core/src/quiet_hours.rs). This device only. */
const val QUIET_HOURS_SETTING_KEY = "quiet_hours"

/**
 * A daily range, in local times, during which new mail raises no notification.
 * The setting holds a list of them, each switched on or off on its own; the
 * core marks an arrival inside any enabled one `quiet`, and mail still syncs.
 * A range whose start is later than its end runs past midnight.
 */
data class QuietRange(
    val enabled: Boolean = true,
    /** Minutes after local midnight. */
    val start: Int = 22 * 60,
    val end: Int = 7 * 60,
) {
    fun toJson(): String =
        jsonObject(
            "enabled" to enabled.toString(),
            "start" to formatQuietHoursTime(start).jsonString(),
            "end" to formatQuietHoursTime(end).jsonString(),
        )
}

/** The stored spelling of the whole list. */
fun List<QuietRange>.quietHoursJson(): String = joinToString(separator = ",", prefix = "[", postfix = "]") { it.toJson() }

/** "HH:MM" for minutes after midnight, the stored spelling. */
fun formatQuietHoursTime(minutes: Int): String {
    val clamped = minutes.mod(24 * 60)
    return "${(clamped / 60).toString().padStart(2, '0')}:${(clamped % 60).toString().padStart(2, '0')}"
}

/** Minutes after midnight for an exact stored "HH:MM", or null otherwise: the
 *  same spelling the core accepts. */
fun parseQuietHoursTime(text: String): Int? {
    if (text.length != 5 || text[2] != ':') return null
    val digits = listOf(text[0], text[1], text[3], text[4])
    if (!digits.all { it in '0'..'9' }) return null
    val (h1, h2, m1, m2) = digits.map { it - '0' }
    val hours = h1 * 10 + h2
    val minutes = m1 * 10 + m2
    return if (hours in 0..23 && minutes in 0..59) hours * 60 + minutes else null
}
