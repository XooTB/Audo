package dev.audo.audo

import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.provider.DocumentsContract
import android.provider.Settings
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.audo.core.Account
import dev.audo.core.Core
import dev.audo.core.Device
import dev.audo.core.News
import dev.audo.core.Refusal
import dev.audo.core.SignedIn
import dev.audo.core.Trouble
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/** How long pressing play waits for news at most. */
private const val PATIENCE = 300L
private const val WHILE_PLAYING = 30_000L

/** A place in the open book that was reached on another device. */
class Offer(val audioId: String, val position: Long, val chapter: String)

/**
 * The account: signing in and out, and when to exchange news with the server. All of it on the
 * main thread, and only the waiting for the network on others.
 */
class Cloud(private val app: Audo, private val core: Core, private val playback: Playback, private val vault: Vault, private val scope: CoroutineScope) {
    var account by mutableStateOf<Account?>(null)
        private set

    /** The address of whoever's history this is, also after signing out. */
    var owner by mutableStateOf(core.owner())
        private set

    var offer by mutableStateOf<Offer?>(null)

    /** Of the account, once they were asked for. */
    var devices by mutableStateOf(listOf<Device>())
        private set

    /** For the account screen: something slow is going on, and what went wrong the last time. */
    var busy by mutableStateOf(false)
        private set
    var problem by mutableStateOf<String?>(null)

    /** The address a code was sent to. */
    var codeSentTo by mutableStateOf<String?>(null)
        private set

    /** When the server was last asked, and how that went. */
    private class Last(val at: Long, val problem: String?)

    private var last by mutableStateOf<Last?>(null)
    private var restoring: Job? = null
    private var syncing: Job? = null
    private var again = false
    private var soon: Job? = null
    private var listening: Job? = null
    private var keeping: Job? = null

    private val device = Settings.Global.getString(app.contentResolver, Settings.Global.DEVICE_NAME) ?: Build.MODEL ?: "Android"

    private suspend fun <T> away(run: () -> T): T = withContext(Dispatchers.IO) { run() }

    /** Signs in with the token of last time. */
    fun restore() {
        if (!core.expectsAccount()) return
        restoring = scope.launch {
            account = away { vault.load()?.let(core::account) }
            if (account != null) return@launch sync()
            app.messages.subscriptionCount.first { it > 0 } // the screen isn't there yet
            app.say("Sign in again to stay in step with your other devices")
        }
    }

    fun state(): String {
        val last = last ?: return "Not synced yet"
        val ago = SystemClock.elapsedRealtime() - last.at
        return last.problem ?: if (ago < 90_000) "In step" else "In step ${length(ago)} ago"
    }

    // When to exchange news.

    /** Exchanges news now, or right after the exchange that is going on. */
    fun sync() {
        if (account == null) return
        if (syncing?.isActive == true) {
            again = true
            return
        }
        syncing = scope.launch {
            do {
                again = false
                val of = account ?: break
                synced(of) { of.sync() }
            } while (again)
        }
    }

    /** Call after anything that may have changed something. Waits a moment for more of it. */
    fun soon() {
        if (account == null || soon?.isActive == true) return
        soon = scope.launch {
            delay(700)
            if (away { runCatching(core::hasUnsent).getOrDefault(false) }) sync()
        }
    }

    /** Looks for a newer place before playing, but not for long. */
    fun beforePlay(play: () -> Unit) {
        val due = last?.let { SystemClock.elapsedRealtime() - it.at > if (it.problem == null) 3_000 else 60_000 } ?: true
        if (!due || account == null && restoring?.isActive != true) return play()
        scope.launch {
            withTimeoutOrNull(PATIENCE) {
                if (account == null) restoring?.join()
                sync()
                syncing?.join()
            }
            play()
        }
    }

    /** Call when playing starts. Until it stops, this tells the others, and hears at once if one of them starts. */
    fun playing() {
        sync() // so that the others stop
        keeping?.cancel()
        keeping = scope.launch {
            while (true) {
                delay(WHILE_PLAYING)
                if (!playback.playing) break
                sync()
            }
        }
        if (listening?.isActive == true) return
        listening = scope.launch {
            while (playback.playing) {
                val of = account ?: break
                if (!synced(of, quietly = true) { of.listen() }) delay(15_000)
            }
        }
    }

