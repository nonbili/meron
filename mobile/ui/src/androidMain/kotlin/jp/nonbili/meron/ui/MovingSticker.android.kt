package jp.nonbili.meron.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.provider.Settings
import android.view.MotionEvent
import android.view.ViewGroup
import android.webkit.JavascriptInterface
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebChromeClient
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.viewinterop.AndroidView
import com.airbnb.lottie.LottieComposition
import com.airbnb.lottie.LottieCompositionFactory
import com.airbnb.lottie.LottieDrawable
import com.airbnb.lottie.RenderMode
import java.io.ByteArrayOutputStream
import java.util.zip.GZIPInputStream

internal actual fun openStickerDrawing(json: String): StickerDrawing {
    val result = LottieCompositionFactory.fromJsonStringSync(json, null)
    return LottieStickerDrawing(result.value ?: throw IllegalArgumentException("Not a drawing", result.exception))
}

private class LottieStickerDrawing(
    composition: LottieComposition,
) : StickerDrawing {
    override val seconds = composition.duration / 1000.0

    private val drawable =
        LottieDrawable().apply {
            // Straight onto the bitmap, rather than by way of one of its own.
            renderMode = RenderMode.HARDWARE
            this.composition = composition
        }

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
                ?: Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888).also { pictures[next] = it }
        next = (next + 1) % pictures.size
        picture.eraseColor(Color.TRANSPARENT)
        drawable.setBounds(0, 0, width, height)
        drawable.progress = progress
        drawable.draw(Canvas(picture))
        return picture.asImageBitmap()
    }
}

internal actual fun gunzip(
    bytes: ByteArray,
    limit: Int,
): ByteArray =
    GZIPInputStream(bytes.inputStream()).use { input ->
        val out = ByteArrayOutputStream()
        val part = ByteArray(64 * 1024)
        while (true) {
            val read = input.read(part)
            if (read < 0) break
            require(out.size() + read <= limit) { "More than $limit bytes" }
            out.write(part, 0, read)
        }
        out.toByteArray()
    }

@Composable
internal actual fun prefersStill(): Boolean {
    val context = LocalContext.current
    return remember { Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }
}

@SuppressLint("SetJavaScriptEnabled")
@Composable
internal actual fun VideoStickerView(
    page: String,
    moves: Boolean,
    onFail: () -> Unit,
    modifier: Modifier,
) {
    val latestOnFail = rememberUpdatedState(onFail)
    AndroidView(
        modifier = modifier,
        factory = { context ->
            StickerWebView(context).apply {
                // Otherwise a page's percents of the height come to nothing.
                layoutParams = ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
                setBackgroundColor(Color.TRANSPARENT)
                isVerticalScrollBarEnabled = false
                isHorizontalScrollBarEnabled = false
                settings.javaScriptEnabled = true
                settings.mediaPlaybackRequiresUserGesture = false
                settings.blockNetworkLoads = true
                settings.allowFileAccess = false
                settings.allowContentAccess = false
                webChromeClient =
                    object : WebChromeClient() {
                        // In place of a grey play button, until it starts.
                        override fun getDefaultVideoPoster(): Bitmap = Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888)
                    }
                webViewClient =
                    object : WebViewClient() {
                        override fun onPageFinished(
                            view: WebView,
                            url: String?,
                        ) = tell()

                        // Not handled, Android ends the app along with the page.
                        override fun onRenderProcessGone(
                            view: WebView?,
                            detail: RenderProcessGoneDetail?,
                        ): Boolean {
                            latestOnFail.value()
                            return true
                        }
                    }
                addJavascriptInterface(
                    object {
                        @JavascriptInterface
                        fun failed() {
                            post { latestOnFail.value() }
                        }
                    },
                    "MeronSticker",
                )
                loadDataWithBaseURL(
                    MAIL_WEB_VIEW_ORIGIN,
                    page.replace("<head>", "<head><script>function meronStickerFailed() { MeronSticker.failed(); }</script>"),
                    "text/html",
                    "UTF-8",
                    null,
                )
            }
        },
        update = {
            it.moves = moves
            it.tell()
        },
        onRelease = {
            it.stopLoading()
            it.destroy()
        },
    )
}

/** Leaves every touch to what it lies in. */
private class StickerWebView(
    context: Context,
) : WebView(context) {
    var moves = false

    fun tell() = evaluateJavascript(videoStickerScript(moves), null)

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean = false
}
