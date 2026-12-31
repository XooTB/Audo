package dev.audo.audo

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.audo.core.Entry
import dev.audo.core.Question

private val SORTS = listOf("Title", "Author", "Recent", "Length")

enum class Section(val title: String, val holds: (Entry) -> Boolean) {
    Listening("Listening", { it.progress != null && !it.finished && !it.missing }),
    All("All books", { !it.missing }),
    Finished("Finished", { it.finished && !it.missing }),
    Elsewhere("Elsewhere", { it.missing }),
}

@Composable
fun LibraryScreen(app: Audo, onOpen: (Entry) -> Unit, onPlayer: () -> Unit, onSettings: () -> Unit, onChoose: () -> Unit) {
    val ink = LocalInk.current
    var chosen by rememberSaveable { mutableStateOf<Section?>(null) }
    var query by rememberSaveable { mutableStateOf("") }
    var sort by remember { mutableStateOf(app.sort) }
    var question by remember { mutableStateOf<Question?>(null) }
    val sections = Section.entries.map { it to app.entries.count(it.holds) }.filter { (s, n) -> n > 0 || s == Section.All }
    // Start with what is being listened to, and leave a section only when it is gone.
    val section = sections.map { it.first }.let { all -> chosen?.takeIf { it in all } ?: all.first() }
    LaunchedEffect(app.ready) { if (app.ready && chosen == null) chosen = section }
    val shown = remember(app.entries, section, query, sort) { list(app, section, query, sort) }

    Column(Modifier.fillMaxSize().background(ink.paper).statusBarsPadding()) {
        Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 10.dp).padding(top = 8.dp)) {
            for ((s, count) in sections) {
                val here = s == section
                Row(
                    Modifier.selectable(here, role = Role.Tab) {
                        chosen = s
                        query = ""
                    }.padding(horizontal = 10.dp, vertical = 8.dp).semantics(true) { contentDescription = "${s.title}, $count" },
                ) {
                    Words(s.title, Modifier.clearAndSetSemantics {}, 27.sp, 700, if (here) ink.ink else ink.dim)
                    Words("$count", Modifier.padding(start = 4.dp, top = 3.dp).clearAndSetSemantics {}, 12.sp, 600, if (here) ink.ink else ink.dim)
                }
            }
        }
        Row(Modifier.padding(start = 20.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (app.entries.isEmpty()) Spacer(Modifier.weight(1f)) else Search(query, Modifier.weight(1f)) { query = it }
            if (app.entries.isNotEmpty() && (section != Section.Listening || query.isNotBlank())) {
                Choice(sort, "Sort by", SORTS.map { it to { app.sort = it; sort = it } })
            }
            IconTouch(Icons.menu, "Settings", onSettings)
        }
        app.questions.firstOrNull()?.let {
            Row(Modifier.clickable(role = Role.Button) { question = it }.padding(horizontal = 20.dp).heightIn(min = 40.dp), verticalAlignment = Alignment.CenterVertically) {
                Words("Two books may be the same. ", color = ink.dim, lines = 1)
                BasicWords("Compare", LocalTextStyle.current.copy(color = ink.ink, textDecoration = TextDecoration.Underline))
            }
        }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                shown.isNotEmpty() -> Books(app, shown, "$section$query$sort", onOpen)
                !app.ready -> {}
                query.isNotBlank() -> Notice("Nothing found", "No title, author or narrator matches.")
                app.entries.isNotEmpty() -> Notice("Nothing here yet", "Books turn up here by themselves.")
                app.folders.isEmpty() -> Welcome(app, onChoose)
                app.scanning -> {
                    val (done, all) = app.progress
                    Notice("Reading your books", "This takes a while only the first time." + if (all > 0) "\n\n$done of $all files" else "")
                }
                else -> Notice("No books here", "Nothing in this folder can be played. Choose another one in the settings.", "Settings", onSettings)
            }
        }
        if (app.playback.book != null) Bar(app, onPlayer) else Spacer(Modifier.navigationBarsPadding())
    }
    question?.let { SameBook(it, { question = null }) { same -> app.answer(it, same) } }
}

