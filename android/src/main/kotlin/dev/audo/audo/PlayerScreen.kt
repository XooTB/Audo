package dev.audo.audo

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.max
import androidx.compose.ui.unit.min
import androidx.compose.ui.unit.sp
import dev.audo.core.Book
import dev.audo.core.Bookmark

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PlayerScreen(app: Audo, onBack: () -> Unit, onNote: (Bookmark) -> Unit) {
    val book = app.playback.book ?: return
    val ink = LocalInk.current
    var lists by remember { mutableStateOf(false) }
    BoxWithConstraints(Modifier.fillMaxSize().background(ink.paper)) {
        val (width, height) = maxWidth to maxHeight
        if (width > height) {
            Row(Modifier.fillMaxSize()) {
                Field(app, onBack, min(width / 2 - 96.dp, height - 72.dp), Modifier.weight(1f).fillMaxHeight())
                Column(Modifier.weight(1f).statusBarsPadding()) {
                    Info(app, book, onNote, Modifier.weight(1f))
                    Strip(app, book) { lists = true }
                }
            }
        } else {
            Column(Modifier.fillMaxSize()) {
                // On a small phone the cover gives way, so that every button stays in sight.
                val side = min(min(width - 96.dp, height * 0.36f), max(height - 560.dp, 140.dp))
                Field(app, onBack, side, Modifier.fillMaxWidth())
                Info(app, book, onNote, Modifier.weight(1f))
                Strip(app, book) { lists = true }
            }
        }
    }
    if (lists) {
        ModalBottomSheet(
            { lists = false }, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = ink.paper, contentColor = ink.ink,
        ) { Lists(app, book, onNote) { lists = false } }
    }
}

/** The cover on its colour. */
@Composable
private fun Field(app: Audo, onBack: () -> Unit, side: Dp, modifier: Modifier) {
    val field = app.cover?.field ?: GREY
    val words = app.cover?.words ?: ON_GREY
    CompositionLocalProvider(LocalContentColor provides words) {
        Box(modifier.background(field).statusBarsPadding()) {
            Box(Modifier.align(Alignment.Center).padding(top = 20.dp, bottom = 28.dp).size(side), Alignment.Center) {
                val cover = app.cover
                if (cover != null) {
                    Image(cover.image, "Cover", Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
                } else {
                    val title = app.playback.book?.title.orEmpty()
                    Box(Modifier.fillMaxSize().background(words.copy(alpha = 0.1f)).padding(20.dp).clearAndSetSemantics {}) { Words(title, size = 34.sp, weight = 700, lines = 5) }
                }
            }
            IconTouch(Icons.back, "Back to the library", onBack, Modifier.padding(4.dp))
        }
    }
}

@Composable
private fun Info(app: Audo, book: Book, onNote: (Bookmark) -> Unit, modifier: Modifier) {
    val ink = LocalInk.current
    val playback = app.playback
    BoxWithConstraints(modifier) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).heightIn(min = maxHeight).padding(horizontal = 24.dp, vertical = 16.dp),
            Arrangement.SpaceEvenly,
        ) {
            Column {
                Words(book.title, size = if (book.title.length > 32) 25.sp else 32.sp, weight = 700, lines = 3)
                if (book.byline().isNotEmpty()) Words(book.byline(), Modifier.padding(top = 4.dp), 16.sp, 600, lines = 2)
            }
            Place(playback, book)
            Row(Modifier.fillMaxWidth(), Arrangement.SpaceEvenly, Alignment.CenterVertically) {
                val (back, forward) = app.skips
                IconTouch(Icons.previous, "Previous chapter", { playback.skipChapter(false) })
                Touch("Back $back seconds", { playback.skip(-back * 1000L) }, size = 60.dp) { Words("−$back", size = 19.sp, weight = 700) }
                PlayButton(playback.playing, ink.ink, ink.paper, 80.dp, playback::toggle)
                Touch("Forward $forward seconds", { playback.skip(forward * 1000L) }, size = 60.dp) { Words("+$forward", size = 19.sp, weight = 700) }
                IconTouch(Icons.next, "Next chapter", { playback.skipChapter(true) })
            }
            Row(Modifier.fillMaxWidth(), Arrangement.Center, Alignment.CenterVertically) {
                Choice(speedText(playback.speed), "Speed", SPEEDS.map { speedText(it) to { playback.changeSpeed(it) } })
                val sleep =
                    when (val s = playback.sleep) {
                        null -> "Sleep"
                        is Sleep.Time -> "Sleep in ${clock(s.left)}"
                        is Sleep.Chapter -> "After chapter"
                    }
                Choice(sleep, "Sleep timer", SLEEPS.map { "$it minutes" to { playback.sleepIn(it) } } +
                    ("End of chapter" to { playback.sleepAfterChapter() }) + ("Off" to { playback.stayAwake() }))
                Box(Modifier.clickable(role = Role.Button) { app.addBookmark(onNote) }.heightIn(min = 48.dp).padding(horizontal = 12.dp), Alignment.Center) {
                    Words("Bookmark", weight = 600)
                }
            }
        }
    }
}

private val SPEEDS = listOf(0.75, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0)
private val SLEEPS = listOf(10, 15, 30, 45, 60)

