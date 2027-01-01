package dev.audo.audo

import androidx.test.core.app.ApplicationProvider
import dev.audo.core.Account
import dev.audo.core.Core
import dev.audo.core.Progress
import dev.audo.core.signIn
import java.io.File
import java.util.UUID
import kotlin.math.abs
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

private const val PASSWORD = "correct horse"

/** The app, a real server, and another device, which is a second core with a library of its own. */
@RunWith(RobolectricTestRunner::class)
@Config(application = TestAudo::class, sdk = [31])
class CloudTest {
    @get:Rule val folder = TemporaryFolder()
    private val app = ApplicationProvider.getApplicationContext<TestAudo>()
    private val playback get() = app.playback
    private val cloud get() = app.cloud
    private val server = TestServer()
    private val ann = "ann-${UUID.randomUUID()}@example.org"
    private val said = mutableListOf<String>()
    private val hearing = CoroutineScope(Dispatchers.Main.immediate + Job())

    private lateinit var desk: Core
    private lateinit var deskAccount: Account
    private lateinit var dune: String

    @Before
    fun openTheBook() {
        val books = File(folder.root, "books")
        for (i in 1..4) tone(File(books, "Dune/$i.mp3"), 100, i * 100, "album=Dune", "title=Chapter $i", "artist=Frank Herbert", "track=$i")
        hearing.launch { app.messages.collect { said += it.text } }
        app.lookupAllowed = false
        app.addFolder(books.path)
        waitFor("the book") { !app.scanning && app.entries.size == 1 }
        app.open(app.entries[0])
        app.fake.still = true
        dune = playback.book!!.audioId
        desk = Core(File(folder.root, "desk.db").path, app.files())
        desk.addFolder(books.path)
        desk.rescan(object : Progress { override fun read(files: Long, of: Long) {} })
    }

    @After
    fun stop() {
        hearing.coroutineContext[Job]!!.cancel()
        playback.pause()
        server.close()
    }

    /** Time passes meanwhile, much faster than outside. */
    private fun until(what: String, done: () -> Boolean) = waitFor("$what, problem ${cloud.problem}, said $said, at ${playback.now()}") {
        pass(0.25)
        done()
    }

    private fun near(seconds: Int, position: Long) = abs(position - seconds * 1000L) < 3000

    private fun signUp(email: String) {
        cloud.sendCode(server.address, email)
        waitFor("the code") { cloud.codeSentTo == email && server.code(email) != null }
        cloud.setPassword(server.address, email, server.code(email)!!, PASSWORD)
        waitFor("the account") { cloud.account != null && !cloud.busy }
    }

    private fun joinFromDesk() {
        deskAccount = desk.signedIn(signIn(server.address, ann, PASSWORD, "desk"))
        deskAccount.sync()
    }

    /** What is on the phone has reached the server. */
    private fun sent() = until("everything is sent") { !app.core.hasUnsent() }

    private fun listenAtDesk(from: Int, to: Int) {
        desk.open(dune)
        desk.start(from * 1000L)
        desk.stop(to * 1000L)
        deskAccount.sync()
    }

    @Test
    fun aNewAccount() {
        cloud.signIn("http://example.org", ann, PASSWORD)
        waitFor("the refusal") { !cloud.busy }
        assertEquals("There is no sync server at this address", cloud.problem)
        cloud.signIn(server.address, ann, PASSWORD)
        waitFor("the refusal") { !cloud.busy }
        assertEquals("The email address or the password is wrong", cloud.problem)
        cloud.sendCode(server.address, ann)
        waitFor("the code") { cloud.codeSentTo == ann && server.code(ann) != null }
        cloud.setPassword(server.address, ann, server.code(ann)!!, "short")
        waitFor("the refusal") { !cloud.busy }
        assertEquals("The password needs at least 8 characters", cloud.problem)
        cloud.setPassword(server.address, ann, server.code(ann)!!, PASSWORD)
        waitFor("the account") { cloud.account != null && !cloud.busy }
        assertEquals(ann, cloud.owner)
        until("in step") { cloud.state() == "In step" }
        assertFalse("sealed", String(app.token.readBytes(), Charsets.ISO_8859_1).contains(Regex("[0-9a-f]{32}")))

        app.onCreate() // what happens when the app starts again
        waitFor("the account of last time") { cloud.account != null }
        until("in step again") { cloud.state() == "In step" }
        cloud.signOut()
        assertNull(cloud.account)
        assertFalse(app.token.exists())
        app.onCreate()
        pass(1.0)
        assertNull(cloud.account)
        assertEquals("the address is kept for the next time", ann, cloud.owner)
    }