private fun list(app: Audo, section: Section, query: String, sort: String): List<Entry> {
    // Searching looks everywhere, whatever is selected.
    val all = if (query.isBlank()) app.entries.filter(section.holds) else app.core.search(query)
    return when {
        query.isBlank() && section == Section.Listening -> all.sortedByDescending { it.lastPlayed }
        sort == "Author" -> all.sortedBy { it.author?.lowercase() ?: "\uFFFF" }
        sort == "Recent" -> all.sortedByDescending { it.lastPlayed ?: 0 }
        sort == "Length" -> all.sortedByDescending { it.duration }
        else -> all // they come sorted by title
    }
}

@Composable
private fun BasicWords(text: String, style: TextStyle) = androidx.compose.foundation.text.BasicText(text, style = style)

@Composable
private fun Search(query: String, modifier: Modifier, onChange: (String) -> Unit) {
    val ink = LocalInk.current
    BasicTextField(
        query, onChange,
        modifier.heightIn(min = 48.dp).drawBehind { drawRect(ink.ink, Offset(0f, size.height - 6.dp.toPx()), Size(size.width, 2.dp.toPx())) }
            .semantics { contentDescription = "Search" },
        singleLine = true,
        textStyle = LocalTextStyle.current.copy(color = ink.ink, fontSize = 16.sp),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        cursorBrush = SolidColor(ink.ink),
    ) { field ->
        Row(Modifier.height(48.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.search, null, Modifier.size(22.dp), ink.dim)
            Box(Modifier.weight(1f).padding(start = 8.dp)) {
                if (query.isEmpty()) Words("Title, author or narrator", color = ink.dim, lines = 1)
                field()
            }
            if (query.isNotEmpty()) IconTouch(Icons.close, "Clear", { onChange("") }, size = 40.dp)
        }
    }
}

/** A word that opens a menu. */
@Composable
fun Choice(word: String, name: String, options: List<Pair<String, () -> Unit>>, modifier: Modifier = Modifier) {
    var open by remember { mutableStateOf(false) }
    Box(modifier) {
        Row(
            Modifier.clickable(onClickLabel = name, role = Role.DropdownList) { open = true }.heightIn(min = 48.dp).padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Words(word, weight = 600, lines = 1)
            Icon(Icons.down, null, Modifier.padding(start = 2.dp).size(20.dp))
        }
        DropdownMenu(open, { open = false }) {
            for ((label, run) in options) {
                DropdownMenuItem({ Words(label, size = 16.sp) }, {
                    open = false
                    run()
                })
            }
        }
    }
}

