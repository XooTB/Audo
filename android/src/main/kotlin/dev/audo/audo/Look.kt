package dev.audo.audo

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.ExperimentalTextApi
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp

/** Ink on paper. The same shades as on the desktop. */
class Ink(val paper: Color, val ink: Color, val dim: Color, val rule: Color, val faint: Color, val card: Color)

private val LIGHT = Ink(Color(0xFFE7E7E5), Color(0xFF2A2929), Color(0xFF5C5B5A), Color(0xFFCFCFCC), Color(0xFFD9D9D6), Color(0xFFF1F1EF))
private val DARK = Ink(Color(0xFF161616), Color(0xFFE6E5E3), Color(0xFF9F9E9B), Color(0xFF303030), Color(0xFF242424), Color(0xFF212121))

/** Behind a grey cover, or none. */
val GREY = Color(0xFF4A4A49)
val ON_GREY = Color(0xFFF1F0EE)

val LocalInk = staticCompositionLocalOf { LIGHT }

val NUMBERS = TextStyle(fontFeatureSettings = "tnum")

@OptIn(ExperimentalTextApi::class)
@Composable
fun Look(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val ink = if (dark) DARK else LIGHT
    val assets = LocalContext.current.assets
    val family = remember {
        FontFamily(
            listOf(400, 500, 600, 700).map {
                Font("AdwaitaSans-Regular.ttf", assets, FontWeight(it), variationSettings = FontVariation.Settings(FontVariation.weight(it)))
            },
        )
    }
    val scheme = (if (dark) darkColorScheme() else lightColorScheme()).copy(
        primary = ink.ink, onPrimary = ink.paper, secondary = ink.ink, onSecondary = ink.paper,
        background = ink.paper, onBackground = ink.ink, surface = ink.paper, onSurface = ink.ink, onSurfaceVariant = ink.dim,
        surfaceContainerLow = ink.card, surfaceContainer = ink.card, surfaceContainerHigh = ink.card, surfaceContainerHighest = ink.faint,
        inverseSurface = ink.ink, inverseOnSurface = ink.paper, inversePrimary = ink.paper, outline = ink.dim, outlineVariant = ink.rule,
    )
    val plain = Typography()
    val type = plain.copy(
        bodyLarge = plain.bodyLarge.copy(fontFamily = family), bodyMedium = plain.bodyMedium.copy(fontFamily = family),
        bodySmall = plain.bodySmall.copy(fontFamily = family), labelLarge = plain.labelLarge.copy(fontFamily = family),
        headlineSmall = plain.headlineSmall.copy(fontFamily = family, fontWeight = FontWeight.Bold, letterSpacing = (-0.03).em),
    )
    MaterialTheme(colorScheme = scheme, typography = type) {
        CompositionLocalProvider(
            LocalInk provides ink,
            LocalContentColor provides ink.ink,
            LocalTextStyle provides TextStyle(fontFamily = family, fontSize = 15.sp, lineHeight = 1.3.em),
            content = content,
        )
    }
}

/** Big and small words are set tighter the bigger they are. */
@Composable
fun Words(
    text: String,
    modifier: Modifier = Modifier,
    size: TextUnit = 15.sp,
    weight: Int = 400,
    color: Color = Color.Unspecified,
    lines: Int = Int.MAX_VALUE,
) {
    val tight = if (size.value >= 24) -0.035 else if (size.value >= 18) -0.02 else 0.0
    Text(
        text, modifier, color = color, fontSize = size, fontWeight = FontWeight(weight), letterSpacing = tight.em,
        lineHeight = if (size.value >= 24) 1.08.em else 1.3.em, maxLines = lines, overflow = TextOverflow.Ellipsis,
        style = LocalTextStyle.current.merge(NUMBERS),
    )
}

/** Something to touch, always at least 48 dp in size. */
@Composable
fun Touch(name: String, onClick: () -> Unit, modifier: Modifier = Modifier, size: Dp = 48.dp, content: @Composable () -> Unit) {
    Box(
        modifier.size(size).clip(CircleShape).clickable(onClickLabel = name, role = Role.Button, onClick = onClick)
            .semantics { contentDescription = name },
        Alignment.Center,
    ) { content() }
}

