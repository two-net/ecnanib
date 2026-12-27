package io.github.twonet.ecnanib

import org.json.JSONException
import org.json.JSONObject

/**
 * The dashboard of an account, as the service tells it (API-004, APP-005).
 *
 * An amount is a text that the service has worded: the app adds nothing up and rounds nothing.
 * One that is `null` is not known, and is shown as not known, never as zero.
 */
class Dashboard(
    val email: String,
    val agents: List<Agent>,
    val worth: List<Worth>,
    /** The agents that are counted in no total yet, by their names. */
    val unlisted: List<String>,
    val archived: Int,
    val inUse: Count,
    val running: Count,
    /** New positions are halted for the whole service. */
    val halted: Boolean,
    val spent: String,
    val spentNotes: List<String>,
) {
    /** How many there are, of how many there may be. */
    class Count(val agents: Int, val of: Int)

    /** What the agents of one mode are worth together, in one asset. */
    class Worth(
        val live: Boolean,
        val unit: String,
        val agents: Int,
        val allocated: String,
        /** Not known while one of them holds a position: its price is not told here. */
        val worth: String?,
        val made: String?,
        val tone: Tone,
    )

    class Agent(
        val id: Long,
        val name: String,
        val pair: String,
        val futures: Boolean,
        val leverage: Int,
        val timeframe: String,
        val live: Boolean,
        val state: State,
        /** Why it does not run, in a few words, where that is known. */
        val haltedBy: String?,
        /** The asset that it is paid in. Empty until the exchange has told it. */
        val unit: String,
        /** What its closed trades made, for good. */
        val realized: String,
        /** What it made in all. Not known while it holds a position. */
        val made: String?,
        val share: String?,
        val tone: Tone,
        val holding: Holding?,
        val costThirtyDays: String,
        val costToday: String,
        val costNotes: List<String>,
        /** What its team is at. */
        val stage: String,
        /** When its next cycle begins, in milliseconds since 1970. */
        val next: Long?,
    )

    class Holding(val long: Boolean, val quantity: String, val asset: String, val entry: String)

    enum class State { DRAFT, RUNNING, PAUSED, STOPPED, ERROR }

    /** Whether an amount was made or lost. The sign of the amount says the same. */
    enum class Tone { RISE, FALL, NEITHER }

    companion object {
        /** The dashboard that [text] tells. */
        @Throws(JSONException::class)
        fun read(text: String): Dashboard {
            val told = JSONObject(text)
            val spent = told.getJSONObject("spent")
            return Dashboard(
                email = told.getJSONObject("account").getString("email"),
                agents = told.getJSONArray("agents").each(::agent),
                worth = told.getJSONArray("worth").each(::worth),
                unlisted = told.getJSONArray("unlisted").texts(),
                archived = told.getInt("archived"),
                inUse = count(told.getJSONObject("in_use")),
                running = count(told.getJSONObject("running")),
                halted = told.getBoolean("halted"),
                spent = spent.getString("figure"),
                spentNotes = spent.getJSONArray("notes").texts(),
            )
        }

        private fun count(told: JSONObject) = Count(told.getInt("agents"), told.getInt("of"))

        private fun worth(told: JSONObject) = Worth(
            live = Told.live(told.getString("mode")),
            unit = told.getString("unit"),
            agents = told.getInt("agents"),
            allocated = told.getString("allocated"),
            worth = told.text("worth"),
            made = told.text("made"),
            tone = Told.tone(told.getString("tone")),
        )

        private fun agent(told: JSONObject): Agent {
            val cost = told.getJSONObject("cost")
            return Agent(
                id = told.getLong("id"),
                name = told.getString("name"),
                pair = told.getString("pair"),
                futures = told.getString("market") == "futures",
                leverage = told.getInt("leverage"),
                timeframe = told.getString("timeframe"),
                live = Told.live(told.getString("mode")),
                state = Told.state(told.getString("state")),
                haltedBy = told.text("halted_by"),
                unit = told.getString("unit"),
                realized = told.getString("realized"),
                made = told.text("made"),
                share = told.text("share"),
                tone = Told.tone(told.getString("tone")),
                holding = told.told("holding", ::holding),
                costThirtyDays = cost.getString("thirty_days"),
                costToday = cost.getString("today"),
                costNotes = cost.getJSONArray("notes").texts(),
                stage = told.getString("stage"),
                next = told.time("next"),
            )
        }

        private fun holding(told: JSONObject) = Holding(
            long = told.getBoolean("long"),
            quantity = told.getString("quantity"),
            asset = told.getString("asset"),
            entry = told.getString("entry"),
        )
    }
}
