package jp.nonbili.meron.ui

import android.graphics.Paint

private val emojiPaint = Paint()

internal actual fun canDrawEmoji(emoji: String): Boolean = emojiPaint.hasGlyph(emoji)
