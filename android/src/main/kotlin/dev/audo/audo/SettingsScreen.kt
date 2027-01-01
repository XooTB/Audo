package dev.audo.audo

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Switch
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable
fun SettingsScreen(app: Audo, onBack: () -> Unit, onChoose: () -> Unit, onAccount: () -> Unit) {
    val ink = LocalInk.current
    Column(
        Modifier.fillMaxSize().background(ink.paper).statusBarsPadding().verticalScroll(rememberScrollState()).navigationBarsPadding(),
    ) {
        IconTouch(Icons.back, "Back to the library", onBack, Modifier.padding(4.dp))
        Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp)) {
            Words("Folders", Modifier.padding(bottom = 4.dp), 27.sp, 700)
            Words("Your files are only read, never changed.", color = ink.dim)
            for (folder in app.folders) {
                Row(Modifier.heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
                    Words(folderName(folder), Modifier.weight(1f), 16.sp, 600, lines = 2)
                    IconTouch(Icons.close, "Remove ${folderName(folder)}", { app.removeFolder(folder) })
                }
            }
            Button(onChoose, Modifier.padding(top = 8.dp)) { Words("Add folder", size = 16.sp, weight = 600) }
            if (app.scanning) {
                val (done, all) = app.progress
                Words(if (all > 0) "Reading $done of $all files" else "Looking for books", Modifier.padding(top = 12.dp), color = ink.dim)
            }

            Words("Sync", Modifier.padding(top = 32.dp, bottom = 4.dp), 27.sp, 700)
            if (app.cloud.account == null) {
                Words("Keep your place, bookmarks and history in step on all your devices.", color = ink.dim)
                Button(onAccount, Modifier.padding(top = 8.dp)) { Words("Sign in or create account", size = 16.sp, weight = 600) }
            } else {
                Row(Modifier.clickable(role = Role.Button, onClick = onAccount).heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
                        Words(app.cloud.owner.orEmpty(), size = 16.sp, weight = 600, lines = 2)
                        Words(app.cloud.state(), color = ink.dim)
                    }
                    Words("Manage", Modifier.padding(horizontal = 12.dp), weight = 600)
                }
            }

            Words("Skipping", Modifier.padding(top = 32.dp), 27.sp, 700)
            val (back, forward) = app.skips
            Setting("Back") { Choice("$back seconds", "Skip back", listOf(5, 10, 15, 30).map { "$it seconds" to { app.setSkips(it, forward) } }) }
            Setting("Forward") { Choice("$forward seconds", "Skip forward", listOf(10, 15, 30, 60).map { "$it seconds" to { app.setSkips(back, it) } }) }

            Words("Missing details", Modifier.padding(top = 32.dp), 27.sp, 700)
            var lookup by remember { mutableStateOf(app.lookupAllowed) }
            Row(
                Modifier.fillMaxWidth().toggleable(lookup, role = Role.Switch) {
                    lookup = it
                    app.lookupAllowed = it
                }.padding(vertical = 8.dp),
                Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
            ) {
                Words("Look up missing authors and covers at Open Library when a book is opened. It then sees which book that is.", Modifier.weight(1f))
                Switch(lookup, null)
            }

            if (app.unreadable.isNotEmpty()) {
                Words("Files that can't be played", Modifier.padding(top = 32.dp), 27.sp, 700)
                for (line in app.unreadable.take(50)) Words(line.substringAfter("/tree/").substringAfter('/'), Modifier.padding(top = 8.dp), color = ink.dim)
            }
        }
    }
}

@Composable
private fun Setting(name: String, choice: @Composable () -> Unit) {
    Row(Modifier.heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
        Words(name, Modifier.weight(1f), 16.sp)
        choice()
    }
}
