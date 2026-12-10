package jp.nonbili.meron

import android.content.Context
import jp.nonbili.meron.ui.MailTranslator

// A function, not a constant: the translation flavor's has the same signature
// and does real work.
@Suppress("UNUSED_PARAMETER", "FunctionOnlyReturningConstant")
internal fun createAndroidMailTranslator(context: Context): MailTranslator? = null