    /** False if that failed. */
    private suspend fun synced(of: Account, quietly: Boolean = false, exchange: () -> Boolean): Boolean {
        val (news, refusal) =
            try {
                away(exchange) to null
            } catch (e: Refusal) {
                false to e
            }
        // Signed out in the meantime, or someone else is here.
        if (account !== of) return refusal == null
        if (refusal != null && quietly) return false
        val before = last?.problem
        last = Last(SystemClock.elapsedRealtime(), refusal?.message)
        when (refusal) {
            null -> if (news) news()
            is Refusal.Offline -> {} // nothing to worry anyone with
            is Refusal.SignedOut -> {
                forget()
                app.say("This phone was signed out. Your history stays here")
            }
            else -> if (refusal.message != before) app.say("Syncing stopped: ${refusal.message}")
        }
        return refusal == null
    }

    private fun news() {
        when (val news = playback.news()) {
            News.Nothing -> {}
            is News.Follow -> offer = null
            News.TakenOver -> {
                offer = null
                app.say("Playing on another device")
            }
            is News.Offer -> playback.book?.let { offer = Offer(it.audioId, news.position, it.chapters[it.chapterAt(news.position)].title) }
        }
        app.refresh()
    }

    fun accept(offer: Offer) {
        this.offer = null
        if (playback.book?.audioId == offer.audioId) playback.seek(offer.position)
    }

    // What the account screen does.

    /** Goes on without the screen, which may be turned or left meanwhile. */
    private fun ask(work: suspend () -> Unit) {
        if (busy) return
        busy = true
        problem = null
        scope.launch {
            try {
                work()
            } catch (e: Refusal) {
                problem = e.message
            } catch (e: Trouble) {
                problem = e.message
            } catch (e: IOException) {
                problem = e.message ?: "$e"
            }
            busy = false
        }
    }

    fun signIn(server: String, email: String, password: String) = ask {
        enter(away { dev.audo.core.signIn(server, email, password, device) })
    }

    fun sendCode(server: String, email: String) = ask {
        codeSentTo = null
        away { dev.audo.core.sendCode(server, email) }
        codeSentTo = email
    }

    fun setPassword(server: String, email: String, code: String, password: String) = ask {
        enter(away { dev.audo.core.setPassword(server, email, code, password, device) })
    }

    /** Opens the browser, which opens the app again when it is done. */
    fun google(server: String) = ask {
        val page = Uri.parse(away { core.google(server) })
        try {
            app.startActivity(Intent(Intent.ACTION_VIEW, page).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        } catch (_: ActivityNotFoundException) {
            throw IOException("There is no browser on this phone")
        }
    }

    fun googleBack(link: String) = ask { enter(away { core.googleBack(link, device) }) }

    private suspend fun enter(who: SignedIn) {
        playback.pause() // the open book belongs to whoever was signed in before
        val entered = away { core.signedIn(who) }
        val kept = away { vault.save(who.token) }
        account = entered
        owner = who.email
        last = null
        offer = null
        codeSentTo = null
        playback.reopen()
        app.refresh()
        sync()
        app.say(if (kept) "Signed in as ${who.email}" else "Signed in, but only until the app is closed: this phone can't keep the key")
    }

    /** Forgets the token. What was listened to stays on this phone. */
    private fun forget() {
        account = null
        offer = null
        devices = listOf()
        vault.forget()
        app.attempt { core.forgetAccount() }
    }

    fun signOut() {
        val of = account ?: return
        forget()
        app.say("Signed out. Your history stays on this phone")
        scope.launch {
            try {
                away { of.signOut() }
            } catch (_: Refusal) {
                // Without a network it stays on the list of devices, until it is taken off there.
            }
        }
    }

    fun findDevices() = ask { account?.let { of -> devices = away { of.devices() } } }

    fun remove(device: Device) = ask {
        account?.let { of ->
            away { of.removeDevice(device.id) }
            devices = devices - device
        }
    }

    /** Everything the server knows, into a file that was just made for it. */
    fun saveCopy(file: Uri) = ask {
        val of = account ?: return@ask
        try {
            away {
                val all = of.export()
                val out = app.contentResolver.openOutputStream(file, "wt") ?: throw IOException("The file can't be written")
                out.use { it.write(all.toByteArray()) }
            }
            app.say("Saved")
        } catch (e: Exception) {
            away { runCatching { DocumentsContract.deleteDocument(app.contentResolver, file) } } // it would be empty
            throw e
        }
    }

    fun deleteAccount() = ask {
        val of = account ?: return@ask
        away { of.deleteEverything() }
        forget()
        owner = null
        app.say("Your account is deleted")
    }
}
