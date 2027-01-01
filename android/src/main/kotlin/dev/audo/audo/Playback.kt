package dev.audo.audo

import android.os.Handler
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import dev.audo.core.Book
import dev.audo.core.Core
import dev.audo.core.News
import dev.audo.core.Trouble
import kotlin.math.roundToInt

private const val SAVE_EVERY = 10_000L
private const val FADE = 10_000L
private const val TICK = 500L

sealed interface Sleep {
    /** Milliseconds of listening left. */
    data class Time(val left: Long) : Sleep

    /** The position where the chapter ends. */
    data class Chapter(val end: Long) : Sleep
}

/**
 * Plays one book: turns places in the book into places in files, keeps the listening history up to
 * date, and runs the sleep timer. All of it on the main thread, as the player wants it.
 *
 * shortcut: saving waits for the database there, too, move it aside if a phone ever stutters
 */
class Playback(private val core: Core, val player: Player, private val tell: (String) -> Unit) {
    var book by mutableStateOf<Book?>(null)
        private set
    var position by mutableLongStateOf(0)
        private set
    var playing by mutableStateOf(false)
        private set
    var speed by mutableDoubleStateOf(1.0)
        private set
    var sleep by mutableStateOf<Sleep?>(null)
        private set

    /** Something the lock screen shows is different now. */
    var onChange: () -> Unit = {}

    var onStart: () -> Unit = {}

    /** Listening stopped, so the lists are different now. */
    var onStop: () -> Unit = {}

    /** A place or the speed was picked. */
    var onPick: () -> Unit = {}

    /** Runs what it is given, maybe a moment later: another device may have got further. */
    var beforePlay: (() -> Unit) -> Unit = { it() }

    /** Play was pressed and waits for that. */
    private var starting = false

    private val main = Handler(player.applicationLooper)
    private val ticker = Runnable { tick() }
    private var starts = listOf<Long>()
    private var saved = 0L
    private var ticked = 0L
    private var savingFailed = false

    init {
        player.addListener(
            object : Player.Listener {
                override fun onEvents(player: Player, events: Player.Events) = follow()

                override fun onPlayerError(error: PlaybackException) = tell("A file can't be played: ${error.cause?.message ?: error.message}")
            },
        )
    }

    /** Gets a book ready at your place, without playing. */
    fun open(audioId: String) {
        pause()
        val opened = core.open(audioId)
        sleep = null
        book = opened.book
        speed = opened.speed
        position = opened.position
        starts = opened.book.files.runningFold(0L) { start, file -> start + file.duration }
        player.setPlaybackSpeed(speed.toFloat())
        val (file, offset) = locate(position)
        player.setMediaItems(opened.book.files.map { MediaItem.fromUri(address(it.path)) }, file, offset)
        player.prepare()
        onChange()
    }

    /** Your place may be a different one now, as someone else signed in. */
    fun reopen() {
        val audioId = book?.audioId ?: return
        try {
            open(audioId)
        } catch (e: Trouble) {
            tell("The book can't be opened: ${e.message}")
        }
    }

    /** Takes over a new title or author while the book goes on. */
    fun showAs(new: Book) {
        book = book?.takeIf { it.audioId == new.audioId }?.copy(title = new.title, author = new.author) ?: return
        onChange()
    }

    /** Calls `then` when it plays, or won't. */
    fun play(then: () -> Unit = {}) {
        if (book == null || playing || starting) return then()
        starting = true
        beforePlay {
            if (starting) {
                starting = false
                begin()
                if (player.playbackState == Player.STATE_IDLE) player.prepare()
                player.play()
            }
            then()
        }
    }

    fun pause() {
        starting = false
        if (playing) position = now()
        player.pause()
        if (playing) end()
    }

    fun toggle() = if (playing || starting) pause() else play()

    fun seek(to: Long) {
        val book = book ?: return
        val place = to.coerceIn(0, book.duration)
        val from = now()
        saving { core.go(from, place) }
        player.volume = 1f // the sleep timer may have been fading
        if (sleep is Sleep.Chapter) sleep = Sleep.Chapter(book.chapterEnd(book.chapterAt(place)))
        go(place)
        onPick()
    }

    /** Call when something arrived from other devices. Gives what that means, which is already done here. */
    fun news(): News {
        if (book == null) return News.Nothing
        val news = saving { core.news(now(), playing) } ?: News.Nothing
        if (news is News.Follow) go(news.position)
        if (news is News.TakenOver) pause()
        return news
    }

    fun skip(by: Long) = seek(now() + by)

