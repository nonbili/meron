package jp.nonbili.meron.ui

import android.Manifest
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Color
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.painter.BitmapPainter
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.WriterException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import com.google.zxing.qrcode.QRCodeWriter
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

@Composable
internal actual fun SyncQrImage(
    code: String,
    label: String,
) {
    val bitmap =
        remember(code) {
            try {
                val matrix = QRCodeWriter().encode(code, BarcodeFormat.QR_CODE, 512, 512)
                val pixels =
                    IntArray(matrix.width * matrix.height) { index ->
                        if (matrix[index % matrix.width, index / matrix.width]) Color.BLACK else Color.WHITE
                    }
                Bitmap.createBitmap(pixels, matrix.width, matrix.height, Bitmap.Config.ARGB_8888).asImageBitmap()
            } catch (_: WriterException) {
                null
            }
        }
    if (bitmap != null) {
        Image(BitmapPainter(bitmap, filterQuality = FilterQuality.None), label, Modifier.size(220.dp))
    } else {
        Text(tr("sync.addDevice.qrUnavailable"))
    }
}

@Composable
internal actual fun SyncQrScannerDialog(
    onDismiss: () -> Unit,
    onResult: (String) -> Unit,
) {
    val context = LocalContext.current
    var granted by remember {
        mutableStateOf(ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED)
    }
    var answered by remember { mutableStateOf(granted) }
    val request =
        rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
            granted = it
            answered = true
        }
    LaunchedEffect(Unit) {
        if (!granted) request.launch(Manifest.permission.CAMERA)
    }
    SyncScannerDialog(onDismiss) {
        when {
            granted -> CameraPreview(onResult)
            answered -> Text(tr("sync.join.cameraUnavailable"))
            else -> Text(tr("common.loading"))
        }
    }
}

@Composable
private fun CameraPreview(onResult: (String) -> Unit) {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current
    val latestResult by rememberUpdatedState(onResult)
    val view =
        remember(context) {
            PreviewView(context).apply { implementationMode = PreviewView.ImplementationMode.COMPATIBLE }
        }
    var failed by remember { mutableStateOf(false) }
    if (failed) {
        Text(tr("sync.join.cameraUnavailable"))
        return
    }
    AndroidView(factory = { view }, modifier = Modifier.fillMaxWidth().aspectRatio(1f))
    DisposableEffect(view, lifecycle) {
        val future = ProcessCameraProvider.getInstance(context)
        val main = ContextCompat.getMainExecutor(context)
        val executor = Executors.newSingleThreadExecutor()
        val active = AtomicBoolean(true)
        val delivered = AtomicBoolean(false)
        val reader = QRCodeReader()
        val preview = Preview.Builder().build().apply { setSurfaceProvider(view.surfaceProvider) }
        val analysis =
            ImageAnalysis
                .Builder()
                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                .build()
        analysis.setAnalyzer(executor) { frame ->
            try {
                if (active.get() && !delivered.get()) {
                    val plane = frame.planes.first()
                    val width = frame.width
                    val height = frame.height
                    val y = ByteArray(width * height)
                    val buffer = plane.buffer.duplicate()
                    for (row in 0 until height) {
                        buffer.position(row * plane.rowStride)
                        buffer.get(y, row * width, width)
                    }
                    val source = PlanarYUVLuminanceSource(y, width, height, 0, 0, width, height, false)
                    val code = reader.decode(BinaryBitmap(HybridBinarizer(source))).text
                    if (!code.isNullOrBlank() && delivered.compareAndSet(false, true)) {
                        main.execute { if (active.get()) latestResult(code) }
                    }
                }
            } catch (_: ReaderException) {
                // No QR code in this frame.
            } finally {
                frame.close()
            }
        }
        var provider: ProcessCameraProvider? = null
        future.addListener({
            if (active.get()) {
                try {
                    val available = future.get()
                    val camera =
                        if (available.hasCamera(CameraSelector.DEFAULT_BACK_CAMERA)) {
                            CameraSelector.DEFAULT_BACK_CAMERA
                        } else {
                            CameraSelector.DEFAULT_FRONT_CAMERA
                        }
                    provider = available
                    available.bindToLifecycle(lifecycle, camera, preview, analysis)
                } catch (_: Exception) {
                    failed = true
                }
            }
        }, main)
        onDispose {
            active.set(false)
            analysis.clearAnalyzer()
            provider?.unbind(preview, analysis)
            executor.shutdown()
        }
    }
}
