package dev.audo.audo

import android.app.Activity
import android.content.ComponentName
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import dev.audo.core.Bookmark
import dev.audo.core.Entry
import kotlinx.coroutines.flow.collectLatest

class MainActivity : ComponentActivity() {
    private var connection: ListenableFuture<MediaController>? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent { Look { Screens(application as Audo) } }
        if (savedInstanceState == null) back(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        back(intent)
    }

    /** From the browser, after signing in with Google. */
    private fun back(intent: Intent) {
        val app = application as Audo
        val link = intent.data?.takeIf { it.scheme == "audo" } ?: return
        if (app.failure == null) app.cloud.googleBack("$link")
    }

    override fun onStart() {
        super.onStart()
        val app = application as Audo
        if (app.failure != null) return
        // Holds the service, which stays by itself once something plays.
        connection = MediaController.Builder(this, SessionToken(this, ComponentName(this, PlaybackService::class.java))).buildAsync()
        app.rescanIfDue()
        app.cloud.sync()
    }

    override fun onStop() {
        connection?.let(MediaController::releaseFuture)
        connection = null
        super.onStop()
    }
}

enum class Screen { Library, Player, Settings, Account }

@Composable
fun Screens(app: Audo) {
    val ink = LocalInk.current
    app.failure?.let { return Failure(it) }
    var screen by rememberSaveable { mutableStateOf(Screen.Library) }
    var note by remember { mutableStateOf<Bookmark?>(null) }
    var away by remember { mutableStateOf<Entry?>(null) }
    val snackbar = remember { SnackbarHostState() }
    val choose = rememberFolderChooser(app)
    if (screen == Screen.Player && app.playback.book == null) screen = Screen.Library

    val view = LocalView.current
    val top = if (screen == Screen.Player) app.cover?.field ?: GREY else ink.paper
    SideEffect {
        val window = (view.context as? Activity)?.window ?: return@SideEffect
        WindowCompat.getInsetsController(window, view).isAppearanceLightStatusBars = top.luminance() > 0.35f
    }
    LaunchedEffect(app) {
        app.messages.collectLatest {
            val answer = snackbar.showSnackbar(it.text, it.action, duration = SnackbarDuration.Short)
            if (answer == SnackbarResult.ActionPerformed) it.run()
        }
    }
    BackHandler(screen != Screen.Library) { screen = Screen.Library }
    Box(Modifier.fillMaxSize().background(ink.paper)) {
        AnimatedContent(
            screen,
            transitionSpec = {
                if (targetState == Screen.Library) fadeIn() togetherWith slideOutVertically { it }
                else (slideInVertically { it }) togetherWith fadeOut()
            },
            label = "screen",
        ) {
            when (it) {
                Screen.Library ->
                    LibraryScreen(
                        app,
                        onOpen = { entry ->
                            if (entry.missing) {
                                away = entry
                            } else {
                                app.open(entry)
                                screen = Screen.Player
                            }
                        },
                        onPlayer = { screen = Screen.Player }, onSettings = { screen = Screen.Settings }, onChoose = choose,
                    )
                Screen.Player -> PlayerScreen(app, { screen = Screen.Library }) { note = it }
                Screen.Settings -> SettingsScreen(app, { screen = Screen.Library }, choose) { screen = Screen.Account }
                Screen.Account -> AccountScreen(app) { screen = Screen.Settings }
            }
        }
        Column(Modifier.align(Alignment.BottomCenter).systemBarsPadding().padding(bottom = if (screen == Screen.Player) 0.dp else 80.dp)) {
            app.cloud.offer?.takeIf { it.audioId == app.playback.book?.audioId }?.let { Elsewhere(it, app.cloud) }
            SnackbarHost(snackbar)
        }
    }
    note?.let { mark -> NoteDialog(mark, { note = null }) { app.setNote(mark, it) } }
    away?.let { Away(it) { away = null } }
}

/** Stays until it is answered, as it may have come while nobody looked. */
@Composable
private fun Elsewhere(offer: Offer, cloud: Cloud) {
    val paper = LocalInk.current.paper
    Snackbar(
        Modifier.padding(12.dp).semantics { liveRegion = LiveRegionMode.Polite },
        action = { TextButton({ cloud.accept(offer) }) { Words("Jump to ${offer.chapter}", weight = 600, color = paper, lines = 1) } },
        dismissAction = { IconTouch(Icons.close, "Stay here", { cloud.offer = null }) },
        actionOnNewLine = true,
    ) { Words("You listened on another device") }
}

/** Android's own folder picker. The permission lasts until it is taken back in the system's settings. */
@Composable
private fun rememberFolderChooser(app: Audo): () -> Unit {
    val launcher =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri: Uri? ->
            when {
                uri == null -> {}
                uri.authority != STORAGE -> app.say("Choose a folder in the phone's own storage or on its card.")
                else -> {
                    app.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    app.addFolder(uri.toString())
                }
            }
        }
    return { launcher.launch(null) }
}

@Composable
private fun Away(entry: Entry, onClose: () -> Unit) {
    val far = entry.progress?.let { "You are ${(it * 100).toInt()}% through it. " }.orEmpty()
    AlertDialog(
        onClose,
        confirmButton = { TextButton(onClose) { Words("OK", weight = 600) } },
        title = { Words("“${entry.title}” isn't on this phone", size = 24.sp, weight = 700) },
        text = { Words("${far}Put its files in one of your folders to go on listening here.") },
    )
}

@Composable
private fun Failure(why: String) {
    Column(Modifier.fillMaxSize().background(LocalInk.current.paper).systemBarsPadding().padding(28.dp)) {
        Words("Your library can't be opened", size = 34.sp, weight = 700)
        Words(why, Modifier.padding(top = 18.dp), 16.sp, color = LocalInk.current.dim)
    }
}