@Composable
fun IconTouch(icon: ImageVector, name: String, onClick: () -> Unit, modifier: Modifier = Modifier, size: Dp = 48.dp) =
    Touch(name, onClick, modifier, size) { Icon(icon, null, Modifier.size(24.dp)) }

@Composable
fun PlayButton(playing: Boolean, ink: Color, paper: Color, size: Dp, onClick: () -> Unit) {
    Touch(if (playing) "Pause" else "Play", onClick, Modifier.background(ink, CircleShape), size) {
        Icon(if (playing) Icons.pause else Icons.play, null, Modifier.size(size * 0.46f), tint = paper)
    }
}

/** A line of fine ticks that fills up solid. It can be dragged and tapped if `onMove` is given. */
@Composable
fun TickLine(
    part: Float,
    spoken: String,
    modifier: Modifier = Modifier,
    onMove: (Float) -> Unit,
    onDone: (Float) -> Unit,
) {
    val ink = LocalInk.current.ink
    val move by rememberUpdatedState(onMove)
    val done by rememberUpdatedState(onDone)
    val now = part.coerceIn(0f, 1f)
    Canvas(
        modifier.fillMaxWidth().height(48.dp)
            .semantics {
                contentDescription = "Place in the chapter"
                stateDescription = spoken
                progressBarRangeInfo = ProgressBarRangeInfo(now, 0f..1f)
                setProgress {
                    done(it)
                    true
                }
            }
            .pointerInput(Unit) { detectTapGestures { done((it.x / size.width).coerceIn(0f, 1f)) } }
            .pointerInput(Unit) {
                var at = 0f
                detectHorizontalDragGestures(
                    onDragStart = { at = it.x / size.width },
                    onDragEnd = { done(at.coerceIn(0f, 1f)) },
                    onDragCancel = { done(at.coerceIn(0f, 1f)) },
                ) { change, by ->
                    change.consume()
                    at += by / size.width
                    move(at.coerceIn(0f, 1f))
                }
            },
    ) {
        val tall = 12.dp.toPx()
        val top = (size.height - tall) / 2
        val filled = size.width * now
        val tick = 1.dp.toPx()
        var x = 0f
        while (x < size.width) {
            if (x > filled) drawRect(ink, Offset(x, top), Size(tick, tall))
            x += 4 * tick
        }
        drawRect(ink, Offset(0f, top), Size(filled, tall))
        val handle = Size(4.dp.toPx(), 26.dp.toPx())
        drawRect(ink, Offset((filled - handle.width / 2).coerceIn(0f, size.width - handle.width), (size.height - handle.height) / 2), handle)
    }
}

object Icons {
    val play = filled("M8 5v14l11-7z")
    val pause = filled("M7 5h3.6v14H7z M13.4 5H17v14h-3.6z")
    val previous = filled("M6 5h2.2v14H6z M19 5v14L9 12z")
    val next = filled("M15.8 5H18v14h-2.2z M5 5l10 7L5 19z")
    val back = lines("M15 5l-7 7 7 7")
    val up = lines("M6 15l6-6 6 6")
    val down = lines("M7 10l5 5 5-5")
    val search = lines("M10.5 4.5a6 6 0 1 0 0 12a6 6 0 1 0 0-12z M15 15l5 5")
    val menu = lines("M4 7h16 M4 12h16 M4 17h16")
    val more = lines("M12 5.5v0.01 M12 12v0.01 M12 18.5v0.01", 3.2f)
    val close = lines("M6 6l12 12 M18 6L6 18")
    val edit = lines("M5 19l1-4L16 5l3 3L9 18z")
    val delete = lines("M5 7h14 M9.5 7V4.5h5V7 M7 7l1 12.5h8L17 7")

    private fun new(path: ImageVector.Builder.() -> Unit) = ImageVector.Builder("", 24.dp, 24.dp, 24f, 24f).apply(path).build()

    private fun filled(path: String) = new { addPath(addPathNodes(path), fill = SolidColor(Color.Black)) }

    private fun lines(path: String, width: Float = 2f) = new {
        addPath(
            addPathNodes(path), stroke = SolidColor(Color.Black), strokeLineWidth = width, strokeLineCap = StrokeCap.Round,
            strokeLineJoin = StrokeJoin.Round,
        )
    }
}
