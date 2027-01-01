package dev.audo.audo

import android.graphics.Bitmap
import android.os.Looper
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.ComposeTimeoutException
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeRight
import androidx.test.core.app.ApplicationProvider
import dev.audo.core.signIn
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

private const val PHONE = "w411dp-h891dp-420dpi"
private const val PHONE_AT_NIGHT = "w411dp-h891dp-night-420dpi"

/** Goes through the app as a person would. Leaves pictures in AUDO_SHOTS. */
@RunWith(RobolectricTestRunner::class)
@Config(application = TestAudo::class, sdk = [31], qualifiers = PHONE)
class ScreensTest {
    @get:Rule val folder = TemporaryFolder()

    @get:Rule val screen = createAndroidComposeRule<MainActivity>()
    private val app = ApplicationProvider.getApplicationContext<TestAudo>()

    @Before
    fun quiet() {
        app.lookupAllowed = false
        app.fake.still = true
    }

    private fun shoot(name: String) {
        val to = System.getenv("AUDO_SHOTS").orEmpty().ifEmpty { return }
        screen.waitForIdle()
        val dialogs = screen.onAllNodes(isDialog())
        val top = if (dialogs.fetchSemanticsNodes().isEmpty()) screen.onAllNodes(isRoot())[0] else dialogs[0]
        val image = top.captureToImage().asAndroidBitmap()
        File(to).mkdirs()
        File(to, "$name.png").outputStream().use { image.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private fun wait(what: String, done: () -> Boolean) =
        try {
            screen.waitUntil(what, 30_000) {
                shadowOf(Looper.getMainLooper()).idle()
                done()
            }
        } catch (e: ComposeTimeoutException) {
            throw AssertionError("waited too long for $what: ${app.about()}", e)
        }

    @Test
    fun walkthrough() {
        wait("ready") { app.ready }
        screen.onNodeWithText("Choose folder").assertIsDisplayed()
        shoot("welcome")

        for (i in 1..3) tone(File(folder.root, "Dune/$i.mp3"), 100, i * 100, "album=Dune", "title=Chapter $i", "artist=Frank Herbert", "track=$i")
        tone(File(folder.root, "Emma.mp3"), 60, 500, "title=Emma", "artist=Jane Austen")
        app.addFolder(folder.root.path)
        wait("books") { !app.scanning && app.entries.size == 2 }
        screen.onNodeWithContentDescription("Search").performTextInput("aust")
        screen.onNodeWithContentDescription("Emma, by Jane Austen, 1 min").assertIsDisplayed()
        screen.onAllNodes(hasContentDescription("Dune", substring = true)).assertCountEquals(0)
        screen.onNodeWithContentDescription("Clear").performClick()

        screen.onNodeWithContentDescription("Dune, by Frank Herbert, 5 min").performClick()
        wait("the player") { app.playback.book?.title == "Dune" }
        screen.onNodeWithContentDescription("Play").performClick()
        wait("playing") { app.playback.playing }
        screen.onNodeWithContentDescription("Next chapter").performClick()
        assertTrue(app.playback.now() in 99_000..103_000)
        screen.onNodeWithContentDescription("Place in the chapter").performTouchInput { swipeRight(startX = width * 0.1f, endX = width * 0.6f) }
        screen.waitForIdle()
        assertTrue("${app.playback.now()}", app.playback.now() in 145_000..165_000)
        screen.onNodeWithContentDescription("Pause").performClick()

        screen.onNodeWithText("Bookmark").performClick()
        wait("the bookmark") { app.bookmarks.size == 1 }
        screen.onNodeWithText("Add note").assertIsDisplayed()
        app.setNote(app.bookmarks.single(), "The duel") // dialogs with a text field never settle in the simulation
        wait("the note") { app.bookmarks.single().note == "The duel" }

        screen.mainClock.advanceTimeBy(6_000) // the message goes, it lies on the way to the chapters
        screen.onNodeWithText("Chapters").performClick()
        screen.onNodeWithText("Bookmarks").performClick()
        screen.onNodeWithText("The duel").assertIsDisplayed()
        screen.onNodeWithText("History").performClick()
        shoot("history")
        screen.onNode(hasText("Chapters") and isSelectable()).performClick()
        shoot("chapters")
        screen.onNode(hasText("Chapter 3") and isSelectable()).performClick() // goes there and closes the list
        wait("the third chapter") { app.playback.now() in 200_000..201_000 }
        screen.onNode(isSelectable()).assertDoesNotExist()
        screen.runOnUiThread { app.cloud.offer = Offer(app.playback.book!!.audioId, 130_000, "Chapter 2") }
        screen.onNodeWithText("You listened on another device").assertIsDisplayed()
        shoot("offer")
        screen.onNodeWithText("Jump to Chapter 2").performClick()
        assertTrue(app.playback.now() in 129_000..131_000)
        screen.onNodeWithText("You listened on another device").assertDoesNotExist()
        screen.onNodeWithContentDescription("Back to the library").performClick()
        screen.onNodeWithContentDescription("Listening, 1").assertIsDisplayed()

        screen.onNodeWithContentDescription("Settings").performClick()
        screen.onNodeWithText("Add folder").assertIsDisplayed()
        shoot("settings")
        screen.onNodeWithContentDescription("Remove ${folder.root.path}").performClick()
        wait("no books") { !app.scanning && app.entries.none { !it.missing } }
    }

    @Test
    fun account(): Unit = TestServer().use { server ->
        wait("ready") { app.ready }
        screen.onNodeWithContentDescription("Settings").performClick()
        screen.onNodeWithText("Sign in or create account").performScrollTo().performClick()
        screen.onNodeWithContentDescription("Email address").performTextInput("eve@example.org")
        screen.onNodeWithContentDescription("Server address").performScrollTo().performTextInput(server.address)
        screen.onNodeWithContentDescription("Password").performScrollTo().performTextInput("a guess")
        screen.onNode(hasText("Sign in") and hasClickAction()).performScrollTo().performClick()
        wait("the refusal") { app.cloud.problem != null }
        screen.onNodeWithText("The email address or the password is wrong").assertExists()
        shoot("sign-in")

        screen.onNodeWithText("Create account or reset password").performScrollTo().performClick()
        screen.onNodeWithText("The email address or the password is wrong").assertDoesNotExist()
        screen.onNodeWithText("Send code").performClick()
        wait("the code") { app.cloud.codeSentTo != null && server.code("eve@example.org") != null }
        screen.onNodeWithContentDescription("Code from the email").performTextInput(server.code("eve@example.org")!!)
        screen.onNodeWithContentDescription("New password, at least 8 characters").performScrollTo().performTextInput("correct horse")
        shoot("new-password")
        screen.onNodeWithText("Continue").performScrollTo().performClick()
        wait("the account") { app.cloud.account != null }
        wait("the devices") { app.cloud.devices.isNotEmpty() && !app.cloud.busy }
        signIn(server.address, "eve@example.org", "correct horse", "Eve's desk")
        screen.runOnUiThread { app.cloud.findDevices() }
        wait("the other device") { app.cloud.devices.size == 2 && !app.cloud.busy }
        screen.onNodeWithText("This phone").assertExists()
        shoot("account")
        screen.onNodeWithContentDescription("Sign out Eve's desk").performScrollTo().performClick()
        wait("one device") { app.cloud.devices.size == 1 && !app.cloud.busy }
        screen.onNodeWithContentDescription("Back").performClick()
        screen.onNodeWithText("Manage", substring = true).performScrollTo()
        shoot("settings-signed-in")
        screen.onNodeWithText("Manage", substring = true).performClick()
        screen.onNodeWithText("Sign out of this phone").performScrollTo().performClick()
        wait("no account") { app.cloud.account == null }
        wait("the form") { screen.onAllNodes(hasContentDescription("Password")).fetchSemanticsNodes().isNotEmpty() }
    }

    /** Pictures with real books, which are only read. */
    private fun tour(look: String) {
        val books = System.getenv("AUDO_BOOKS").orEmpty()
        assumeTrue(books.isNotEmpty())
        app.addFolder(books)
        wait("books") { !app.scanning && app.entries.isNotEmpty() }
        val some = listOf(3, 20, 41, 60, 12).mapNotNull { app.entries.getOrNull(it) }
        for ((i, entry) in some.withIndex()) {
            screen.runOnUiThread {
                app.open(entry)
                app.playback.seek(entry.duration * (12 + 17L * i) / 100)
                app.playback.play()
            }
            Thread.sleep(20)
            pass(3.0)
            wait("the cover") { app.cover != null }
            screen.runOnUiThread { app.playback.pause() }
        }
        app.refresh()
        wait("listening") { app.entries.count { it.progress != null } == some.size }
        Thread.sleep(1500) // the covers come from other threads
        screen.waitForIdle()
        screen.onNodeWithContentDescription("Listening, ${some.size}").performClick()
        screen.waitForIdle()
        shoot("$look-library-listening")
        screen.onNode(hasContentDescription("All books", substring = true)).performClick()
        screen.waitForIdle()
        Thread.sleep(2500)
        shoot("$look-library")
        screen.runOnUiThread { app.playback.play() }
        screen.onNode(hasContentDescription("Pause")).assertIsDisplayed()
        screen.onNodeWithText(app.playback.book!!.title).performClick()
        screen.waitForIdle()
        screen.onNodeWithText("Bookmark").assertIsDisplayed()
        shoot("$look-player")
        screen.onNodeWithText("Chapters").performClick()
        screen.waitForIdle()
        shoot("$look-chapters")
    }

    @Test
    @Config(qualifiers = PHONE_AT_NIGHT)
    fun dark() = tour("dark")

    @Test
    fun light() = tour("light")

    @Test
    @Config(qualifiers = "w360dp-h640dp-xhdpi")
    fun small() = tour("small")

    @Test
    @Config(qualifiers = "w891dp-h411dp-land-420dpi")
    fun wide() = tour("wide")
}
