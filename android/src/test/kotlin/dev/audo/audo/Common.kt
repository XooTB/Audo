package dev.audo.audo

import android.content.ComponentName
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.PlaybackParameters
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.sun.jna.Function
import java.io.File
import java.time.Duration
import org.robolectric.Shadows.shadowOf

/** The real app and the real core, with a player that makes no sound and follows the test's clock. */
class TestAudo : Audo() {
    lateinit var fake: FakePlayer

    override fun onCreate() {
        shadowOf(this).declareComponentUnbindable(ComponentName(this, PlaybackService::class.java)) // the simulation can't
        super.onCreate()
    }

    /** The simulation can't hand over an open file either, so this opens the file behind the address by itself. */
    override fun files() = object : PhoneFiles(contentResolver) {
        override fun open(path: String): Int {
            val file = Storage.file(address(path))
            return if (file.exists()) Function.getFunction("c", "open").invokeInt(arrayOf<Any>(file.path, 0)) else super.open(path)
        }
    }

    override fun player(): Player = FakePlayer { playback.book?.files?.map { it.duration }.orEmpty() }.also { fake = it }
}

/** What the app is doing, for a test that fails. */
fun TestAudo.about() = "folders $folders, entries ${entries.map { it.title }}, scanning $scanning $progress, unreadable $unreadable"

/** Lets time pass, for the player and everything else on the main thread. */
fun pass(seconds: Double) = repeat((seconds * 4).toInt()) { shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(250)) }

/** Waits for work on other threads, which take real time. */
fun waitFor(what: String, done: () -> Boolean) {
    val end = System.nanoTime() + 30_000_000_000
    while (!done()) {
        check(System.nanoTime() < end) { "waited too long: $what" }
        Thread.sleep(5)
        shadowOf(Looper.getMainLooper()).idle()
    }
}

/** A file of so many seconds. Needs ffmpeg. */
fun tone(file: File, seconds: Int, pitch: Int, vararg tags: String) {
    file.parentFile!!.mkdirs()
    val command = listOf("ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=$pitch:r=8000:d=$seconds", "-b:a", "8k") +
        tags.flatMap { listOf("-metadata", it) } + file.path
    val process = ProcessBuilder(command).redirectErrorStream(true).start()
    val said = process.inputStream.bufferedReader().readText()
    check(process.waitFor() == 0) { said }
}

class FakePlayer(private val lengths: () -> List<Long>) : SimpleBasePlayer(Looper.getMainLooper()) {
    var items = listOf<MediaItem>()
    var volumeNow = 1f

    /** Plays without getting anywhere. In the simulation drawing moves the clock, and the clock leads to more drawing. */
    var still = false
    private var wants = false
    private var state = Player.STATE_IDLE
    private var error: PlaybackException? = null
    private var held = false
    private var speed = 1f
    private var file = 0
    private var at = 0L
    private var since = 0L
    private val handler = Handler(Looper.getMainLooper())

    private fun moving() = wants && !held && state == Player.STATE_READY

    /** Counts what was heard since the last time. */
    private fun settle() {
        val time = SystemClock.elapsedRealtime()
        if (moving()) {
            if (!still) at += ((time - since) * speed).toLong()
            val all = lengths()
            while (file < all.size && at >= all[file]) {
                if (file == all.lastIndex) {
                    at = all[file]
                    state = Player.STATE_ENDED
                    break
                }
                at -= all[file++]
            }
        }
        since = time
    }

    private fun run() {
        handler.removeCallbacksAndMessages(null)
        if (moving()) handler.postDelayed({ change {} }, 100)
    }

    private fun change(what: () -> Unit): ListenableFuture<*> {
        settle()
        what()
        run()
        invalidateState()
        return Futures.immediateVoidFuture()
    }

    /** Another app takes the sound for a while, or gives it back. */
    fun hold(yes: Boolean) = change { held = yes }

    fun fail() = change {
        error = PlaybackException("gone", null, PlaybackException.ERROR_CODE_IO_UNSPECIFIED)
        state = Player.STATE_IDLE
    }

    override fun getState(): State {
        val all = lengths()
        val list = items.mapIndexed { i, item -> MediaItemData.Builder(i).setMediaItem(item).setDurationUs(all.getOrElse(i) { 0 } * 1000).build() }
        return State.Builder().setAvailableCommands(Player.Commands.Builder().addAllCommands().build())
            .setPlaylist(list).setCurrentMediaItemIndex(file)
            .setContentPositionMs(if (still || !moving()) PositionSupplier.getConstant(at) else PositionSupplier.getExtrapolating(at, speed))
            .setPlayWhenReady(wants, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .setPlaybackState(if (list.isEmpty()) Player.STATE_IDLE else state).setPlayerError(error)
            .setPlaybackSuppressionReason(
                if (held) Player.PLAYBACK_SUPPRESSION_REASON_TRANSIENT_AUDIO_FOCUS_LOSS else Player.PLAYBACK_SUPPRESSION_REASON_NONE,
            )
            .setPlaybackParameters(PlaybackParameters(speed)).setVolume(volumeNow).build()
    }

    override fun handleSetMediaItems(mediaItems: List<MediaItem>, startIndex: Int, startPositionMs: Long) = change {
        items = mediaItems
        file = startIndex
        at = startPositionMs
    }

    override fun handlePrepare() = change {
        error = null
        state = Player.STATE_READY
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean) = change { wants = playWhenReady }

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int) = change {
        file = mediaItemIndex
        at = positionMs
        if (state == Player.STATE_ENDED) state = Player.STATE_READY
    }

    override fun handleSetPlaybackParameters(playbackParameters: PlaybackParameters) = change { speed = playbackParameters.speed }

    override fun handleSetVolume(volume: Float, volumeOperationType: Int) = change { volumeNow = volume }
}
