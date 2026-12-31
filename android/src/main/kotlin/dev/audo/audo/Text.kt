package dev.audo.audo

import dev.audo.core.Book
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale

/** 1:02:03, or 4:05. */
fun clock(ms: Long): String {
    val s = ms / 1000
    val (h, m) = s / 3600 to s / 60 % 60
    return if (h == 0L) "%d:%02d".format(Locale.ROOT, m, s % 60) else "%d:%02d:%02d".format(Locale.ROOT, h, m, s % 60)
}

/** 3 h 12 min, or 4 min. */
fun length(ms: Long): String {
    val m = (ms + 30_000) / 60_000
    return when {
        m < 60 -> "$m min"
        m % 60 == 0L -> "${m / 60} h"
        else -> "${m / 60} h ${m % 60} min"
    }
}

/** 1×, 1.5× or 1.25×. */
fun speedText(speed: Double): String = "%.2f".format(Locale.ROOT, speed).trimEnd('0').trimEnd('.') + "×"

/** Today 14:05, Yesterday 14:05, or 3 May 14:05. */
fun whenText(ms: Long, now: Long = System.currentTimeMillis()): String {
    val then = Calendar.getInstance().apply { timeInMillis = ms }
    val day = Calendar.getInstance().apply { timeInMillis = now }
    val same = { a: Calendar, b: Calendar -> a[Calendar.YEAR] == b[Calendar.YEAR] && a[Calendar.DAY_OF_YEAR] == b[Calendar.DAY_OF_YEAR] }
    val thisYear = then[Calendar.YEAR] == day[Calendar.YEAR]
    val pattern =
        when {
            same(then, day) -> "'Today' HH:mm"
            same(then, day.apply { add(Calendar.DAY_OF_YEAR, -1) }) -> "'Yesterday' HH:mm"
            thisYear -> "d MMMM HH:mm"
            else -> "d MMMM yyyy"
        }
    return SimpleDateFormat(pattern, Locale.ENGLISH).format(Date(ms))
}

fun Book.chapterAt(position: Long): Int = chapters.indexOfLast { it.start <= position }.coerceAtLeast(0)

fun Book.chapterEnd(chapter: Int): Long = chapters.getOrNull(chapter + 1)?.start ?: duration

fun Book.byline(): String = listOfNotNull(author, narrator?.let { "read by $it" }).joinToString(", ")
