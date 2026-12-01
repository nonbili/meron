@file:OptIn(kotlinx.cinterop.BetaInteropApi::class, kotlinx.cinterop.ExperimentalForeignApi::class)

package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.UIKitView
import kotlinx.cinterop.addressOf
import kotlinx.cinterop.usePinned
import kotlinx.coroutines.suspendCancellableCoroutine
import platform.AVFoundation.AVAuthorizationStatusAuthorized
import platform.AVFoundation.AVAuthorizationStatusNotDetermined
import platform.AVFoundation.AVCaptureConnection
import platform.AVFoundation.AVCaptureDevice
import platform.AVFoundation.AVCaptureDeviceInput
import platform.AVFoundation.AVCaptureMetadataOutput
import platform.AVFoundation.AVCaptureMetadataOutputObjectsDelegateProtocol
import platform.AVFoundation.AVCaptureOutput
import platform.AVFoundation.AVCaptureSession
import platform.AVFoundation.AVCaptureVideoPreviewLayer
import platform.AVFoundation.AVLayerVideoGravityResizeAspectFill
import platform.AVFoundation.AVMediaTypeVideo
import platform.AVFoundation.AVMetadataMachineReadableCodeObject
import platform.AVFoundation.AVMetadataObjectTypeQRCode
import platform.AVFoundation.authorizationStatusForMediaType
import platform.AVFoundation.requestAccessForMediaType
import platform.CoreGraphics.CGAffineTransformMakeScale
import platform.CoreGraphics.CGImageRelease
import platform.CoreGraphics.CGRectMake
import platform.CoreImage.CIContext
import platform.CoreImage.CIFilter
import platform.CoreImage.createCGImage
import platform.CoreImage.filterWithName
import platform.Foundation.NSData
import platform.Foundation.create
import platform.QuartzCore.kCAFilterNearest
import platform.UIKit.UIImage
import platform.UIKit.UIImageView
import platform.UIKit.UIView
import platform.darwin.NSObject
import platform.darwin.dispatch_async
import platform.darwin.dispatch_get_main_queue
import platform.darwin.dispatch_queue_create
import kotlin.coroutines.resume

@Composable
internal actual fun SyncQrImage(
    code: String,
    label: String,
) {
    val image = remember(code) { qrImage(code) }
    if (image == null) {
        Text(tr("sync.addDevice.qrUnavailable"))
        return
    }
    UIKitView(
        modifier =
            Modifier
                .size(220.dp)
                .background(Color.White)
                .padding(12.dp)
                .semantics { contentDescription = label },
        factory = {
            UIImageView().apply {
                layer.magnificationFilter = kCAFilterNearest
                layer.minificationFilter = kCAFilterNearest
            }
        },
        update = { it.image = image },
    )
}

private fun qrImage(code: String): UIImage? {
    val bytes = code.encodeToByteArray()
    val data = bytes.usePinned { NSData.create(bytes = it.addressOf(0), length = bytes.size.toULong()) }
    val filter =
        CIFilter.filterWithName(
            "CIQRCodeGenerator",
            withInputParameters = mapOf("inputMessage" to data, "inputCorrectionLevel" to "L"),
        ) ?: return null
    val result = filter.outputImage?.imageByApplyingTransform(CGAffineTransformMakeScale(6.0, 6.0)) ?: return null
    val image = CIContext.contextWithOptions(null).createCGImage(result, fromRect = result.extent()) ?: return null
    return try {
        UIImage.imageWithCGImage(image)
    } finally {
        CGImageRelease(image)
    }
}

@Composable
internal actual fun SyncQrScannerDialog(
    onDismiss: () -> Unit,
    onResult: (String) -> Unit,
) {
    val granted by produceState<Boolean?>(null) {
        value =
            when (AVCaptureDevice.authorizationStatusForMediaType(AVMediaTypeVideo)) {
                AVAuthorizationStatusAuthorized -> {
                    true
                }

                AVAuthorizationStatusNotDetermined -> {
                    suspendCancellableCoroutine { continuation ->
                        AVCaptureDevice.requestAccessForMediaType(AVMediaTypeVideo) { allowed ->
                            continuation.resume(allowed)
                        }
                    }
                }

                else -> {
                    false
                }
            }
    }
    SyncScannerDialog(onDismiss) {
        when (granted) {
            true -> CameraPreview(onResult)
            false -> Text(tr("sync.join.cameraUnavailable"))
            null -> Text(tr("common.loading"))
        }
    }
}

@Composable
private fun CameraPreview(onResult: (String) -> Unit) {
    val latestResult by rememberUpdatedState(onResult)
    val session = remember { AVCaptureSession() }
    val queue = remember { dispatch_queue_create("jp.nonbili.meron.sync-qr-camera", null) }
    var failed by remember { mutableStateOf(false) }
    val delegate = remember { QrDelegate { latestResult(it) } }
    if (failed) {
        Text(tr("sync.join.cameraUnavailable"))
        return
    }
    UIKitView(
        modifier = Modifier.fillMaxWidth().aspectRatio(1f),
        factory = { CapturePreviewView(session) },
    )
    DisposableEffect(session) {
        dispatch_async(queue) {
            val camera = AVCaptureDevice.defaultDeviceWithMediaType(AVMediaTypeVideo)
            val input = camera?.let { AVCaptureDeviceInput.deviceInputWithDevice(it, error = null) }
            val output = AVCaptureMetadataOutput()
            if (input == null || !session.canAddInput(input) || !session.canAddOutput(output)) {
                dispatch_async(dispatch_get_main_queue()) { failed = true }
            } else {
                session.addInput(input)
                session.addOutput(output)
                if (AVMetadataObjectTypeQRCode in output.availableMetadataObjectTypes) {
                    output.setMetadataObjectsDelegate(delegate, queue = dispatch_get_main_queue())
                    output.metadataObjectTypes = listOf(AVMetadataObjectTypeQRCode)
                    session.startRunning()
                } else {
                    dispatch_async(dispatch_get_main_queue()) { failed = true }
                }
            }
        }
        onDispose {
            delegate.active = false
            dispatch_async(queue) { session.stopRunning() }
        }
    }
}

private class CapturePreviewView(
    session: AVCaptureSession,
) : UIView(frame = CGRectMake(0.0, 0.0, 0.0, 0.0)) {
    private val video =
        AVCaptureVideoPreviewLayer(session = session).apply {
            videoGravity = AVLayerVideoGravityResizeAspectFill
        }

    init {
        layer.addSublayer(video)
    }

    override fun layoutSubviews() {
        super.layoutSubviews()
        video.frame = bounds
    }
}

private class QrDelegate(
    private val onResult: (String) -> Unit,
) : NSObject(),
    AVCaptureMetadataOutputObjectsDelegateProtocol {
    var active = true

    override fun captureOutput(
        output: AVCaptureOutput,
        didOutputMetadataObjects: List<*>,
        fromConnection: AVCaptureConnection,
    ) {
        if (!active) return
        val code =
            didOutputMetadataObjects
                .filterIsInstance<AVMetadataMachineReadableCodeObject>()
                .firstNotNullOfOrNull { it.stringValue?.takeIf(String::isNotBlank) } ?: return
        active = false
        onResult(code)
    }
}