    @Test
    fun inStepWithAnotherDevice() {
        signUp(ann)
        joinFromDesk()
        playback.seek(50_000)
        playback.play()
        waitFor("playing") { playback.playing } // not at once, it asks for news first
        sent()
        deskAccount.sync()
        assertTrue(near(50, desk.open(dune).position))

        // Play is pressed on the other one. This one stops by itself.
        Thread.sleep(50)
        desk.start(120_000)
        deskAccount.sync()
        until("silence") { !playback.playing }
        until("the message") { "Playing on another device" in said }

        // Nothing plays here, so the place follows.
        Thread.sleep(50)
        desk.stop(160_000)
        deskAccount.sync()
        cloud.sync()
        until("the place") { near(160, playback.now()) }
        assertNull(cloud.offer)

        // A place picked by hand isn't taken away. There is a button instead.
        playback.seek(10_000)
        sent()
        listenAtDesk(165, 250)
        cloud.sync()
        until("the offer") { cloud.offer != null }
        assertTrue(near(10, playback.now()))
        assertEquals("Chapter 3", cloud.offer!!.chapter)
        cloud.accept(cloud.offer!!)
        assertTrue(near(250, playback.now()))
        assertNull(cloud.offer)

        // Signed out from the other one.
        deskAccount.devices().filter { !it.`this` }.forEach { deskAccount.removeDevice(it.id) }
        cloud.sync()
        until("being signed out") { cloud.account == null }
        assertTrue("$said", "This phone was signed out. Your history stays here" in said)
        assertFalse(app.token.exists())
        assertTrue(near(250, app.core.open(dune).position))
    }

    @Test
    fun playWaitsForNewsButNotForLong() {
        signUp(ann)
        joinFromDesk()
        waitFor("the first exchange") { !app.core.hasUnsent() }
        listenAtDesk(0, 300)
        pass(5.0)
        playback.play()
        waitFor("playing") { playback.playing }
        assertTrue("${playback.now()}", near(300, playback.now()))
        playback.pause()
        sent()

        server.hang(true)
        try {
            pass(5.0)
            playback.play()
            assertFalse(playback.playing)
            pass(0.5)
            assertTrue(playback.playing)
            playback.pause()
            pass(5.0)
            playback.play()
            playback.toggle() // changed their mind
            pass(1.0)
            assertFalse(playback.playing)
        } finally {
            server.hang(false)
        }
    }

    @Test
    fun someoneElseOnThisPhone() {
        playback.seek(70_000) // before there was an account
        signUp(ann)
        sent()
        cloud.signOut()
        signUp("bob-$ann")
        assertEquals(0, playback.now())
        cloud.signOut()
        cloud.signIn(server.address, ann, PASSWORD)
        waitFor("the account") { cloud.account != null && !cloud.busy }
        assertTrue("${playback.now()}", near(70, playback.now()))

        cloud.findDevices()
        waitFor("the devices") { cloud.devices.isNotEmpty() && !cloud.busy }
        cloud.deleteAccount()
        waitFor("the end of the account") { cloud.account == null && !cloud.busy }
        assertNull(cloud.owner)
        assertTrue("the history stays", near(70, app.core.open(dune).position))
        cloud.signIn(server.address, ann, PASSWORD)
        waitFor("the refusal") { !cloud.busy }
        assertNotNull(cloud.problem)
    }

    @Test
    fun backFromTheBrowserWithoutAnAccount() {
        cloud.google(server.address)
        waitFor("the refusal") { !cloud.busy }
        assertEquals("This server doesn't offer Google", cloud.problem)
        cloud.googleBack("audo:signin?code=${"a".repeat(64)}") // nobody asked for this
        waitFor("the refusal") { !cloud.busy }
        assertEquals("Signing in was cancelled", cloud.problem)
        assertNull(cloud.account)
    }
}
