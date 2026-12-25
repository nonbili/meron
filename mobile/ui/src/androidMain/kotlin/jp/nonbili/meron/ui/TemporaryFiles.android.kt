package jp.nonbili.meron.ui

import java.io.File

internal actual fun writeTemporaryBytes(bytes: ByteArray): String {
    val cache = checkNotNull(androidImageContext) { "no app context" }.cacheDir
    val folder = File(cache, "outgoing").apply { mkdirs() }
    val file = File.createTempFile("file", null, folder)
    try {
        file.writeBytes(bytes)
    } catch (error: Exception) {
        file.delete()
        throw error
    }
    return file.absolutePath
}

internal actual fun deleteTemporaryBytes(path: String) {
    File(path).delete()
}
