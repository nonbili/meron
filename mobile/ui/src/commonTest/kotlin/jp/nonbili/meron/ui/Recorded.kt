package jp.nonbili.meron.ui

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update

/** What a fake was asked, in order. Its calls come from several threads at
 *  once, and a plain list then loses some, or fails whoever reads it. */
internal class Recorded<T> : AbstractList<T>() {
    private val items = MutableStateFlow(emptyList<T>())

    override val size get() = items.value.size

    override fun get(index: Int): T = items.value[index]

    /** Over what there is now, whatever is added meanwhile. */
    override fun iterator(): Iterator<T> = items.value.iterator()

    operator fun plusAssign(item: T) = items.update { it + item }

    fun clear() = items.update { emptyList() }
}
