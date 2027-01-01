package dev.audo.audo

import android.app.Application
import android.graphics.Bitmap
import android.os.SystemClock
import android.util.LruCache
import androidx.annotation.OptIn
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.extractor.DefaultExtractorsFactory
import androidx.media3.extractor.mp3.Mp3Extractor
import dev.audo.core.Bookmark
import dev.audo.core.Core
import dev.audo.core.Entry
import dev.audo.core.Files
import dev.audo.core.Picture
import dev.audo.core.Progress
import dev.audo.core.Question
import dev.audo.core.Stop
import dev.audo.core.Trouble
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** A cover, with the colour of the field behind it and of the words on that. */
class Cover(val image: ImageBitmap, val field: Color?, val words: Color?)

/** A line at the bottom of the screen, maybe with something to do about it. */
class Message(val text: String, val action: String? = null, val run: () -> Unit = {})

/** Everything that outlives the screen: the library, the player, and what the screens show of them. */
open class Audo : Application() {
    lateinit var core: Core
        private set
    lateinit var playback: Playback
        private set
    lateinit var bookPlayer: BookPlayer
        private set
    lateinit var cloud: Cloud
        private set

    /** Why nothing works, if the library can't be opened. */
    var failure by mutableStateOf<String?>(null)
        private set

    var entries by mutableStateOf(listOf<Entry>())
        private set
    var folders by mutableStateOf(listOf<String>())
        private set
    var questions by mutableStateOf(listOf<Question>())
        private set

    /** The entries were read at least once, so an empty list means there are no books. */
    var ready by mutableStateOf(false)
        private set
    var scanning by mutableStateOf(false)
        private set

    /** Files read so far, and how many there are to read. */
    var progress by mutableStateOf(0L to 0L)
        private set
    var unreadable by mutableStateOf(listOf<String>())
        private set

    /** Of the open book. */
    var cover by mutableStateOf<Cover?>(null)
        private set
    var bookmarks by mutableStateOf(listOf<Bookmark>())
        private set
    var history by mutableStateOf(listOf<Stop>())
        private set

    /** Seconds to skip back and forward. */
    var skips by mutableStateOf(15 to 30)
        private set

    val messages = MutableSharedFlow<Message>(extraBufferCapacity = 8)

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val covers = LruCache<String, Cover>(150) // about 0.5 MB each
    private val coverless = mutableSetOf<String>()
    private var scanAgain = false
    private var scanned = 0L

    protected open fun files(): Files = PhoneFiles(contentResolver)

    protected open fun vault() = Vault(File(filesDir, "token"))

