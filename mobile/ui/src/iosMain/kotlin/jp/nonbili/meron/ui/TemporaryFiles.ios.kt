package jp.nonbili.meron.ui

import kotlinx.cinterop.ExperimentalForeignApi
import kotlinx.cinterop.addressOf
import kotlinx.cinterop.usePinned
import platform.Foundation.NSData
import platform.Foundation.NSFileManager
import platform.Foundation.NSTemporaryDirectory
import platform.Foundation.NSUUID
import platform.Foundation.create
import platform.Foundation.writeToFile

@OptIn(ExperimentalForeignApi::class)
internal actual fun writeTemporaryBytes(bytes: ByteArray): String {
    val path = NSTemporaryDirectory() + NSUUID().UUIDString
    val data =
        if (bytes.isEmpty()) {
            NSData()
        } else {
            bytes.usePinned { NSData.create(bytes = it.addressOf(0), length = bytes.size.toULong()) }
        }
    check(data.writeToFile(path, atomically = true)) { "couldn't write $path" }
    return path
}

@OptIn(ExperimentalForeignApi::class)
internal actual fun deleteTemporaryBytes(path: String) {
    NSFileManager.defaultManager.removeItemAtPath(path, null)
}
