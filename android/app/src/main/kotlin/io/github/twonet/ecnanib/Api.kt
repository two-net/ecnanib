package io.github.twonet.ecnanib

import android.app.Activity
import android.os.Handler
import android.os.Looper
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.Executors
import org.json.JSONException
import org.json.JSONObject

/** What the service answered a request. */
sealed interface Answer<out T> {
    data class Done<T>(val value: T) : Answer<T>

    /** Refused, in the words of the service, which are shown as they are (API-003). */
    data class Refused(val words: String) : Answer<Nothing>

    /** The request has no session, or one that has ended. */
    data object SignedOut : Answer<Nothing>

    /** Nothing answered: no network, no such host, no trusted certificate, or not in time. */
    data object Unreachable : Answer<Nothing>

    /** Something answered that this app cannot read: not Ecnanib, or a failure without words. */
    data object NotUnderstood : Answer<Nothing>
}

/** A session that a sign-in opened: its token, and whose it is. */
class Session(val token: String, val email: String)

/**
 * The programming interface of the service at [address] (API-001), over the HTTP and JSON
 * classes of Android itself (APP-008). Every call waits for its answer: make it through [Work].
 */
class Api(private val address: ServerAddress) {

    /** Whether an Ecnanib service answers at the address (APP-002). It is asked without a session. */
    fun isEcnanib(): Answer<Unit> = ask("GET", "") { told ->
        if (JSONObject(told).getString("service") == SERVICE) Answer.Done(Unit) else Answer.NotUnderstood
    }

    /** Signs in with the account of the web interface (APP-004). */
    fun signIn(email: String, password: String): Answer<Session> {
        val asked = JSONObject().put("email", email).put("password", password)
        return ask("POST", "/session", body = asked) { told ->
            val answer = JSONObject(told)
            val account = answer.getJSONObject("account")
            Answer.Done(Session(answer.getString("token"), account.getString("email")))
        }
    }

    /** Ends the session of [token]. */
    fun signOut(token: String): Answer<Unit> = ask("DELETE", "/session", token) { Answer.Done(Unit) }

    /** The dashboard of the account of [token] (APP-005). */
    fun dashboard(token: String): Answer<Dashboard> =
        ask("GET", "/agents", token) { Answer.Done(Dashboard.read(it)) }

    /**
     * The agent [id] of the account of [token], with [records] of it (APP-009). An agent that
     * is not of the account is refused in words, as one that does not exist.
     */
    fun agent(token: String, id: Long, records: AgentDetail.Tab): Answer<AgentDetail> =
        ask("GET", "/agents/$id?records=${records.slug}", token) { Answer.Done(AgentDetail.read(it)) }

    private fun <T> ask(
        method: String,
        path: String,
        token: String? = null,
        body: JSONObject? = null,
        read: (String) -> Answer<T>,
    ): Answer<T> {
        val connection = try {
            URL(address.at(ROOT + path)).openConnection() as HttpURLConnection
        } catch (_: IOException) {
            return Answer.Unreachable
        }
        try {
            connection.requestMethod = method
            connection.connectTimeout = CONNECT_WITHIN
            connection.readTimeout = ANSWER_WITHIN
            // Whatever sends the app elsewhere is not the service: nothing is followed, least
            // of all with a password or a token.
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.setRequestProperty("Accept", JSON)
            // API-002: in this header, and in no cookie.
            token?.let { connection.setRequestProperty("Authorization", "Bearer $it") }
            if (body != null) {
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", JSON)
                connection.outputStream.use { it.write(body.toString().toByteArray()) }
            }
            val status = connection.responseCode
            return when {
                status == HttpURLConnection.HTTP_UNAUTHORIZED -> Answer.SignedOut
                status in 200..299 -> read(text(connection.inputStream))
                else -> refused(connection.errorStream)
            }
        } catch (_: IOException) {
            return Answer.Unreachable
        } catch (_: JSONException) {
            return Answer.NotUnderstood
        } finally {
            connection.disconnect()
        }
    }

    /** A refusal has words (API-003). What has none is no answer of the service. */
    private fun refused(answer: InputStream?): Answer<Nothing> {
        val words = try {
            answer?.let { JSONObject(text(it)).getString("error") }
        } catch (_: JSONException) {
            null
        }
        return if (words.isNullOrBlank()) Answer.NotUnderstood else Answer.Refused(words)
    }

    /** What [answer] holds, as far as an answer of the service ever goes. */
    private fun text(answer: InputStream): String = answer.use { stream ->
        val held = ByteArrayOutputStream()
        val part = ByteArray(8 * 1024)
        while (true) {
            val count = stream.read(part)
            if (count < 0) break
            held.write(part, 0, count)
            if (held.size() > LONGEST) throw IOException("an answer longer than the service gives")
        }
        held.toString(Charsets.UTF_8.name())
    }

    private companion object {
        /** The version of the interface that this app speaks. */
        const val ROOT = "/app/v1"
        const val SERVICE = "ecnanib"
        const val JSON = "application/json"
        const val CONNECT_WITHIN = 10_000
        const val ANSWER_WITHIN = 15_000

        /** Far more than a dashboard or an agent takes, and little enough to hold whatever else answers. */
        const val LONGEST = 2 * 1024 * 1024
    }
}

/** Asks off the main thread, and answers on it. */
object Work {
    private val threads = Executors.newCachedThreadPool()
    private val main = Handler(Looper.getMainLooper())

    /** Runs [ask] in the background, and hands what it returns to [then] unless [screen] is gone. */
    fun <T> run(screen: Activity, ask: () -> T, then: (T) -> Unit) {
        threads.execute {
            val answer = ask()
            main.post { if (!screen.isFinishing && !screen.isDestroyed) then(answer) }
        }
    }
}