    @OptIn(UnstableApi::class)
    protected open fun player(): Player {
        // Exact places in MP3s of changing bitrate, at the price of reading up to them once.
        val extractors = DefaultExtractorsFactory().setConstantBitrateSeekingEnabled(true)
            .setMp3ExtractorFlags(Mp3Extractor.FLAG_ENABLE_INDEX_SEEKING)
        val speech = AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_SPEECH).build()
        return ExoPlayer.Builder(this, DefaultMediaSourceFactory(this, extractors)).setAudioAttributes(speech, true)
            .setHandleAudioBecomingNoisy(true).setWakeMode(C.WAKE_MODE_LOCAL).build()
    }

    override fun onCreate() {
        super.onCreate()
        val db = File(filesDir, "library.db")
        try {
            core = Core(db.path, files())
        } catch (e: Trouble) {
            failure = e.message
            return
        }
        playback = Playback(core, player(), ::say)
        cloud = Cloud(this, core, playback, vault(), scope)
        playback.beforePlay = cloud::beforePlay
        playback.onStart = cloud::playing
        playback.onPick = cloud::soon
        playback.onStop = {
            refresh()
            cloud.sync()
        }
        readSkips()
        bookPlayer = BookPlayer(playback) { skips }
        scope.launch {
            read()
            openLast { entries }
        }
        cloud.restore()
    }

    /** Opens the book you listened to last, unless there is an open one. False if there is nothing to play. */
    fun openLast(all: () -> List<Entry> = { core.entries() }): Boolean {
        if (failure != null) return false
        if (playback.book == null) {
            attempt {
                all().filter { !it.missing && !it.finished && it.lastPlayed != null }.maxByOrNull { it.lastPlayed!! }?.let(::open)
            }
        }
        return playback.book != null
    }

    fun say(text: String) {
        messages.tryEmit(Message(text))
    }

    /** Does something with the library, and says so if it fails. */
    fun attempt(run: () -> Unit) {
        try {
            run()
        } catch (e: Trouble) {
            say("That didn't work: ${e.message}")
        }
    }

    /** Reads everything again that the screens show. */
    fun refresh() {
        scope.launch { read() }
    }

    private suspend fun read() {
        try {
            val (e, f, q) = withContext(Dispatchers.IO) { Triple(core.entries(), core.folders(), core.questions()) }
            entries = e
            folders = f
            questions = q
            ready = true
            readLists()
            cloud.soon()
        } catch (e: Trouble) {
            say("That didn't work: ${e.message}")
        }
    }

    private suspend fun readLists() {
        if (playback.book == null) return
        val (marks, stops) = withContext(Dispatchers.IO) { core.bookmarks() to core.history() }
        bookmarks = marks
        history = stops
    }

    /** Looks for new and changed files, unless that was just done. */
    fun rescanIfDue() {
        if (failure == null && (scanned == 0L || SystemClock.elapsedRealtime() - scanned > 10_000)) rescan()
    }

    fun rescan() {
        if (scanning) {
            scanAgain = true
            return
        }
        scanning = true
        progress = 0L to 0L
        scope.launch {
            val hear = object : Progress {
                override fun read(files: Long, of: Long) {
                    progress = files to of
                }
            }
            try {
                val scan = withContext(Dispatchers.IO) { core.rescan(hear) }
                unreadable = scan.unreadable
                if (scan.changed) {
                    forgetCovers()
                    filesChanged()
                }
            } catch (e: Trouble) {
                say("The folders can't be read: ${e.message}")
            }
            scanned = SystemClock.elapsedRealtime()
            read()
            scanning = false // after that, or the screen would say there are no books
            if (scanAgain) {
                scanAgain = false
                rescan()
            }
        }
    }

    /** The open book may have moved, or gained files. */
    private suspend fun filesChanged() {
        val open = playback.book ?: return
        if (playback.playing) return
        val now = withContext(Dispatchers.IO) { runCatching { core.book(open.audioId) }.getOrNull() }
        if (now != null && now != open && !playback.playing) attempt { playback.open(open.audioId) }
    }

    fun addFolder(path: String) {
        attempt { core.addFolder(path) }
        refresh()
        rescan()
    }

    fun removeFolder(path: String) {
        attempt { core.removeFolder(path) }
        refresh()
        rescan()
    }

    /** Gets a book ready to play. */
    fun open(entry: Entry) {
        if (playback.book?.audioId == entry.audioId) return
        attempt {
            playback.open(entry.audioId)
            cover = covers[entry.audioId]
            bookPlayer.art = null
            scope.launch {
                readLists()
                showCover(entry.audioId)
                if (lookupAllowed && withContext(Dispatchers.IO) { runCatching { core.lookUp(entry.audioId) }.getOrDefault(false) }) {
                    detailsChanged(entry.audioId)
                }
            }
        }
    }

    private suspend fun detailsChanged(audioId: String) {
        forgetCovers()
        read()
        withContext(Dispatchers.IO) { runCatching { core.book(audioId) }.getOrNull() }?.let(playback::showAs)
        showCover(audioId)
    }

    /** The small cover first, with its colour, and then the large one. */
    private suspend fun showCover(audioId: String) {
        val small = small(audioId)
        if (playback.book?.audioId != audioId) return
        cover = small
        if (small == null) return
        bookPlayer.art = withContext(Dispatchers.Default) { small.image.file() }
        val large = withContext(Dispatchers.IO) { runCatching { core.cover(audioId, 1200) }.getOrNull()?.let(::picture) } ?: return
        if (playback.book?.audioId == audioId) cover = Cover(large, small.field, small.words)
    }

    private fun ImageBitmap.file(): ByteArray {
        val pixels = IntArray(width * height).also { readPixels(it) }
        val bytes = ByteArrayOutputStream()
        Bitmap.createBitmap(pixels, width, height, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.JPEG, 90, bytes)
        return bytes.toByteArray()
    }

    /** The small cover at once, if it was loaded before. */
    fun known(audioId: String): Cover? = covers[audioId]

    suspend fun small(audioId: String): Cover? {
        covers[audioId]?.let { return it }
        if (audioId in coverless) return null
        val small = withContext(Dispatchers.IO) { runCatching { core.thumb(audioId) }.getOrNull()?.let { Cover(picture(it), color(it.field), color(it.words)) } }
        if (small == null) coverless += audioId else covers.put(audioId, small)
        return small
    }

    private fun color(argb: Int?) = argb?.let(::Color)

    private fun picture(p: Picture): ImageBitmap =
        Bitmap.createBitmap(p.width, p.height, Bitmap.Config.ARGB_8888).apply { copyPixelsFromBuffer(ByteBuffer.wrap(p.rgba)) }.asImageBitmap()

    private fun forgetCovers() {
        covers.evictAll()
        coverless.clear()
    }

    fun setFinished(entry: Entry, finished: Boolean) {
        attempt { core.setFinished(entry.audioId, finished) }
        refresh()
    }

    fun answer(question: Question, same: Boolean) {
        attempt { core.answer(question.a.audioId, question.b.audioId, same) }
        questions = questions - question
        refresh()
    }

    fun addBookmark(note: (Bookmark) -> Unit) = attempt {
        val at = playback.now()
        val mark = Bookmark(core.addBookmark(at, ""), at, "")
        messages.tryEmit(Message("Bookmark at ${clock(at)}", "Add note") { note(mark) })
        refresh()
    }

    fun setNote(mark: Bookmark, note: String) {
        attempt { core.setNote(mark.id, note) }
        refresh()
    }

    fun deleteBookmark(mark: Bookmark) {
        attempt { core.deleteBookmark(mark.id) }
        messages.tryEmit(
            Message("Bookmark deleted", "Undo") {
                attempt { core.addBookmark(mark.position, mark.note) }
                refresh()
            },
        )
        refresh()
    }

    private fun readSkips() {
        val seconds = { key: String, or: Int -> core.setting(key)?.toIntOrNull() ?: or }
        skips = seconds("skip_back", 15) to seconds("skip_forward", 30)
    }

    fun setSkips(back: Int, forward: Int) {
        attempt {
            core.setSetting("skip_back", "$back")
            core.setSetting("skip_forward", "$forward")
        }
        readSkips()
        playback.onChange()
    }

    var lookupAllowed: Boolean
        get() = core.setting("lookup") != "off"
        set(yes) = attempt { core.setSetting("lookup", if (yes) null else "off") }

    var sort: String
        get() = core.setting("sort") ?: "Title"
        set(to) = attempt { core.setSetting("sort", to) }
}