@Composable
private fun Books(app: Audo, books: List<Entry>, key: String, onOpen: (Entry) -> Unit) {
    val state = rememberLazyGridState()
    LaunchedEffect(key) { state.scrollToItem(0) }
    LazyVerticalGrid(
        GridCells.Adaptive(150.dp),
        state = state,
        contentPadding = PaddingValues(20.dp, 14.dp, 20.dp, 24.dp),
        horizontalArrangement = Arrangement.spacedBy(20.dp),
        verticalArrangement = Arrangement.spacedBy(22.dp),
    ) {
        items(books, { it.audioId }) { BookCell(app, it) { onOpen(it) } }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun BookCell(app: Audo, entry: Entry, onOpen: () -> Unit) {
    val ink = LocalInk.current
    var menu by remember { mutableStateOf(false) }
    val cover by produceState(app.known(entry.audioId), entry.audioId, app.scanning) { value = app.small(entry.audioId) }
    val far = entry.progress?.takeIf { !entry.finished }
    val spoken = listOfNotNull(entry.title, entry.author?.let { "by $it" }, length(entry.duration), far?.let { "${(it * 100).toInt()}% listened" })
    Column(
        Modifier.combinedClickable(onLongClickLabel = "More", onLongClick = { menu = true }, role = Role.Button, onClick = onOpen)
            .semantics(true) { contentDescription = spoken.joinToString(", ") }.alpha(if (entry.missing) 0.55f else 1f),
    ) {
        Box(Modifier.fillMaxWidth().aspectRatio(1f).background(ink.faint)) {
            val image = cover?.image
            if (image != null) {
                Image(image, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
            } else {
                Words(entry.title, Modifier.padding(12.dp).clearAndSetSemantics {}, 20.sp, 700, ink.dim, 5)
            }
            if (far != null) {
                Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(5.dp).background(ink.ink.copy(alpha = 0.3f).compositeOver(ink.paper)))
                Box(Modifier.align(Alignment.BottomStart).fillMaxWidth(far.toFloat()).height(5.dp).background(ink.ink))
            }
            DropdownMenu(menu, { menu = false }) {
                DropdownMenuItem({ Words(if (entry.finished) "Mark as not finished" else "Mark as finished", size = 16.sp) }, {
                    menu = false
                    app.setFinished(entry, !entry.finished)
                })
            }
        }
        Words(entry.title, Modifier.padding(top = 8.dp).clearAndSetSemantics {}, weight = 700, lines = 2)
        entry.author?.let { Words(it, Modifier.clearAndSetSemantics {}, color = ink.dim, lines = 1) }
    }
}

/** The open book, on its colour. */
@Composable
private fun Bar(app: Audo, onPlayer: () -> Unit) {
    val playback = app.playback
    val book = playback.book ?: return
    val field = app.cover?.field ?: GREY
    val words = app.cover?.words ?: ON_GREY
    val chapter = book.chapters[book.chapterAt(playback.position)].title
    val left = length(((book.duration - playback.position) / playback.speed).toLong())
    Row(
        Modifier.fillMaxWidth().background(field).navigationBarsPadding().height(80.dp).clickable(onClickLabel = "Open the player", onClick = onPlayer),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        app.cover?.let { Image(it.image, null, Modifier.fillMaxHeight().aspectRatio(1f), contentScale = ContentScale.Crop) }
        Column(Modifier.weight(1f).padding(start = 18.dp, end = 12.dp)) {
            Words(book.title, size = 18.sp, weight = 700, color = words, lines = 1)
            Words("$left left, $chapter", color = words.copy(alpha = 0.84f).compositeOver(field), lines = 1)
        }
        PlayButton(playback.playing, words, field, 52.dp, playback::toggle)
        Spacer(Modifier.width(20.dp))
    }
}

/** Big words, a line of explanation and maybe a button, on the left as everything is. */
@Composable
private fun Notice(title: String, text: String, button: String? = null, onClick: () -> Unit = {}, more: @Composable () -> Unit = {}) {
    Column(Modifier.fillMaxSize().padding(28.dp), Arrangement.spacedBy(18.dp, Alignment.CenterVertically)) {
        Words(title, size = 34.sp, weight = 700)
        Words(text, size = 16.sp, color = LocalInk.current.dim)
        if (button != null) Button(onClick) { Words(button, size = 16.sp, weight = 600) }
        more()
    }
}

@Composable
private fun Welcome(app: Audo, onChoose: () -> Unit) {
    Notice(
        "Your audiobooks, on every device", "Choose the folder they are in. The files stay where they are and are never changed.", "Choose folder", onChoose,
    ) {
        var lookup by remember { mutableStateOf(app.lookupAllowed) }
        Row(Modifier.selectable(lookup, role = Role.Checkbox) { lookup = !lookup; app.lookupAllowed = lookup }, verticalAlignment = Alignment.CenterVertically) {
            Checkbox(lookup, null)
            Words("Look up missing authors and covers at Open Library. It then sees which books those are.", Modifier.padding(start = 12.dp), color = LocalInk.current.dim)
        }
    }
}

@Composable
private fun SameBook(question: Question, onClose: () -> Unit, onAnswer: (Boolean) -> Unit) {
    val answer = { same: Boolean ->
        onClose()
        onAnswer(same)
    }
    AlertDialog(
        onClose,
        confirmButton = { TextButton({ answer(true) }) { Words("Same", weight = 600) } },
        dismissButton = {
            TextButton(onClose) { Words("Later", weight = 600) }
            TextButton({ answer(false) }) { Words("Different", weight = 600) }
        },
        title = { Words("Is this the same recording?", size = 24.sp, weight = 700) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Words("If it is, they share your place, bookmarks and history.")
                for (copy in listOf(question.a, question.b)) {
                    Column {
                        Words(copy.title, weight = 700, color = LocalInk.current.ink)
                        for (line in copy.about + length(copy.duration)) Words(line)
                    }
                }
            }
        },
    )
}