    /** The start of the next chapter, or of this one, or of the one before when just started. */
    fun skipChapter(forward: Boolean) {
        val book = book ?: return
        val at = now()
        val chapter = book.chapterAt(at)
        when {
            forward && chapter == book.chapters.lastIndex -> {} // it would skip the rest of the book
            forward -> seek(book.chapterEnd(chapter))
            at - book.chapters[chapter].start > 3000 -> seek(book.chapters[chapter].start)
            else -> seek(book.chapters[(chapter - 1).coerceAtLeast(0)].start)
        }
    }

    fun changeSpeed(to: Double) {
        // Steps of 0.05, without the noise of adding them up.
        speed = ((to * 20).roundToInt() / 20.0).coerceIn(0.5, 3.5)
        player.setPlaybackSpeed(speed.toFloat())
        saving { core.setSpeed(speed) }
        onChange()
        onPick()
    }

    fun sleepIn(minutes: Int) = sleepWith(Sleep.Time(minutes * 60_000L))

    fun sleepAfterChapter() = sleepWith(book?.let { Sleep.Chapter(it.chapterEnd(it.chapterAt(now()))) })

    fun stayAwake() = sleepWith(null)

    private fun sleepWith(what: Sleep?) {
        sleep = what
        player.volume = 1f
    }

    /** Where the sound is at this moment. */
    fun now(): Long {
        val book = book ?: return 0
        val file = player.currentMediaItemIndex
        // Stopped by an error or by the end, the player no longer knows.
        if (player.playbackState !in listOf(Player.STATE_READY, Player.STATE_BUFFERING) || file > book.files.lastIndex) return position
        return starts[file] + player.currentPosition.coerceIn(0, book.files[file].duration)
    }

    private fun locate(place: Long): Pair<Int, Long> {
        val file = starts.dropLast(1).indexOfLast { it <= place }.coerceAtLeast(0)
        return file to place - starts[file]
    }

    private fun go(to: Long) {
        val (file, offset) = locate(to)
        player.seekTo(file, offset)
        position = to
        onChange()
    }

    private fun begin() {
        position = now()
        val from = saving { core.start(position) } ?: position
        if (from != position) go(from)
        playing = true
        player.volume = 1f
        saved = SystemClock.elapsedRealtime()
        ticked = saved
        main.removeCallbacks(ticker)
        main.postDelayed(ticker, TICK)
        onChange()
        onStart()
    }

    private fun end() {
        playing = false
        main.removeCallbacks(ticker)
        saving { core.stop(position) }
        onChange()
        onStop()
    }

    /** The player also stops and starts by itself: calls, other apps, unplugged headphones, the end. */
    private fun follow() {
        val state = player.playbackState
        val on = player.playWhenReady && player.playbackSuppressionReason == Player.PLAYBACK_SUPPRESSION_REASON_NONE &&
            (state == Player.STATE_READY || state == Player.STATE_BUFFERING)
        when {
            on == playing -> {}
            on -> begin()
            else -> {
                position = if (state == Player.STATE_ENDED) book?.duration ?: 0 else now()
                if (state == Player.STATE_ENDED) sleep = null
                if (state == Player.STATE_ENDED || state == Player.STATE_IDLE) player.pause() // or a jump would start it again
                end()
            }
        }
    }

    private fun tick() {
        if (!playing) return
        val chapter = book?.chapterAt(position)
        position = now()
        val time = SystemClock.elapsedRealtime()
        if (time - saved >= SAVE_EVERY) {
            saving { core.keep(position) }
            saved = time
        }
        val passed = time - ticked
        ticked = time
        if (chapter != book?.chapterAt(position)) onChange()
        main.postDelayed(ticker, TICK)
        runSleepTimer(passed)
    }

    private fun runSleepTimer(passed: Long) {
        val left =
            when (val s = sleep) {
                null -> return
                is Sleep.Time -> (s.left - passed).also { sleep = Sleep.Time(it.coerceAtLeast(0)) }
                is Sleep.Chapter -> ((s.end - position) / speed).toLong()
            }
        if (left > 0) {
            if (left < FADE) player.volume = left.toFloat() / FADE
            return
        }
        sleep = null
        pause()
    }

    /** Saving that fails must never stop the sound. It is told once, until it works again. */
    private fun <T> saving(run: () -> T): T? =
        try {
            run().also { savingFailed = false }
        } catch (e: Trouble) {
            if (!savingFailed) tell("Your place can't be saved: ${e.message}")
            savingFailed = true
            null
        }
}
