package jp.nonbili.meron

import android.Manifest
import android.content.pm.PackageManager
import android.media.MediaRecorder
import android.os.Build
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import jp.nonbili.meron.ui.VoiceRecorder
import java.io.File

/** Records with the device's microphone. Create it with the activity, as it
 *  registers for the permission dialog's answer. */
class AndroidVoiceRecorder(
    private val activity: ComponentActivity,
) : VoiceRecorder {
    private var recorder: MediaRecorder? = null
    private var file: File? = null
    private var failed = false
    private var pendingRequest: ((Boolean) -> Unit)? = null

    private val requestPermission =
        activity.registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            val callback = pendingRequest
            pendingRequest = null
            callback?.invoke(granted)
        }

    override val running: Boolean
        get() {
            val current = recorder ?: return false
            // A call takes the microphone and leaves the recording silent.
            val silenced = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && current.activeRecordingConfiguration?.isClientSilenced == true
            return !failed && !silenced
        }

    override fun allowed(): Boolean = ContextCompat.checkSelfPermission(activity, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    override fun requestAccess(onResult: (Boolean) -> Unit) {
        pendingRequest = onResult
        requestPermission.launch(Manifest.permission.RECORD_AUDIO)
    }

    override fun start() {
        val folder = File(activity.cacheDir, "voice").apply { mkdirs() }
        // One the app was killed over.
        folder.listFiles()?.forEach { it.delete() }
        val target = File.createTempFile("note", ".m4a", folder)
        file = target
        val started = newRecorder()
        recorder = started
        failed = false
        started.setOnErrorListener { _, _, _ -> failed = true }
        with(started) {
            setAudioSource(MediaRecorder.AudioSource.MIC)
            setOutputFormat(MediaRecorder.OutputFormat.MPEG_4)
            setAudioEncoder(MediaRecorder.AudioEncoder.AAC)
            setAudioChannels(1)
            setAudioSamplingRate(VoiceRecorder.SAMPLE_RATE)
            setAudioEncodingBitRate(VoiceRecorder.BIT_RATE)
            setOutputFile(target.absolutePath)
            prepare()
            start()
        }
    }

    override fun stop(): ByteArray {
        try {
            // Throws when nothing was recorded yet.
            checkNotNull(recorder) { "not recording" }.stop()
            return checkNotNull(file).readBytes()
        } finally {
            cancel()
        }
    }

    // Releasing it stops it too.
    override fun cancel() {
        recorder?.release()
        recorder = null
        file?.delete()
        file = null
    }

    @Suppress("DEPRECATION")
    private fun newRecorder(): MediaRecorder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) MediaRecorder(activity) else MediaRecorder()
}
