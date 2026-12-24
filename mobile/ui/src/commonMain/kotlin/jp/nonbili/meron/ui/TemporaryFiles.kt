package jp.nonbili.meron.ui

/** Keeps [bytes] in a file of its own for the core to read, and answers with
 *  its path. Blocks; so does [deleteTemporaryBytes]. */
internal expect fun writeTemporaryBytes(bytes: ByteArray): String

internal expect fun deleteTemporaryBytes(path: String)
