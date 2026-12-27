package io.github.twonet.ecnanib

import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/*
 * How an answer of the service is read (API-004, API-005), whatever it tells.
 *
 * What the service names that this version does not know is never taken for the better: a
 * mode for Live, a state for running, an amount for made.
 */

/** The text at [name], or `null` where the service tells none. */
internal fun JSONObject.text(name: String): String? = if (isNull(name)) null else getString(name)

/** The time at [name], in milliseconds since 1970, or `null` where the service tells none. */
internal fun JSONObject.time(name: String): Long? = if (isNull(name)) null else getLong(name)

/** What is told at [name], read by [read], or `null` where the service tells nothing there. */
internal fun <T> JSONObject.told(name: String, read: (JSONObject) -> T): T? =
    if (isNull(name)) null else read(getJSONObject(name))

@Throws(JSONException::class)
internal fun <T> JSONArray.each(read: (JSONObject) -> T): List<T> =
    (0 until length()).map { read(getJSONObject(it)) }

@Throws(JSONException::class)
internal fun JSONArray.texts(): List<String> = (0 until length()).map { getString(it) }

/** What the service calls a mode, a state and a result, as the app knows them. */
internal object Told {
    /** Whatever is not Live is shown as Paper: no agent is taken for Live by mistake (UI-004). */
    fun live(mode: String): Boolean = mode == "live"

    /** A state that this version does not know is shown as an error, not as running. */
    fun state(told: String): Dashboard.State = when (told) {
        "draft" -> Dashboard.State.DRAFT
        "running" -> Dashboard.State.RUNNING
        "paused" -> Dashboard.State.PAUSED
        "stopped" -> Dashboard.State.STOPPED
        else -> Dashboard.State.ERROR
    }

    fun tone(told: String): Dashboard.Tone = when (told) {
        "rise" -> Dashboard.Tone.RISE
        "fall" -> Dashboard.Tone.FALL
        else -> Dashboard.Tone.NEITHER
    }
}
