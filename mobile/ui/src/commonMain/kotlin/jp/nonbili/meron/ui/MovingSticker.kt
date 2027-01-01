package jp.nonbili.meron.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import jp.nonbili.meron.shared.protocol.ChatMedia
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.io.encoding.Base64
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TimeSource

internal enum class StickerMotion { DRAWING, VIDEO }

/** How a sticker moves, if it does. Telegram has both kinds. */
internal val ChatMedia.motion: StickerMotion?
    get() =
        when {
            kind != "sticker" -> null

            // The second is what bridges to Matrix call them.
            mime == "application/x-tgsticker" || mime == "video/lottie+json" -> StickerMotion.DRAWING

            mime == "video/webm" || mime == "video/mp4" -> StickerMotion.VIDEO

            else -> null
        }

/** Whether the device was asked for less motion: then a tap starts them. */
@Composable
internal expect fun prefersStill(): Boolean

/** Plays [page] (see [videoStickerPage]), with nothing behind it. Takes no
 *  touches. */
@Composable
internal expect fun VideoStickerView(
    page: String,
    moves: Boolean,
    onFail: () -> Unit,
    modifier: Modifier,
)

/** More than any picture takes to draw, on a slow phone too. */
private val longestDraw = 10.seconds

/** No more often than this: 30 times a second. */
private val betweenDraws = 33.milliseconds

/** Outlives what is shown: a drawing that has begun can't be stopped, only no
 *  longer waited for. */
private val drawers = CoroutineScope(SupervisorJob() + ioDispatcher.limitedParallelism(3))

/** A sticker that moves, for as long as it is seen. [onFail] hears that it
 *  can't be shown here. */
@Composable
internal fun MovingSticker(
    motion: StickerMotion,
    media: ChatMedia,
    name: String,
    still: Boolean,
    onFail: () -> Unit,
    load: suspend () -> ByteArray?,
) {
    val lifecycle by LocalLifecycleOwner.current.lifecycle.currentStateFlow
        .collectAsState()
    val moves = !still && lifecycle.isAtLeast(Lifecycle.State.RESUMED)
    when (motion) {
        StickerMotion.DRAWING -> DrawnSticker(name, moves, onFail, load)
        StickerMotion.VIDEO -> VideoSticker(media.mime, moves, onFail, load)
    }
}

@Composable
private fun DrawnSticker(
    name: String,
    moves: Boolean,
    onFail: () -> Unit,
    load: suspend () -> ByteArray?,
) {
    val latestOnFail by rememberUpdatedState(onFail)
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val width = constraints.maxWidth
        val height = constraints.maxHeight
        val player by produceState<StickerPlayer?>(null) {
            value = load()?.let { StickerPlayer.open(it) }
            if (value == null) latestOnFail()
        }
        var shown by remember { mutableStateOf<ImageBitmap?>(null) }
        LaunchedEffect(player, moves, width, height) {
            val playing = player ?: return@LaunchedEffect
            if (width <= 0 || height <= 0) return@LaunchedEffect
            do {
                val begun = TimeSource.Monotonic.markNow()
                shown = playing.draw(width, height) ?: return@LaunchedEffect latestOnFail()
                if (!moves) break
                delay(betweenDraws - begun.elapsedNow())
                playing.advance(begun.elapsedNow().inWholeMilliseconds)
            } while (true)
        }
        shown?.let { Image(it, contentDescription = name, contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize()) }
    }
}

/** A drawing and how far it has come. */
private class StickerPlayer(
    private val drawing: StickerDrawing,
) {
    private val turn = Mutex()
    private val length = (drawing.seconds * 1000).toLong().coerceAtLeast(1)
    private var at = 0L

    fun advance(ms: Long) {
        at = (at + ms) % length
    }

    /** Null if it can't be drawn. */
    suspend fun draw(
        width: Int,
        height: Int,
    ): ImageBitmap? {
        val progress = at.toFloat() / length
        return inTime { turn.withLock { drawing.draw(progress, width, height) } }
    }

    companion object {
        suspend fun open(file: ByteArray): StickerPlayer? =
            inTime {
                val drawing = openStickerDrawing(stickerDrawingJson(file))
                require(drawing.seconds.isFinite() && drawing.seconds > 0) { "The sticker has no length" }
                StickerPlayer(drawing)
            }

        private suspend fun <T> inTime(work: suspend () -> T): T? {
            val result =
                drawers.async {
                    runCatching { work() }.onFailure { Log.w("Meron", "couldn't draw a sticker", it) }.getOrNull()
                }
            return withTimeoutOrNull(longestDraw) { result.await() }
        }
    }
}

@Composable
private fun VideoSticker(
    mime: String,
    moves: Boolean,
    onFail: () -> Unit,
    load: suspend () -> ByteArray?,
) {
    val latestOnFail by rememberUpdatedState(onFail)
    val page by produceState<String?>(null) {
        value = load()?.takeIf { it.size <= FETCHED_UNASKED }?.let { videoStickerPage(it, mime) }
        if (value == null) latestOnFail()
    }
    page?.let { VideoStickerView(it, moves, { latestOnFail() }, Modifier.fillMaxSize()) }
}

/** What [videoStickerPage] is told to play or to stop with. */
internal fun videoStickerScript(moves: Boolean) = "window.meronPlay && window.meronPlay($moves); true"

/**
 * A page that is only the sticker, without sound, and can fetch nothing. The
 * system's own players know no transparency (Android) or no WebM (iOS); web
 * views do. Calls `meronStickerFailed` if it can't be played, which the view
 * provides.
 */
internal fun videoStickerPage(
    file: ByteArray,
    mime: String,
): String {
    val type = if (mime == "video/mp4") mime else "video/webm"
    return """
<!doctype html>
<html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; media-src blob:; style-src 'unsafe-inline'; script-src 'unsafe-inline'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>html,body{margin:0;height:100%;overflow:hidden;background:transparent}video{display:block;width:100%;height:100%;object-fit:contain}</style>
</head><body><video muted loop playsinline preload="auto" disablepictureinpicture disableremoteplayback></video><script>
var video = document.querySelector('video'), moves = false;
video.onerror = function () { meronStickerFailed(); };
window.meronPlay = function (on) { moves = on; if (on) { var p = video.play(); if (p) p.catch(function () {}); } else video.pause(); };
video.onloadeddata = function () { window.meronPlay(moves); };
var bytes = Uint8Array.from(atob('${Base64.encode(file)}'), function (c) { return c.charCodeAt(0); });
video.src = URL.createObjectURL(new Blob([bytes], { type: '$type' }));
</script></body></html>
""".trim()
}
