package io.github.twonet.ecnanib

import org.json.JSONException
import org.json.JSONObject

/**
 * An agent, as the service tells it (API-005, APP-009): what its page of the web interface
 * shows, with one of its records.
 *
 * As on the dashboard, an amount is a text that the service has worded, and one that is `null`
 * is not known. A time is in milliseconds since 1970, for the app to tell in the time zone of
 * the device. What an open position makes is not told: that takes a price of now.
 *
 * Whatever it holds is compared by what it tells, so that a screen knows whether anything of
 * it has changed.
 */
data class AgentDetail(
    val id: Long,
    val name: String,
    val pair: String,
    val futures: Boolean,
    val leverage: Int,
    val timeframe: String,
    val live: Boolean,
    val state: Dashboard.State,
    /** Why it does not run, in a few words, where that is known. */
    val haltedBy: String?,
    /** The asset that it buys and sells, and the one that it is paid in. Empty until known. */
    val base: String,
    val unit: String,
    /** When it was archived. An archived agent takes no further action. */
    val archived: Long?,
    /** When its next cycle begins. */
    val next: Long?,
    /** New positions are halted for the whole service. */
    val halted: Boolean,
    /** What stands in the way of it running. */
    val blockers: List<String>,
    /** The latest cycle that asked anybody. */
    val cycle: Decision?,
    /** The steps of that cycle, in order. */
    val steps: List<Step>,
    /** How many positions it holds, and how many of its orders rest. */
    val positions: Int,
    val orders: Int,
    val records: Records,
) {
    /** The records of an agent that the app asks for, one at a time, by their names. */
    enum class Tab(val slug: String) {
        POSITIONS("positions"),
        DECISIONS("decisions"),
        TRADES("trades"),
        COST("cost"),
        EXPERIENCE("experience");

        companion object {
            /** The records that [slug] names, or the first where it names none. */
            fun named(slug: String?): Tab = entries.firstOrNull { it.slug == slug } ?: POSITIONS
        }
    }

    /** How far a step of a cycle is, or a cycle. */
    enum class Progress { WAITING, RUNNING, COMPLETED, FAILED, SKIPPED }

    /** A step of a cycle: who takes it, how far it is, and what it came to. */
    data class Step(val name: String, val holder: String, val progress: Progress, val came: String)

    /** A cycle: what the agent did at a candle close, and why. */
    data class Decision(
        val id: Long,
        val live: Boolean,
        /** The candle close that it decided at. */
        val at: Long,
        val progress: Progress,
        val action: String,
        val why: String,
        /** What its AI calls cost. Empty while it runs. */
        val cost: String,
    )

    /** A figure with whether it was made or lost. */
    data class Figure(val text: String, val tone: Dashboard.Tone)

    /** A model that held a role, and its provider. */
    data class Holder(val model: String, val provider: String)

    /** A level that protects a position. */
    data class Level(val price: String?, /** Whether an order rests for it. */ val rests: Boolean)

    data class Position(
        val live: Boolean,
        val long: Boolean,
        val quantity: String,
        val entry: String,
        val leverage: Int,
        /** Those of Futures. Spot has neither. */
        val margin: String?,
        val liquidation: String?,
        /** Whether the liquidation price is an estimate. */
        val estimated: Boolean,
        val takeProfit: Level,
        val stopLoss: Level,
        val proposed: Holder?,
        val approved: Holder?,
        val opened: Long,
        /** What else the service says of it: what each is, and what that is. */
        val facts: List<Pair<String, String>>,
        /** Whether an order that closes it is on its way. */
        val closing: Boolean,
        /** Whether no stop-loss order rests for it. */
        val unprotected: Boolean,
    )

    data class Order(
        val id: Long,
        val at: Long,
        val kind: String,
        val side: String,
        val buys: Boolean,
        val quantity: String,
        val price: String,
        val filled: String,
        val state: String,
    )

    data class Trade(
        val id: Long,
        val live: Boolean,
        /** When it closed. */
        val at: Long?,
        val long: Boolean,
        val quantity: String,
        val entry: String,
        val exit: String,
        /** Before fees and funding, and after both. */
        val result: Figure,
        val fees: String,
        val funding: String,
        val net: Figure,
        val inRiskUnits: String?,
        /** What closed it. */
        val why: String,
        val proposed: Holder?,
        val approved: Holder?,
        /** What the Strategist model drew from it. */
        val lesson: String?,
    )

    /** A figure under its name, with what is said of it. */
    data class Line(
        val name: String,
        val figure: Figure,
        /** The same figure in each further asset. */
        val others: List<Figure>,
        val notes: List<String>,
        /** How much of the largest of its kind it is, in a hundred, where that is drawn. */
        val share: Int? = null,
        /** Whether it is taken from too little to rely on. */
        val unreliable: Boolean = false,
    )

    enum class Standing { WITHIN, NEAR, OVER }

    data class Budget(
        val name: String,
        val used: String,
        /** How far it is used, in a word, once that is worth one. */
        val level: String?,
        val percent: Int?,
        val standing: Standing,
        /** What follows from that. */
        val then: String,
        val notCounted: String?,
    )

    data class Model(
        val name: String,
        val provider: String,
        val deprecated: Boolean,
        val removed: Boolean,
        val unpriced: Boolean,
    )

    /** A role of the team, with what is measured of the model that holds it. */
    data class Member(
        val role: String,
        val model: Model?,
        val measured: String,
        /** The model that the measurements recommend in its place. */
        val recommended: String?,
        val figures: List<Line>,
    )

    /** One of the records of an agent. */
    sealed interface Records {
        val tab: Tab

        /** The open position, and the orders that rest. */
        data class Positions(val position: Position?, val orders: List<Order>) : Records {
            override val tab get() = Tab.POSITIONS
        }

        /** The latest decisions, the newest first. */
        data class Decisions(val decisions: List<Decision>) : Records {
            override val tab get() = Tab.DECISIONS
        }

        /** The last closed trades, the newest first. */
        data class Trades(val trades: List<Trade>) : Records {
            override val tab get() = Tab.TRADES
        }

        data class Cost(
            val periods: List<Line>,
            val byProvider: List<Line>,
            val byRole: List<Line>,
            /** For each cycle and each trade, in the mode that the agent is in. */
            val efficiency: List<Line>,
            val budgets: List<Budget>,
        ) : Records {
            override val tab get() = Tab.COST
        }

        data class Experience(
            val members: List<Member>,
            /** The provider that holds more than one role. */
            val shared: String?,
            /** Whether a recommended team is applied without the user. */
            val automatic: Boolean,
            /** How many scored decisions a model needs in a role to be measured. */
            val minScored: Int,
        ) : Records {
            override val tab get() = Tab.EXPERIENCE
        }
    }

    companion object {
        /** The agent that [text] tells. */
        @Throws(JSONException::class)
        fun read(text: String): AgentDetail {
            val told = JSONObject(text)
            val holds = told.getJSONObject("holds")
            return AgentDetail(
                id = told.getLong("id"),
                name = told.getString("name"),
                pair = told.getString("pair"),
                futures = told.getString("market") == "futures",
                leverage = told.getInt("leverage"),
                timeframe = told.getString("timeframe"),
                live = Told.live(told.getString("mode")),
                state = Told.state(told.getString("state")),
                haltedBy = told.text("halted_by"),
                base = told.getString("base"),
                unit = told.getString("unit"),
                archived = told.time("archived"),
                next = told.time("next"),
                halted = told.getBoolean("halted"),
                blockers = told.getJSONArray("blockers").texts(),
                cycle = told.told("cycle", ::decision),
                steps = told.getJSONArray("steps").each(::step),
                positions = holds.getInt("positions"),
                orders = holds.getInt("orders"),
                records = records(told.getJSONObject("records")),
            )
        }

        /** Records that this version does not know are no answer that it can show. */
        private fun records(told: JSONObject): Records = when (val of = told.getString("of")) {
            Tab.POSITIONS.slug -> Records.Positions(
                position = told.told("position", ::position),
                orders = told.getJSONArray("orders").each(::order),
            )
            Tab.DECISIONS.slug -> Records.Decisions(told.getJSONArray("decisions").each(::decision))
            Tab.TRADES.slug -> Records.Trades(told.getJSONArray("trades").each(::trade))
            Tab.COST.slug -> Records.Cost(
                periods = told.getJSONArray("periods").each(::line),
                byProvider = told.getJSONArray("by_provider").each(::line),
                byRole = told.getJSONArray("by_role").each(::line),
                efficiency = told.getJSONArray("efficiency").each(::line),
                budgets = told.getJSONArray("budgets").each(::budget),
            )
            Tab.EXPERIENCE.slug -> Records.Experience(
                members = told.getJSONArray("members").each(::member),
                shared = told.text("shared"),
                automatic = told.getBoolean("automatic"),
                minScored = told.getInt("min_scored"),
            )
            else -> throw JSONException("records of $of")
        }

        /** A step that is at nothing this version knows has failed, and does not run. */
        private fun progress(told: String) = when (told) {
            "waiting" -> Progress.WAITING
            "running" -> Progress.RUNNING
            "completed" -> Progress.COMPLETED
            "skipped" -> Progress.SKIPPED
            else -> Progress.FAILED
        }

        private fun step(told: JSONObject) = Step(
            name = told.getString("name"),
            holder = told.getString("holder"),
            progress = progress(told.getString("state")),
            came = told.getString("came"),
        )

        private fun decision(told: JSONObject) = Decision(
            id = told.getLong("id"),
            live = Told.live(told.getString("mode")),
            at = told.getLong("at"),
            progress = progress(told.getString("status")),
            action = told.getString("action"),
            why = told.getString("why"),
            cost = told.getString("cost"),
        )

        private fun figure(told: JSONObject) =
            Figure(told.getString("text"), Told.tone(told.getString("tone")))

        private fun holder(told: JSONObject) =
            Holder(told.getString("model"), told.getString("provider"))

        private fun level(told: JSONObject) = Level(told.text("price"), told.getBoolean("rests"))

        private fun position(told: JSONObject): Position {
            val facts = told.getJSONArray("facts")
            return Position(
                live = Told.live(told.getString("mode")),
                long = told.getBoolean("long"),
                quantity = told.getString("quantity"),
                entry = told.getString("entry"),
                leverage = told.getInt("leverage"),
                margin = told.text("margin"),
                liquidation = told.text("liquidation"),
                estimated = told.getBoolean("estimated"),
                takeProfit = level(told.getJSONObject("take_profit")),
                stopLoss = level(told.getJSONObject("stop_loss")),
                proposed = told.told("proposed", ::holder),
                approved = told.told("approved", ::holder),
                opened = told.getLong("opened"),
                facts = (0 until facts.length()).map {
                    val fact = facts.getJSONArray(it)
                    fact.getString(0) to fact.getString(1)
                },
                closing = told.getBoolean("closing"),
                unprotected = told.getBoolean("unprotected"),
            )
        }

        private fun order(told: JSONObject) = Order(
            id = told.getLong("id"),
            at = told.getLong("at"),
            kind = told.getString("kind"),
            side = told.getString("side"),
            buys = told.getBoolean("buys"),
            quantity = told.getString("quantity"),
            price = told.getString("price"),
            filled = told.getString("filled"),
            state = told.getString("state"),
        )

        private fun trade(told: JSONObject) = Trade(
            id = told.getLong("id"),
            live = Told.live(told.getString("mode")),
            at = told.time("at"),
            long = told.getBoolean("long"),
            quantity = told.getString("quantity"),
            entry = told.getString("entry"),
            exit = told.getString("exit"),
            result = figure(told.getJSONObject("result")),
            fees = told.getString("fees"),
            funding = told.getString("funding"),
            net = figure(told.getJSONObject("net")),
            inRiskUnits = told.text("in_risk_units"),
            why = told.getString("why"),
            proposed = told.told("proposed", ::holder),
            approved = told.told("approved", ::holder),
            lesson = told.text("lesson"),
        )

        /**
         * A figure of the AI cost or of the experience. The second says of what it is taken in
         * a sample and a note, which are read as what is said of the first.
         */
        private fun line(told: JSONObject): Line {
            val notes = if (told.has("notes")) told.getJSONArray("notes").texts() else emptyList()
            return Line(
                name = told.getString("name"),
                figure = figure(told.getJSONObject("figure")),
                others = told.getJSONArray("others").each(::figure),
                notes = notes + listOfNotNull(told.text("sample"), told.text("note")),
                share = if (told.isNull("share")) null else told.getInt("share"),
                unreliable = told.optBoolean("unreliable", false),
            )
        }

        /** A budget that stands where this version does not know is not shown as within it. */
        private fun budget(told: JSONObject) = Budget(
            name = told.getString("name"),
            used = told.getString("used"),
            level = told.text("level"),
            percent = if (told.isNull("percent")) null else told.getInt("percent"),
            standing = when (told.getString("standing")) {
                "within" -> Standing.WITHIN
                "over" -> Standing.OVER
                else -> Standing.NEAR
            },
            then = told.getString("then"),
            notCounted = told.text("not_counted"),
        )

        private fun model(told: JSONObject) = Model(
            name = told.getString("name"),
            provider = told.getString("provider"),
            deprecated = told.getBoolean("deprecated"),
            removed = told.getBoolean("removed"),
            unpriced = told.getBoolean("unpriced"),
        )

        private fun member(told: JSONObject) = Member(
            role = told.getString("role"),
            model = told.told("model", ::model),
            measured = told.getString("measured"),
            recommended = told.text("recommended"),
            figures = told.getJSONArray("figures").each(::line),
        )
    }
}
