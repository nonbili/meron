package jp.nonbili.meron.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asComposeImageBitmap
import androidx.compose.ui.viewinterop.UIKitInteropProperties
import androidx.compose.ui.viewinterop.UIKitView
import kotlinx.cinterop.ExperimentalForeignApi
import kotlinx.cinterop.addressOf
import kotlinx.cinterop.alloc
import kotlinx.cinterop.convert
import kotlinx.cinterop.memScoped
import kotlinx.cinterop.ptr
import kotlinx.cinterop.reinterpret
import kotlinx.cinterop.sizeOf
import kotlinx.cinterop.usePinned
import org.jetbrains.skia.Bitmap
import org.jetbrains.skia.Canvas
import org.jetbrains.skia.Rect
import org.jetbrains.skia.skottie.Animation
import platform.CoreGraphics.CGRectMake
import platform.UIKit.UIAccessibilityIsReduceMotionEnabled
import platform.UIKit.UIColor
import platform.WebKit.WKAudiovisualMediaTypeNone
import platform.WebKit.WKNavigation
import platform.WebKit.WKNavigationDelegateProtocol
import platform.WebKit.WKScriptMessage
import platform.WebKit.WKScriptMessageHandlerProtocol
import platform.WebKit.WKUserContentController
import platform.WebKit.WKWebView
import platform.WebKit.WKWebViewConfiguration
import platform.darwin.NSObject
import platform.zlib.ZLIB_VERSION
import platform.zlib.Z_NO_FLUSH
import platform.zlib.Z_OK
import platform.zlib.Z_STREAM_END
import platform.zlib.inflate
import platform.zlib.inflateEnd
import platform.zlib.inflateInit2_
import platform.zlib.z_stream

/** Skia's own player, which Compose brings along. */
internal actual fun openStickerDrawing(json: String): StickerDrawing = SkottieStickerDrawing(Animation.makeFromString(json))

private class SkottieStickerDrawing(
    private val animation: Animation,
) : StickerDrawing {
    override val seconds = animation.duration.toDouble()

    // The one on the screen may still be being read, on another thread.
    private val pictures = arrayOfNulls<Bitmap>(3)
    private var next = 0

    override fun draw(
        progress: Float,
        width: Int,
        height: Int,
    ): ImageBitmap {
        val picture =
            pictures[next]?.takeIf { it.width == width && it.height == height }
                ?: Bitmap().also {
                    check(it.allocN32Pixels(width, height)) { "No room for a sticker" }
                    pictures[next] = it
                }
        next = (next + 1) % pictures.size
        picture.erase(0)
        animation.seek(progress)
        val canvas = Canvas(picture)
        try {
            animation.render(canvas, Rect.makeWH(width.toFloat(), height.toFloat()))
        } finally {
            canvas.close()
        }
        picture.notifyPixelsChanged()
        return picture.asComposeImageBitmap()
    }
}

/** What zlib is told to look for: gzip's own header, and the largest window. */
private const val GZIP_WINDOW = 15 + 16

@OptIn(ExperimentalForeignApi::class)
internal actual fun gunzip(
    bytes: ByteArray,
    limit: Int,
): ByteArray =
    memScoped {
        val stream = alloc<z_stream>()
        check(inflateInit2_(stream.ptr, GZIP_WINDOW, ZLIB_VERSION, sizeOf<z_stream>().convert()) == Z_OK) { "No zlib" }
        try {
            var out = ByteArray(minOf(limit, maxOf(64 * 1024, bytes.size * 8)))
            var size = 0
            bytes.usePinned { input ->
                stream.next_in = input.addressOf(0).reinterpret()
                stream.avail_in = bytes.size.convert()
                while (true) {
                    if (size == out.size) {
                        require(size < limit) { "More than $limit bytes" }
                        out = out.copyOf(minOf(limit, size * 2))
                    }
                    val result =
                        out.usePinned { output ->
                            stream.next_out = output.addressOf(size).reinterpret()
                            stream.avail_out = (out.size - size).convert()
                            inflate(stream.ptr, Z_NO_FLUSH)
                        }
                    size = out.size - stream.avail_out.toInt()
                    if (result == Z_STREAM_END) break
                    require(result == Z_OK) { "Not gzip" }
                }
            }
            out.copyOf(size)
        } finally {
            inflateEnd(stream.ptr)
        }
    }

@Composable
internal actual fun prefersStill(): Boolean = remember { UIAccessibilityIsReduceMotionEnabled() }

@OptIn(ExperimentalForeignApi::class, ExperimentalComposeUiApi::class)
@Composable
internal actual fun VideoStickerView(
    page: String,
    moves: Boolean,
    onFail: () -> Unit,
    modifier: Modifier,
) {
    val latestOnFail = rememberUpdatedState(onFail)
    // Held here because a web view doesn't retain its delegate.
    val state = remember { StickerPageState { latestOnFail.value() } }
    UIKitView(
        modifier = modifier,
        factory = {
            val config = WKWebViewConfiguration()
            config.allowsInlineMediaPlayback = true
            config.mediaTypesRequiringUserActionForPlayback = WKAudiovisualMediaTypeNone
            config.userContentController.addScriptMessageHandler(StickerFailedHandler { latestOnFail.value() }, name = "meronSticker")
            WKWebView(frame = CGRectMake(0.0, 0.0, 0.0, 0.0), configuration = config).apply {
                navigationDelegate = state
                scrollView.scrollEnabled = false
                setOpaque(false)
                backgroundColor = UIColor.clearColor
                scrollView.backgroundColor = UIColor.clearColor
                val failed =
                    "<head><script>function meronStickerFailed() { webkit.messageHandlers.meronSticker.postMessage(true); }</script>"
                loadHTMLString(page.replace("<head>", failed), baseURL = null)
            }
        },
        update = {
            state.moves = moves
            it.evaluateJavaScript(videoStickerScript(moves), null)
        },
        onRelease = { it.configuration.userContentController.removeScriptMessageHandlerForName("meronSticker") },
        // Every touch is for what it lies in. Laid over the rest, or else the
        // window shows through it in place of the message.
        properties = UIKitInteropProperties(interactionMode = null, isNativeAccessibilityEnabled = false, placedAsOverlay = true),
    )
}

@OptIn(ExperimentalForeignApi::class)
private class StickerPageState(
    private val onFail: () -> Unit,
) : NSObject(),
    WKNavigationDelegateProtocol {
    var moves = false

    override fun webView(
        webView: WKWebView,
        didFinishNavigation: WKNavigation?,
    ) {
        webView.evaluateJavaScript(videoStickerScript(moves), null)
    }

    override fun webViewWebContentProcessDidTerminate(webView: WKWebView) = onFail()
}

private class StickerFailedHandler(
    private val onFail: () -> Unit,
) : NSObject(),
    WKScriptMessageHandlerProtocol {
    override fun userContentController(
        userContentController: WKUserContentController,
        didReceiveScriptMessage: WKScriptMessage,
    ) = onFail()
}
