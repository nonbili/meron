package jp.nonbili.meron.ui

/** Opus always counts in these. */
private const val OPUS_RATE = 48_000
private const val OGG_PAGE_HEADER = 27
private const val OPUS_HEAD = 19

private class OggPackets(
    val packets: List<ByteArray>,
    /** Where the last page says the sound ends, in samples. */
    val end: Long,
)

/** The packets of the first stream in an Ogg file, or null if it is none. What
 *  a file that was cut short ends with is left out. */
private fun oggPackets(bytes: ByteArray): OggPackets? {
    fun byte(at: Int) = bytes[at].toInt() and 0xff

    fun isPage(at: Int) = at + OGG_PAGE_HEADER <= bytes.size && bytes.decodeToString(at, at + 4) == "OggS"

    if (!isPage(0)) return null
    val packets = mutableListOf<ByteArray>()
    var begun = ByteArray(0)
    var end = 0L
    var at = 0
    while (isPage(at)) {
        val segments = byte(at + 26)
        val body = at + OGG_PAGE_HEADER + segments
        if (body > bytes.size) break
        val sizes = (0 until segments).map { byte(at + OGG_PAGE_HEADER + it) }
        val next = body + sizes.sum()
        if (next > bytes.size) break
        // Another stream is none of this one's business.
        if ((14 until 18).all { bytes[at + it] == bytes[it] }) {
            val granule = (7 downTo 0).fold(0L) { sum, index -> (sum shl 8) or byte(at + 6 + index).toLong() }
            // -1 on a page that no packet ends on.
            if (granule >= 0) end = granule
            var start = body
            var size = 0
            for (segment in sizes) {
                size += segment
                // A full segment goes on in the next one.
                if (segment == 255) continue
                packets += begun + bytes.copyOfRange(start, start + size)
                begun = ByteArray(0)
                start += size
                size = 0
            }
            if (size > 0) begun += bytes.copyOfRange(start, start + size)
        }
        at = next
    }
    return OggPackets(packets, end)
}

/** How many samples an Opus packet holds, as RFC 6716 (3.1) has it. */
private fun opusSamples(packet: ByteArray): Int {
    if (packet.isEmpty()) return 0
    val toc = packet[0].toInt() and 0xff
    val config = toc shr 3
    val frame =
        when {
            config < 12 -> listOf(480, 960, 1920, 2880)[config and 3]
            config < 16 -> listOf(480, 960)[config and 1]
            else -> 120 shl (config and 3)
        }
    val frames =
        when (toc and 3) {
            0 -> 1
            3 -> if (packet.size > 1) packet[1].toInt() and 0x3f else 0
            else -> 2
        }
    return frame * frames
}

private class BigEndian {
    private val parts = mutableListOf<ByteArray>()

    fun text(value: String) = apply { parts += value.encodeToByteArray() }

    fun number(
        value: Long,
        bytes: Int,
    ) = apply { parts += ByteArray(bytes) { (value shr (8 * (bytes - 1 - it))).toByte() } }

    /** Seven bits to a byte, all but the last marked. */
    fun packed(value: Int) =
        apply {
            val sevens =
                generateSequence(value) { it shr 7 }
                    .takeWhile { it > 0 }
                    .map { it and 0x7f }
                    .toList()
                    .ifEmpty { listOf(0) }
            parts += ByteArray(sevens.size) { index -> (sevens[sevens.size - 1 - index] or if (index < sevens.size - 1) 0x80 else 0).toByte() }
        }

    fun all(values: List<ByteArray>) = apply { parts += values }

    fun bytes(): ByteArray {
        val all = ByteArray(parts.sumOf { it.size })
        var at = 0
        for (part in parts) {
            part.copyInto(all, at)
            at += part.size
        }
        return all
    }
}

/** The same Opus sound in Apple's container (CAF), as iOS before 18.4 plays
 *  Opus but doesn't know Ogg. Voice messages often are such files. Null if this
 *  isn't one. */
internal fun oggOpusToCaf(bytes: ByteArray): ByteArray? {
    val ogg = oggPackets(bytes) ?: return null
    val head = ogg.packets.firstOrNull() ?: return null
    if (head.size < OPUS_HEAD || head.decodeToString(0, 8) != "OpusHead") return null
    val channels = head[9].toInt() and 0xff
    // More than two are several streams, which CAF has no way to say.
    if (channels !in 1..2) return null
    val priming = (head[10].toInt() and 0xff) or ((head[11].toInt() and 0xff) shl 8)
    // The second one names the title and such.
    val packets = ogg.packets.drop(2).filter { opusSamples(it) > 0 }
    if (packets.isEmpty()) return null
    val lengths = packets.map(::opusSamples)
    val total = lengths.sumOf { it.toLong() }
    val valid = (ogg.end.takeIf { it in (priming + 1)..total } ?: total) - priming
    if (valid <= 0) return null
    // 0 has each packet say for itself.
    val same = lengths.distinct().singleOrNull() ?: 0

    val table =
        BigEndian()
            .number(packets.size.toLong(), 8)
            .number(valid, 8)
            .number(priming.toLong(), 4)
            .number(total - priming - valid, 4)
            .apply {
                packets.forEachIndexed { index, packet ->
                    packed(packet.size)
                    if (same == 0) packed(lengths[index])
                }
            }.bytes()
    return BigEndian()
        .text("caff")
        .number(1, 2)
        .number(0, 2)
        .text("desc")
        .number(32, 8)
        .number(OPUS_RATE.toDouble().toRawBits(), 8)
        .text("opus")
        .number(0, 4)
        .number(0, 4)
        .number(same.toLong(), 4)
        .number(channels.toLong(), 4)
        .number(0, 4)
        .text("pakt")
        .number(table.size.toLong(), 8)
        .all(listOf(table))
        .text("data")
        .number(4L + packets.sumOf { it.size }, 8)
        .number(0, 4)
        .all(packets)
        .bytes()
}
