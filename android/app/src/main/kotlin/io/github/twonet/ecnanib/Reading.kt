package io.github.twonet.ecnanib

import android.app.Activity
import android.os.Handler
import android.os.Looper
import android.text.format.DateUtils
import android.view.View
import android.widget.TextView

/**
 * Reads what a screen shows, and reads it again every [EVERY] milliseconds while the screen is
 * shown, so that it stays current without anybody asking (UI-002).
 *
 * What could not be read again stays, and [status] says of when it was read. A session that
 * has ended, at the service or on the device, leads to the sign-in.
 *
 * [ask] asks the service with the token of the session, off the main thread. [show] is handed
 * what it answered, on the main thread.
 */
class Reading<T>(
    private val screen: Activity,
    private val store: Store,
    private val server: ServerAddress,
    private val status: TextView,
    private val waiting: View,
    private val ask: (Api, String) -> Answer<T>,
    private val show: (T) -> Unit,
) {
    private val later = Handler(Looper.getMainLooper())
    private val again = Runnable { read() }
    private var shown = false
    private var asking = false

    /** What is on its way is no longer what the screen asks for. */
    private var stale = false

    /** When what is shown was read. */
    private var readAt: Long? = null

    /** The screen is shown: it is read now, and again from now on. */
    fun resume() {
        shown = true
        read()
    }

    /** The screen is not shown: nothing is read for nobody. */
    fun pause() {
        shown = false
        later.removeCallbacks(again)
    }

    /**
     * Reads at once, because the screen now asks for something else. An answer that is on its
     * way is to what was asked before, and is left out.
     */
    fun anew() {
        stale = asking
        read()
    }

    private fun read() {
        later.removeCallbacks(again)
        if (asking) return
        asking = true
        val asked = { store.token()?.let { ask(Api(server), it) } ?: Answer.SignedOut }
        Work.run(screen, asked) { answer ->
            asking = false
            if (stale) {
                stale = false
                if (shown) read()
                return@run
            }
            when (answer) {
                is Answer.Done -> {
                    readAt = System.currentTimeMillis()
                    status.visibility = View.GONE
                    waiting.visibility = View.GONE
                    show(answer.value)
                }
                // The session has ended, at the service or on the device.
                Answer.SignedOut -> return@run leave(screen.getString(R.string.session_ended))
                is Answer.Refused -> say(answer.words)
                Answer.Unreachable -> say(screen.getString(R.string.unreachable, server.host))
                Answer.NotUnderstood -> say(screen.getString(R.string.not_understood, server.host))
            }
            if (shown) later.postDelayed(again, EVERY)
        }
    }

    /** Forgets the session on the device, and goes where a device without one starts. */
    fun leave(notice: String?) {
        pause()
        store.signOut()
        Screen.start(screen, notice)
    }

    /** Says that nothing could be read, and of when what is shown is. */
    private fun say(words: String) {
        val read = readAt
        status.text = when (read) {
            null -> words
            else -> {
                val at = DateUtils.formatDateTime(screen, read, DateUtils.FORMAT_SHOW_TIME)
                screen.getString(R.string.read_at, words, at)
            }
        }
        status.visibility = View.VISIBLE
        waiting.visibility = View.GONE
    }

    private companion object {
        /** How often a screen is read again while it is shown. */
        const val EVERY = 15_000L
    }
}
