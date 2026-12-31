package dev.audo.audo

import android.content.Intent
import androidx.media3.common.Player
import androidx.test.core.app.ApplicationProvider
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** One book of four files, a chapter of 100 seconds each. */
@RunWith(RobolectricTestRunner::class)
@Config(application = TestAudo::class, sdk = [31])
class PlaybackTest {
    @get:Rule val folder = TemporaryFolder()
    private val app = ApplicationProvider.getApplicationContext<TestAudo>()
    private val playback get() = app.playback

    @Before
    fun openTheBook() {
        for (i in 1..4) tone(File(folder.root, "Dune/$i.mp3"), 100, i * 100, "album=Dune", "title=Chapter $i", "artist=Frank Herbert", "track=$i")
        app.lookupAllowed = false
        app.addFolder(folder.root.path)
        waitFor("the book") { !app.scanning && app.entries.size == 1 }
        app.open(app.entries[0])
        assertEquals(listOf("Chapter 1", "Chapter 2", "Chapter 3", "Chapter 4"), playback.book!!.chapters.map { it.title })
        assertEquals(4, app.fake.items.size)
    }

    private fun near(seconds: Int, position: Long = playback.now()) =
        assertTrue("$position is not near $seconds s", position in seconds * 1000L - 700..seconds * 1000L + 700)

    /** What the app would find after it was closed. */
    private fun reopened(): Long = app.core.open(playback.book!!.audioId).position

    @Test
    fun acrossFilesAndBack() {
        playback.play()
        pass(130.0)
        near(130)
        assertEquals(1, app.fake.currentMediaItemIndex)
        playback.pause()
        pass(5.0)
        near(130)
        near(130, reopened())

        playback.skip(-40_000)
        near(90)
        assertEquals(0, app.fake.currentMediaItemIndex)
        playback.skipChapter(true)
        near(100)
        playback.skipChapter(false) // just started, so the one before
        near(0)
        playback.seek(250_000)
        playback.skipChapter(false)
        near(200)
        playback.seek(399_000)
        playback.skipChapter(true) // there is no next one
        near(399)
        near(399, reopened()) // a place picked while paused counts, too
    }

    @Test
    fun speed() {
        playback.changeSpeed(2.0)
        playback.play()
        pass(60.0)
        near(120)
        playback.changeSpeed(1.23)
        assertEquals(1.25, playback.speed, 0.0)
        assertEquals("1.25×", speedText(playback.speed))
        assertEquals(1.25, app.core.open(playback.book!!.audioId).speed, 0.0)
    }

    @Test
    fun aCallInBetween() {
        playback.play()
        pass(20.0)
        app.fake.hold(true)
        pass(30.0)
        assertFalse(playback.playing)
        near(20)
        app.fake.hold(false)
        pass(10.0)
        assertTrue(playback.playing)
        near(30)
        app.fake.pause() // headphones were pulled out
        pass(1.0)
        assertFalse(playback.playing)
        near(30, reopened())
    }

    @Test
    fun theEndAndBeyond() {
        playback.seek(330_000)
        playback.play()
        pass(80.0)
        assertFalse(playback.playing)
        near(400, playback.position)
        waitFor("finished") { app.entries[0].finished }
        playback.seek(100_000)
        pass(5.0)
        assertFalse("a jump after the end must not start it", playback.playing)
        near(100)
        playback.seek(395_000)
        playback.play()
        pass(10.0)
        playback.play() // once more from the start
        pass(10.0)
        near(10)
    }

    @Test
    fun aFileThatBreaks() {
        playback.play()
        pass(42.0)
        app.fake.fail()
        pass(1.0)
        assertFalse(playback.playing)
        near(42)
        playback.play()
        pass(10.0)
        assertTrue(playback.playing)
        near(52)
    }

    @Test
    fun sleep() {
        playback.seek(50_000)
        playback.sleepAfterChapter()
        playback.play()
        pass(45.0)
        assertTrue("it fades, at ${app.fake.volumeNow}", app.fake.volumeNow in 0.3f..0.7f)
        pass(10.0)
        assertFalse(playback.playing)
        assertEquals(null, playback.sleep)
        near(100)
        playback.sleepIn(1)
        playback.play()
        assertEquals(1f, app.fake.volumeNow)
        pass(55.0)
        assertTrue(app.fake.volumeNow < 0.7f)
        playback.stayAwake()
        assertEquals(1f, app.fake.volumeNow)
        pass(20.0)
        assertTrue(playback.playing)
    }

    @Test
    fun theServiceGoesOnWithoutTheScreen() {
        val service = Robolectric.buildService(PlaybackService::class.java).create()
        playback.play()
        pass(20.0)
        service.destroy() // the system may do that at any time
        assertFalse(playback.playing)
        near(20, reopened())
    }

    @Test
    fun thePlayPressOnAClosedApp() {
        val press = { PlayPress().shouldStartForegroundService(app, Intent()) }
        playback.seek(150_000)
        app.onCreate() // what happens when the app starts again
        assertEquals(null, playback.book)
        assertTrue(press())
        assertEquals("Dune", playback.book?.title)
        near(150)
        app.core.setFinished(playback.book!!.audioId, true)
        app.onCreate()
        assertFalse("nothing to go on with", press())
    }

    @Test
    fun theLockScreenSeesOneChapter() {
        val shown = app.bookPlayer
        playback.seek(130_000)
        assertEquals("Chapter 2", shown.mediaMetadata.title)
        assertEquals("Dune", shown.mediaMetadata.artist)
        near(30, shown.currentPosition)
        assertEquals(playback.book!!.run { chapterEnd(1) - chapters[1].start }, shown.duration)
        shown.play()
        assertTrue(playback.playing)
        pass(80.0)
        near(210)
        assertEquals("Chapter 3", shown.mediaMetadata.title)
        near(10, shown.currentPosition)
        shown.seekBack()
        near(195)
        shown.seekForward()
        near(225)
        shown.seekToNext()
        near(300)
        shown.seekToPrevious()
        near(200)
        shown.seekTo(50_000)
        near(250)
        shown.pause()
        assertFalse(playback.playing)
        assertEquals(Player.STATE_READY, shown.playbackState)
    }
}
