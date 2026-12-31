package dev.audo.audo

import java.util.Calendar
import org.junit.Assert.assertEquals
import org.junit.Test

class TextTest {
    @Test
    fun times() {
        assertEquals(listOf("0:00", "1:05", "1:02:03"), listOf(0L, 65_000, 3_723_000).map(::clock))
        assertEquals(listOf("0 min", "4 min", "2 h", "3 h 12 min"), listOf(20_000L, 240_000, 7_200_000, 11_520_000).map(::length))
        assertEquals(listOf("1×", "1.5×", "1.25×", "10×"), listOf(1.0, 1.5, 1.2500001, 10.0).map(::speedText))
        val at = { year: Int, month: Int, day: Int -> Calendar.getInstance().apply { clear(); set(year, month, day, 14, 5) }.timeInMillis }
        val now = at(2027, 0, 1)
        assertEquals("Today 14:05", whenText(now, now))
        assertEquals("Yesterday 14:05", whenText(at(2026, 11, 31), now))
        assertEquals("3 May 2026", whenText(at(2026, 4, 3), now))
        assertEquals("3 May 14:05", whenText(at(2026, 4, 3), at(2026, 5, 1)))
    }
}
