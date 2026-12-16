package jp.nonbili.meron

import org.junit.Assert.assertEquals
import org.junit.Test

class AndroidWidgetStyleTest {
    @Test
    fun colorsReadBackWhatWasStored() {
        WidgetColors.entries.forEach { assertEquals(it, WidgetColors.fromStorage(it.storageValue)) }
    }

    @Test
    fun missingOrUnknownColorsFollowTheSystem() {
        assertEquals(WidgetColors.System, WidgetColors.fromStorage(null))
        assertEquals(WidgetColors.System, WidgetColors.fromStorage("neon"))
    }

    @Test
    fun textScaleStaysInRange() {
        assertEquals(100, widgetTextScale(100))
        assertEquals(WIDGET_TEXT_SCALES.first, widgetTextScale(10))
        assertEquals(WIDGET_TEXT_SCALES.last, widgetTextScale(400))
    }
}
