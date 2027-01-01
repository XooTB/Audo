package dev.audo.audo

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.annotation.OptIn
import androidx.media3.common.ForwardingSimpleBasePlayer
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.CommandButton
import androidx.media3.session.MediaButtonReceiver
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.SettableFuture

/** Keeps the sound going without the app on screen, and answers the lock screen, headsets and cars. */
@OptIn(UnstableApi::class)
class PlaybackService : MediaSessionService() {
    private lateinit var session: MediaSession

    override fun onCreate() {
        super.onCreate()
        val app = application as Audo
        val (back, forward) = app.skips
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val buttons =
            listOf(
                CommandButton.Builder(backIcon(back)).setPlayerCommand(Player.COMMAND_SEEK_BACK)
                    .setDisplayName("Back $back seconds").setSlots(CommandButton.SLOT_BACK).build(),
                CommandButton.Builder(forwardIcon(forward)).setPlayerCommand(Player.COMMAND_SEEK_FORWARD)
                    .setDisplayName("Forward $forward seconds").setSlots(CommandButton.SLOT_FORWARD).build(),
            )
        session = MediaSession.Builder(this, app.bookPlayer).setSessionActivity(open).setMediaButtonPreferences(buttons).build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo) = session

    override fun onDestroy() {
        (application as Audo).playback.pause() // keeps your place
        session.release()
        super.onDestroy()
    }
}

/** Play was pressed on a headset or a car while the app was closed. */
@OptIn(UnstableApi::class)
class PlayPress : MediaButtonReceiver() {
    /** The system punishes a service that starts like this and then stays silent, so have the book ready first. */
    public override fun shouldStartForegroundService(context: Context, intent: Intent) = (context.applicationContext as Audo).openLast()
}

@OptIn(UnstableApi::class)
private fun backIcon(seconds: Int) =
    when (seconds) {
        5 -> CommandButton.ICON_SKIP_BACK_5
        10 -> CommandButton.ICON_SKIP_BACK_10
        15 -> CommandButton.ICON_SKIP_BACK_15
        30 -> CommandButton.ICON_SKIP_BACK_30
        else -> CommandButton.ICON_SKIP_BACK
    }

@OptIn(UnstableApi::class)
private fun forwardIcon(seconds: Int) =
    when (seconds) {
        5 -> CommandButton.ICON_SKIP_FORWARD_5
        10 -> CommandButton.ICON_SKIP_FORWARD_10
        15 -> CommandButton.ICON_SKIP_FORWARD_15
        30 -> CommandButton.ICON_SKIP_FORWARD_30
        else -> CommandButton.ICON_SKIP_FORWARD
    }

/** Shows the chapter as the one thing that plays, whatever files the book is made of. */
@OptIn(UnstableApi::class)
class BookPlayer(private val playback: Playback, private val skips: () -> Pair<Int, Int>) : ForwardingSimpleBasePlayer(playback.player) {
    /** The cover, as a small file. */
    var art: ByteArray? = null
        set(value) {
            field = value
            invalidateState()
        }

    init {
        playback.onChange = ::invalidateState
    }

    override fun getState(): State {
        val state = super.getState()
        val book = playback.book ?: return state
        val position = playback.now()
        val number = book.chapterAt(position)
        val chapter = book.chapters[number]
        val about =
            MediaMetadata.Builder().setTitle(chapter.title).setArtist(book.title).setAlbumTitle(book.title).setAlbumArtist(book.author)
                .setArtworkData(art, MediaMetadata.PICTURE_TYPE_FRONT_COVER).build()
        val item =
            MediaItemData.Builder("${book.audioId}/$number")
                .setMediaItem(MediaItem.Builder().setMediaId(book.audioId).setMediaMetadata(about).build())
                .setMediaMetadata(about)
                .setDurationUs((book.chapterEnd(number) - chapter.start) * 1000)
                .setIsSeekable(true)
                .build()
        val moving = playback.playing && state.playbackState == Player.STATE_READY
        val into = position - chapter.start
        val place = if (moving) PositionSupplier.getExtrapolating(into, playback.speed.toFloat()) else PositionSupplier.getConstant(into)
        val (back, forward) = skips()
        return state.buildUpon()
            .setPlaylist(listOf(item))
            .setCurrentMediaItemIndex(0)
            .setContentPositionMs(place)
            .setContentBufferedPositionMs(place)
            .setTotalBufferedDurationMs(PositionSupplier.ZERO)
            .setSeekBackIncrementMs(back * 1000L)
            .setSeekForwardIncrementMs(forward * 1000L)
            .setAvailableCommands(COMMANDS)
            .build()
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
        if (!playWhenReady) return done { playback.pause() }
        return SettableFuture.create<Unit>().also { started -> playback.play { started.set(Unit) } }
    }

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> = done {
        val (back, forward) = skips()
        when (seekCommand) {
            Player.COMMAND_SEEK_BACK -> playback.skip(-back * 1000L)
            Player.COMMAND_SEEK_FORWARD -> playback.skip(forward * 1000L)
            Player.COMMAND_SEEK_TO_PREVIOUS, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM -> playback.skipChapter(false)
            Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM -> playback.skipChapter(true)
            Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM ->
                playback.book?.let { playback.seek(it.chapters[it.chapterAt(playback.now())].start + positionMs) }
        }
    }

    override fun handleSetPlaybackParameters(playbackParameters: androidx.media3.common.PlaybackParameters): ListenableFuture<*> = done {
        playback.changeSpeed(playbackParameters.speed.toDouble())
    }

    private fun done(run: () -> Unit): ListenableFuture<*> {
        run()
        return Futures.immediateVoidFuture()
    }

    private companion object {
        val COMMANDS: Player.Commands =
            Player.Commands.Builder()
                .addAll(
                    Player.COMMAND_PLAY_PAUSE, Player.COMMAND_SEEK_BACK, Player.COMMAND_SEEK_FORWARD, Player.COMMAND_SEEK_TO_PREVIOUS,
                    Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM, Player.COMMAND_SET_SPEED_AND_PITCH,
                    Player.COMMAND_GET_CURRENT_MEDIA_ITEM, Player.COMMAND_GET_TIMELINE, Player.COMMAND_GET_METADATA,
                    Player.COMMAND_GET_AUDIO_ATTRIBUTES, Player.COMMAND_GET_VOLUME,
                )
                .build()
    }
}
