package dev.audo.audo

import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Signing in, a new account or password, and what there is to do once signed in. */
@Composable
fun AccountScreen(app: Audo, onBack: () -> Unit) {
    val cloud = app.cloud
    var email by rememberSaveable { mutableStateOf(cloud.owner.orEmpty()) }
    var server by rememberSaveable { mutableStateOf(app.core.suggestedServer().orEmpty()) }
    // Reading the mail takes people out of the app, and the system may close it meanwhile.
    var renewing by rememberSaveable { mutableStateOf(false) }
    var sent by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(cloud.codeSentTo) { if (cloud.codeSentTo != null) sent = true }
    LaunchedEffect(cloud.account) { cloud.problem = null }
    val back = {
        cloud.problem = null
        if (renewing && cloud.account == null) renewing = false else onBack()
    }
    BackHandler(onBack = back)
    Column(
        Modifier.fillMaxSize().background(LocalInk.current.paper).statusBarsPadding().navigationBarsPadding().imePadding().verticalScroll(rememberScrollState()),
    ) {
        IconTouch(Icons.back, "Back", back, Modifier.padding(4.dp))
        Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp)) {
            when {
                cloud.account != null -> Manage(app)
                renewing -> NewPassword(cloud, server, email, sent) { email = it }
                else ->
                    SignIn(app, server, email, { server = it }, { email = it }) {
                        cloud.problem = null
                        sent = false
                        renewing = true
                    }
            }
        }
    }
}

@Composable
private fun Head(title: String, text: String) {
    Words(title, size = 34.sp, weight = 700)
    Words(text, Modifier.padding(top = 10.dp), 16.sp, color = LocalInk.current.dim)
}

@Composable
private fun SignIn(app: Audo, server: String, email: String, onServer: (String) -> Unit, onEmail: (String) -> Unit, onRenew: () -> Unit) {
    val cloud = app.cloud
    var password by remember { mutableStateOf("") }
    val known = remember { app.core.hasPublicServer() }
    var own by rememberSaveable { mutableStateOf(!known) }
    val go = { cloud.signIn(server, email, password) }
    Head("Sign in", "Your places, bookmarks and shelves go to the server. Your books never do.")
    Line("Email address", email, onEmail, KeyboardType.Email, ContentType.EmailAddress)
    Line("Password", password, { password = it }, KeyboardType.Password, ContentType.Password, if (own) null else go)
    if (own) Line("Server address", server, onServer, KeyboardType.Uri, done = go) else Act("Use another server", cloud) { own = true }
    Problem(cloud)
    Button(go, Modifier.padding(top = 20.dp, bottom = 8.dp), enabled = !cloud.busy) { Words("Sign in", size = 16.sp, weight = 600) }
    Act("Create account or reset password", cloud, onRenew)
    Act("Continue with Google", cloud) { cloud.google(server) }
}

/** A code shows that the address is theirs. That makes a new account, or a new password for an old one. */
@Composable
private fun NewPassword(cloud: Cloud, server: String, email: String, sent: Boolean, onEmail: (String) -> Unit) {
    var code by rememberSaveable { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    val send = { cloud.sendCode(server, email) }
    val go = { cloud.setPassword(server, email, code, password) }
    Head("New account or password", "A code comes by email. With it you choose your password.")
    Line("Email address", email, onEmail, KeyboardType.Email, ContentType.EmailAddress, if (sent) null else send)
    if (sent) {
        Line("Code from the email", code, { code = it }, KeyboardType.Number)
        Line("New password, at least 8 characters", password, { password = it }, KeyboardType.Password, ContentType.NewPassword, go)
    }
    Problem(cloud)
    Button(if (sent) go else send, Modifier.padding(top = 20.dp, bottom = 8.dp), enabled = !cloud.busy) {
        Words(if (sent) "Continue" else "Send code", size = 16.sp, weight = 600)
    }
    if (sent) Act("Send another code", cloud, send)
}

@Composable
private fun Manage(app: Audo) {
    val cloud = app.cloud
    var deleting by remember { mutableStateOf(false) }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { it?.let(cloud::saveCopy) }
    LaunchedEffect(cloud.account) { cloud.findDevices() }
    Head(cloud.owner.orEmpty(), cloud.state())
    Problem(cloud)
    Words("Devices", Modifier.padding(top = 32.dp, bottom = 4.dp), 27.sp, 700)
    for (device in cloud.devices) {
        Row(Modifier.heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
                Words(device.name, size = 16.sp, weight = 600, lines = 2)
                Words(if (device.`this`) "This phone" else "Last seen: ${whenText(device.seenAt)}", color = LocalInk.current.dim)
            }
            if (!device.`this`) {
                TextButton({ cloud.remove(device) }, Modifier.semantics { contentDescription = "Sign out ${device.name}" }, !cloud.busy) {
                    Words("Sign out", weight = 600)
                }
            }
        }
    }
    Words("Account", Modifier.padding(top = 32.dp, bottom = 4.dp), 27.sp, 700)
    Act("Save a copy of everything", cloud) { save.launch("audiobook-history.json") }
    Act("Sign out of this phone", cloud, cloud::signOut)
    Act("Delete account", cloud) { deleting = true }
    if (deleting) {
        AlertDialog(
            { deleting = false },
            confirmButton = {
                TextButton({
                    deleting = false
                    cloud.deleteAccount()
                }) { Words("Delete account", weight = 600) }
            },
            dismissButton = { TextButton({ deleting = false }) { Words("Cancel", weight = 600) } },
            title = { Words("Delete your account?", size = 24.sp, weight = 700) },
            text = {
                Words("Everything about you is deleted from the server, and your other devices are signed out. This can't be undone. What is on this phone stays.")
            },
        )
    }
}

@Composable
private fun Problem(cloud: Cloud) {
    val text = cloud.problem ?: return
    Words(text, Modifier.padding(top = 16.dp).semantics { liveRegion = LiveRegionMode.Assertive }, 16.sp, 700)
}

/** A line of words to touch. */
@Composable
private fun Act(text: String, cloud: Cloud, run: () -> Unit) {
    Box(Modifier.fillMaxWidth().clickable(!cloud.busy, role = Role.Button, onClick = run).heightIn(min = 48.dp), Alignment.CenterStart) {
        Words(text, size = 16.sp, weight = 600)
    }
}

/** A line to type on. `done` is what the keyboard's last key does, which otherwise goes to the next line. */
@Composable
private fun Line(name: String, text: String, onChange: (String) -> Unit, keys: KeyboardType, fills: ContentType? = null, done: (() -> Unit)? = null) {
    val ink = LocalInk.current
    Words(name, Modifier.padding(top = 18.dp).clearAndSetSemantics {}, color = ink.dim)
    BasicTextField(
        text, onChange,
        Modifier.fillMaxWidth().heightIn(min = 48.dp)
            .drawBehind { drawRect(ink.ink, Offset(0f, size.height - 6.dp.toPx()), Size(size.width, 2.dp.toPx())) }
            .semantics {
                contentDescription = name
                if (fills != null) contentType = fills
            },
        singleLine = true,
        textStyle = LocalTextStyle.current.copy(color = ink.ink, fontSize = 18.sp),
        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = keys, imeAction = if (done == null) ImeAction.Next else ImeAction.Go),
        keyboardActions = KeyboardActions(onGo = { done?.invoke() }),
        visualTransformation = if (keys == KeyboardType.Password) PasswordVisualTransformation() else VisualTransformation.None,
        cursorBrush = SolidColor(ink.ink),
    ) { field -> Box(Modifier.heightIn(min = 48.dp), Alignment.CenterStart) { field() } }
}
