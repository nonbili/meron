@file:OptIn(kotlinx.cinterop.ExperimentalForeignApi::class)

package jp.nonbili.meron.ui

import kotlinx.cinterop.addressOf
import kotlinx.cinterop.usePinned
import platform.AVFAudio.AVAudioRecorder
import platform.AVFAudio.AVAudioSession
import platform.AVFAudio.AVAudioSessionCategoryRecord
import platform.AVFAudio.AVAudioSessionRecordPermissionGranted
import platform.AVFAudio.AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation
import platform.AVFAudio.AVEncoderBitRateKey
import platform.AVFAudio.AVFormatIDKey
import platform.AVFAudio.AVNumberOfChannelsKey
import platform.AVFAudio.AVSampleRateKey
import platform.AVFAudio.setActive
import platform.CoreAudioTypes.kAudioFormatMPEG4AAC
import platform.Foundation.NSData
import platform.Foundation.NSFileManager
import platform.Foundation.NSTemporaryDirectory
import platform.Foundation.NSURL
import platform.Foundation.NSUUID
import platform.Foundation.dataWithContentsOfFile
import platform.darwin.dispatch_async
import platform.darwin.dispatch_get_main_queue
import platform.posix.memcpy

/** Records with the device's microphone. */
internal class IosVoiceRecorder : VoiceRecorder {
    private val session get() = AVAudioSession.sharedInstance()
    private var recorder: AVAudioRecorder? = null
    private var path: String? = null

    override val running: Boolean get() = recorder?.isRecording() == true

    override fun allowed(): Boolean = session.recordPermission == AVAudioSessionRecordPermissionGranted

    override fun requestAccess(onResult: (Boolean) -> Unit) {
        session.requestRecordPermission { granted ->
            dispatch_async(dispatch_get_main_queue()) { onResult(granted) }
        }
    }

    override fun start() {
        check(session.setCategory(AVAudioSessionCategoryRecord, error = null)) { "couldn't set up the audio session" }
        check(session.setActive(true, error = null)) { "couldn't start the audio session" }
        val target = NSTemporaryDirectory() + NSUUID().UUIDString + ".m4a"
        path = target
        val settings =
            mapOf<Any?, Any?>(
                AVFormatIDKey to kAudioFormatMPEG4AAC,
                AVSampleRateKey to VoiceRecorder.SAMPLE_RATE.toDouble(),
                AVNumberOfChannelsKey to 1,
                AVEncoderBitRateKey to VoiceRecorder.BIT_RATE,
            )
        val started = AVAudioRecorder(uRL = NSURL.fileURLWithPath(target), settings = settings, error = null)
        recorder = started
        check(started.record()) { "couldn't record" }
    }

    override fun stop(): ByteArray {
        try {
            checkNotNull(recorder) { "not recording" }.stop()
            return checkNotNull(path?.let { NSData.dataWithContentsOfFile(it) }) { "couldn't read the recording" }.copyBytes()
        } finally {
            cancel()
        }
    }

    override fun cancel() {
        recorder?.stop()
        recorder = null
        path?.let { NSFileManager.defaultManager.removeItemAtPath(it, null) }
        path = null
        // Lets music that was playing go on.
        session.setActive(false, withOptions = AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation, error = null)
    }

    private fun NSData.copyBytes(): ByteArray {
        val size = length.toInt()
        if (size == 0) return ByteArray(0)
        return ByteArray(size).apply { usePinned { memcpy(it.addressOf(0), this@copyBytes.bytes, length) } }
    }
}