/** The chapter and how far you are in it. */
@Composable
private fun Place(playback: Playback, book: Book) {
    var wanted by remember(book.audioId) { mutableStateOf<Long?>(null) }
    // While dragging, stay in the chapter that was touched.
    val chapter = book.chapterAt(wanted ?: playback.position)
    val start = book.chapters[chapter].start
    val end = book.chapterEnd(chapter)
    val position = wanted ?: playback.position
    val at = { part: Float -> start + (part * (end - start - 1)).toLong() }
    Column(Modifier.padding(top = 12.dp)) {
        Words(book.chapters[chapter].title, size = 20.sp, weight = 700, lines = 1)
        TickLine(
            (position - start).toFloat() / (end - start).coerceAtLeast(1), "${clock(position - start)} of ${clock(end - start)}",
            onMove = { wanted = at(it) },
            onDone = {
                playback.seek(at(it))
                wanted = null
            },
        )
        Row {
            Words(clock(position - start), Modifier.weight(1f), color = LocalInk.current.dim)
            Words("−" + clock(end - position), color = LocalInk.current.dim)
        }
    }
}

/** Always in sight, whatever the size of the screen: the way to the chapters, and what is left of the book. */
@Composable
private fun Strip(app: Audo, book: Book, onClick: () -> Unit) {
    val ink = LocalInk.current
    val playback = app.playback
    val done = playback.position * 100 / book.duration.coerceAtLeast(1)
    val left = length(((book.duration - playback.position) / playback.speed).toLong())
    Column(Modifier.clickable(onClickLabel = "Open chapters, bookmarks and history", role = Role.Button, onClick = onClick)) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(ink.rule))
        Row(Modifier.navigationBarsPadding().height(60.dp).padding(horizontal = 24.dp), verticalAlignment = Alignment.CenterVertically) {
            Words("Chapters", size = 16.sp, weight = 700)
            Icon(Icons.up, null, Modifier.padding(start = 6.dp).size(20.dp))
            Box(Modifier.weight(1f), Alignment.CenterEnd) { Words("$done%, $left left", color = ink.dim, lines = 1) }
        }
    }
}

@Composable
private fun Lists(app: Audo, book: Book, onNote: (Bookmark) -> Unit, onClose: () -> Unit) {
    val ink = LocalInk.current
    val playback = app.playback
    var tab by remember { mutableStateOf("Chapters") }
    val go = { to: Long ->
        playback.seek(to)
        onClose()
    }
    val where = { at: Long -> "${clock(at)}, ${book.chapters[book.chapterAt(at)].title}" }
    Column(Modifier.fillMaxWidth().fillMaxHeight(0.85f)) {
        Row(Modifier.padding(horizontal = 12.dp)) {
            for (name in listOf("Chapters", "Bookmarks", "History")) {
                Box(Modifier.selectable(tab == name, role = Role.Tab) { tab = name }.padding(12.dp)) {
                    Words(name, size = 18.sp, weight = 700, color = if (tab == name) ink.ink else ink.dim)
                }
            }
        }
        when (tab) {
            "Chapters" -> {
                val now = book.chapterAt(playback.position)
                val state = remember { LazyListState((now - 2).coerceAtLeast(0)) }
                LazyColumn(state = state) {
                    itemsIndexed(book.chapters) { i, chapter ->
                        val here = i == now
                        Row(
                            Modifier.selectable(here) { go(chapter.start) }.heightIn(min = 48.dp).padding(horizontal = 24.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Words(chapter.title, Modifier.weight(1f), 16.sp, if (here) 700 else 400, if (here) ink.ink else ink.dim, 2)
                            Words(clock(book.chapterEnd(i) - chapter.start), Modifier.padding(start = 16.dp), 16.sp, if (here) 700 else 400, if (here) ink.ink else ink.dim)
                        }
                    }
                }
            }
            "Bookmarks" -> {
                if (app.bookmarks.isEmpty()) Words("Touch Bookmark while listening to keep a spot.", Modifier.padding(24.dp, 12.dp), color = ink.dim)
                LazyColumn {
                    itemsIndexed(app.bookmarks) { _, mark ->
                        val place = where(mark.position)
                        Jump(mark.note.ifEmpty { place }, if (mark.note.isEmpty()) null else place, { go(mark.position) }) {
                            IconTouch(Icons.edit, "Edit note", { onNote(mark) })
                            IconTouch(Icons.delete, "Delete", { app.deleteBookmark(mark) })
                        }
                    }
                }
            }
            else -> {
                if (app.history.isEmpty()) Words("Every place you stopped at, to go back to.", Modifier.padding(24.dp, 12.dp), color = ink.dim)
                LazyColumn {
                    itemsIndexed(app.history) { _, stop ->
                        Jump(where(stop.position), "${whenText(stop.at)}, ${length(stop.listened)} listened", { go(stop.position) })
                    }
                }
            }
        }
    }
}

@Composable
private fun Jump(title: String, about: String?, onClick: () -> Unit, more: @Composable () -> Unit = {}) {
    Row(Modifier.clickable(onClick = onClick).heightIn(min = 56.dp).padding(start = 24.dp, end = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
            Words(title, size = 16.sp, weight = 600, lines = 2)
            if (about != null) Words(about, color = LocalInk.current.dim, lines = 1)
        }
        more()
    }
}

@Composable
fun NoteDialog(mark: Bookmark, onClose: () -> Unit, onSave: (String) -> Unit) {
    var note by remember { mutableStateOf(mark.note) }
    AlertDialog(
        onClose,
        confirmButton = {
            TextButton({
                onClose()
                onSave(note.trim())
            }) { Words("Save", weight = 600) }
        },
        dismissButton = { TextButton(onClose) { Words("Cancel", weight = 600) } },
        title = { Words("Note at ${clock(mark.position)}", size = 24.sp, weight = 700) },
        text = { OutlinedTextField(note, { note = it }, Modifier.semantics { contentDescription = "Note" }) },
    )
}
