package io.github.twonet.ecnanib

import android.app.Activity
import android.content.Intent
import android.content.res.ColorStateList
import android.os.Bundle
import android.text.format.DateUtils
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.HorizontalScrollView
import android.widget.ProgressBar
import android.widget.TextView
import io.github.twonet.ecnanib.AgentDetail.Records

/**
 * An agent (APP-009): its team at work, and one of its records at a time, which the tabs
 * choose: its position with the orders that rest for it, its decisions, its closed trades, its
 * AI cost and the experience of its team. It tells what the service tells, and changes
 * nothing: whatever acts on the agent is in the web interface, which the screen leads to.
 *
 * It is opened from the card of the agent on the dashboard ([open]). While it is shown it is
 * read again and again by [Reading], so it stays current without anybody asking (UI-002).
 * What has not changed is left as it is on the screen, so that nobody loses their place in it.
 *
 * Paper is told from Live by a badge, which Live has not, on the agent, on a position, on a
 * decision and on a trade (UI-004): one agent can have traded in both. A time is told in the
 * time zone of the device. What an open position makes takes a price of now, and is told in
 * the web interface.
 */
class AgentActivity : Activity() {
    private lateinit var agent: View
    private lateinit var steps: ViewGroup
    private lateinit var tabs: ViewGroup
    private lateinit var records: ViewGroup
    private lateinit var recordsWaiting: View

    /** None while the screen gives way to another, without a service, a session or an agent. */
    private var reading: Reading<AgentDetail>? = null

    /** The records that are asked for. They are read where the service is asked, off the main thread. */
    @Volatile
    private var chosen = AgentDetail.Tab.POSITIONS

    /** The agent that is shown, and the records of it that are. */
    private var shown: AgentDetail? = null
    private var listed: Listed? = null

    /** Records as they are listed: what they tell, and what of the agent they are worded with. */
    private data class Listed(val records: Records, val live: Boolean, val futures: Boolean, val base: String)

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        val store = Store(this)
        val server = store.server
        if (server == null || !store.signedIn) return Screen.start(this)
        val id = intent.getLongExtra(AGENT, NO_AGENT)
        if (id == NO_AGENT) return finish()

        setContentView(R.layout.agent)
        Screen.keepClear(findViewById(R.id.content))
        agent = findViewById(R.id.agent)
        steps = findViewById(R.id.steps)
        tabs = findViewById(R.id.tabs)
        records = findViewById(R.id.records)
        recordsWaiting = findViewById(R.id.records_waiting)
        // The name that the dashboard knew, until the service tells it again.
        text(R.id.name).text = intent.getStringExtra(NAME)
        findViewById<View>(R.id.back).setOnClickListener { finish() }
        findViewById<View>(R.id.web).setOnClickListener {
            Screen.browse(this, server, "/agents/$id")
        }

        chosen = AgentDetail.Tab.named(saved?.getString(TAB))
        AgentDetail.Tab.entries.forEach { tab ->
            val button = layoutInflater.inflate(R.layout.tab, tabs, false) as Button
            button.setText(Words.of(tab))
            button.setOnClickListener { choose(tab) }
            tabs.addView(button)
        }
        mark()
        reading = Reading(
            screen = this,
            store = store,
            server = server,
            status = findViewById(R.id.status),
            waiting = findViewById(R.id.waiting),
            ask = { api, token -> api.agent(token, id, chosen) },
            show = ::show,
        )
    }

    override fun onResume() {
        super.onResume()
        reading?.resume()
    }

    override fun onPause() {
        reading?.pause()
        super.onPause()
    }

    /** The records that are chosen stay chosen when the screen is made anew, as it is turned. */
    override fun onSaveInstanceState(state: Bundle) {
        super.onSaveInstanceState(state)
        state.putString(TAB, chosen.slug)
    }

    /** Asks for other records. What is listed is of those before, and gives way at once. */
    private fun choose(tab: AgentDetail.Tab) {
        if (tab == chosen) return
        chosen = tab
        mark()
        listed = null
        records.removeAllViews()
        recordsWaiting.visibility = View.VISIBLE
        reading?.anew()
    }

    /**
     * Marks the tab of the records that are chosen as the one that is selected, and brings it
     * to where it is seen: a narrow screen has no room for all the tabs.
     */
    private fun mark() {
        AgentDetail.Tab.entries.forEachIndexed { index, tab ->
            tabs.getChildAt(index).isSelected = tab == chosen
        }
        val strip = findViewById<HorizontalScrollView>(R.id.tab_strip)
        val selected = tabs.getChildAt(chosen.ordinal)
        // Once the tabs are laid out: before that, they are nowhere.
        strip.post { strip.smoothScrollTo(selected.left - (strip.width - selected.width) / 2, 0) }
    }

    private fun show(detail: AgentDetail) {
        agent.visibility = View.VISIBLE
        val before = shown
        if (detail == before) return
        shown = detail
        head(detail, before)
        steps(detail.steps)
        // The service tells the first records where it does not know those that were asked
        // for: what is listed is what is marked.
        if (detail.records.tab != chosen) {
            chosen = detail.records.tab
            mark()
        }
        val told = Listed(detail.records, detail.live, detail.futures, detail.base)
        if (told == listed) return
        listed = told
        recordsWaiting.visibility = View.GONE
        records.removeAllViews()
        when (val of = detail.records) {
            is Records.Positions -> positions(detail, of)
            is Records.Decisions -> decisions(of)
            is Records.Trades -> trades(detail, of)
            is Records.Cost -> cost(detail, of)
            is Records.Experience -> experience(detail, of)
        }
    }

    /** What the agent is, how it stands, and what somebody should know of it first. */
    private fun head(detail: AgentDetail, before: AgentDetail?) {
        text(R.id.name).text = detail.name
        text(R.id.market).text =
            Words.market(this, detail.pair, detail.futures, detail.leverage, detail.timeframe)
        findViewById<View>(R.id.paper).visibility = visibleIf(!detail.live)
        val state = text(R.id.state)
        state.setText(Words.of(detail.state))
        state.setTextColor(getColor(Words.colorOf(detail.state)))
        val why = text(R.id.halted_by)
        why.text = detail.haltedBy
        why.visibility = visibleIf(detail.haltedBy != null)
        val next = text(R.id.next)
        next.text = detail.next?.let { getString(R.string.agent_next_cycle, Words.at(this, it)) }
        next.visibility = visibleIf(detail.next != null)

        val archived = text(R.id.archived)
        archived.text = detail.archived?.let {
            val day = DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_YEAR
            getString(R.string.agent_archived, DateUtils.formatDateTime(this, it, day))
        }
        archived.visibility = visibleIf(detail.archived != null)
        findViewById<View>(R.id.halted).visibility = visibleIf(detail.halted)

        findViewById<View>(R.id.blocked).visibility = visibleIf(detail.blockers.isNotEmpty())
        val running = detail.state == Dashboard.State.RUNNING
        text(R.id.blocked_title)
            .setText(if (running) R.string.blocked_running_title else R.string.blocked_title)
        if (detail.blockers != before?.blockers) {
            val blockers = findViewById<ViewGroup>(R.id.blockers)
            blockers.removeAllViews()
            detail.blockers.forEach { line(blockers, getString(R.string.bullet, it), R.color.ink) }
        }

        text(R.id.cycle).text = when (val cycle = detail.cycle) {
            null -> getString(R.string.cycle_none)
            else -> {
                val at = if (cycle.live) R.string.cycle_at else R.string.cycle_at_paper
                getString(at, Words.at(this, cycle.at))
            }
        }
    }

    /** The steps of the latest cycle, each in the line that it had: a step changes, and stays. */
    private fun steps(told: List<AgentDetail.Step>) {
        while (steps.childCount > told.size) steps.removeViewAt(steps.childCount - 1)
        while (steps.childCount < told.size) {
            steps.addView(layoutInflater.inflate(R.layout.step_row, steps, false))
        }
        told.forEachIndexed { index, step ->
            val row = steps.getChildAt(index)
            row.text(R.id.step).text = step.name
            val progress = row.text(R.id.progress)
            progress.setText(Words.of(step.progress))
            progress.setTextColor(getColor(Words.colorOf(step.progress)))
            row.text(R.id.holder).text = step.holder
            val came = row.text(R.id.came)
            came.text = step.came
            came.visibility = visibleIf(step.came.isNotEmpty())
        }
    }

    private fun positions(detail: AgentDetail, told: Records.Positions) {
        when (val position = told.position) {
            null -> {
                val waits = when {
                    detail.futures -> R.string.position_none_futures
                    else -> R.string.position_none_spot
                }
                empty(R.string.position_none_title, waits)
            }
            else -> position(detail, position)
        }
        heading(R.string.orders_title)
        if (told.orders.isEmpty()) hint(getString(R.string.orders_none))
        told.orders.forEach { order(detail, it) }
    }

    private fun position(detail: AgentDetail, position: AgentDetail.Position) {
        if (position.unprotected && !position.closing) note(getString(R.string.position_unprotected))
        val card = card()
        val side = if (position.long) R.string.position_long else R.string.position_short
        top(card, getString(side, amount(position.quantity, detail.base)), paper = !position.live)
        fact(card, R.string.of_entry_price, position.entry)
        fact(card, R.string.of_take_profit, level(position.takeProfit, position.closing))
        fact(card, R.string.of_stop_loss, level(position.stopLoss, position.closing))
        if (detail.futures) {
            fact(card, R.string.of_leverage, getString(R.string.leverage_isolated, position.leverage))
            fact(card, R.string.of_margin, position.margin)
            val liquidation = when {
                position.liquidation == null -> getString(R.string.none)
                position.estimated -> getString(R.string.estimated, position.liquidation)
                else -> position.liquidation
            }
            fact(card, R.string.of_liquidation, liquidation)
        }
        fact(card, R.string.of_proposed, holder(position.proposed))
        fact(card, R.string.of_approved, holder(position.approved))
        fact(card, R.string.of_opened, Words.at(this, position.opened))
        position.facts.forEach { (of, value) -> fact(card, of, value) }
        // APP-005: what it makes takes a price of now.
        line(card, getString(R.string.position_open))
        if (position.closing) line(card, getString(R.string.position_closing))
        if (position.estimated) line(card, getString(R.string.position_estimated))
    }

    /** A level that protects a position, and whether an order rests for it. */
    private fun level(level: AgentDetail.Level, closing: Boolean): String = when {
        level.price == null -> getString(R.string.none)
        level.rests || closing -> level.price
        else -> getString(R.string.level_not_resting, level.price)
    }

    private fun order(detail: AgentDetail, order: AgentDetail.Order) {
        val card = card()
        val side = if (order.buys) Dashboard.Tone.RISE else Dashboard.Tone.FALL
        top(card, order.kind, end = order.side, endColor = Words.colorOf(side))
        fact(card, R.string.of_state, order.state)
        fact(card, R.string.of_placed, Words.at(this, order.at))
        fact(card, R.string.of_amount, amount(order.quantity, detail.base))
        fact(card, R.string.of_price, order.price)
        fact(card, R.string.of_filled, order.filled)
    }

    private fun decisions(told: Records.Decisions) {
        if (told.decisions.isEmpty()) {
            return empty(R.string.decisions_none_title, R.string.decisions_none)
        }
        told.decisions.forEach { decision ->
            val card = card()
            top(
                card,
                decision.action,
                paper = !decision.live,
                end = getString(Words.ofCycle(decision.progress)),
                endColor = Words.colorOf(decision.progress),
            )
            val at = Words.at(this, decision.at)
            // A cycle that still runs has cost nothing that is known yet.
            val cost = decision.cost
            line(card, if (cost.isEmpty()) at else getString(R.string.decision_cost, at, cost))
            line(card, decision.why, R.color.ink)
        }
        hint(getString(R.string.decisions_web))
    }

    private fun trades(detail: AgentDetail, told: Records.Trades) {
        if (told.trades.isEmpty()) return empty(R.string.trades_none_title, R.string.trades_none)
        told.trades.forEach { trade ->
            val card = card()
            val side = if (trade.long) R.string.trade_long else R.string.trade_short
            top(
                card,
                getString(side),
                paper = !trade.live,
                end = trade.net.text,
                endColor = Words.colorOf(trade.net.tone),
            )
            trade.at?.let { line(card, getString(R.string.trade_closed, Words.at(this, it))) }
            fact(card, R.string.of_quantity, amount(trade.quantity, detail.base))
            fact(card, R.string.of_entry, trade.entry)
            fact(card, R.string.of_exit, trade.exit)
            fact(card, R.string.of_result, trade.result.text, Words.colorOf(trade.result.tone))
            fact(card, R.string.of_fees, trade.fees)
            fact(card, R.string.of_funding, trade.funding)
            fact(card, R.string.of_net, trade.net.text, Words.colorOf(trade.net.tone))
            fact(card, R.string.of_risk_units, trade.inRiskUnits)
            fact(card, R.string.of_closed_by, trade.why)
            fact(card, R.string.of_proposed, holder(trade.proposed))
            fact(card, R.string.of_approved, holder(trade.approved))
            trade.lesson?.let { line(card, getString(R.string.trade_lesson, it), R.color.ink) }
        }
        hint(getString(R.string.trades_explained))
    }

    private fun cost(detail: AgentDetail, told: Records.Cost) {
        figures(getString(R.string.of_cost), told.periods)
        if (told.byProvider.isNotEmpty()) figures(getString(R.string.cost_by_provider), told.byProvider)
        if (told.byRole.isNotEmpty()) figures(getString(R.string.cost_by_role), told.byRole)
        if (told.efficiency.isNotEmpty()) {
            // UI-004: what the agent did in the mode that it is in, and in no other.
            val each = if (detail.live) R.string.cost_each_live else R.string.cost_each
            figures(getString(each), told.efficiency, paper = !detail.live)
        }
        heading(R.string.budgets_title)
        if (told.budgets.isEmpty()) hint(getString(R.string.budgets_none))
        told.budgets.forEach { budget ->
            val card = card()
            val standing = Words.colorOf(budget.standing)
            top(card, budget.name, end = budget.level, endColor = standing)
            line(card, budget.used, R.color.ink)
            budget.percent?.let { meter(card, it, standing) }
            line(card, budget.then)
            budget.notCounted?.let { line(card, it) }
        }
        hint(getString(R.string.cost_explained))
    }

    private fun experience(detail: AgentDetail, told: Records.Experience) {
        told.shared?.let { note(getString(R.string.shared_provider, it)) }
        told.members.forEach { member ->
            val card = card()
            top(card, member.role)
            when (val model = member.model) {
                null -> line(card, getString(R.string.member_none), R.color.fall_text)
                else -> {
                    line(card, getString(R.string.holder, model.name, model.provider), R.color.ink)
                    val flags = listOfNotNull(
                        R.string.model_removed.takeIf { model.removed },
                        R.string.model_deprecated.takeIf { model.deprecated },
                        R.string.model_unpriced.takeIf { model.unpriced },
                    )
                    if (flags.isNotEmpty()) {
                        line(card, flags.joinToString(" · ") { getString(it) }, R.color.accent_text)
                    }
                }
            }
            line(card, member.measured)
            member.recommended?.let {
                line(card, getString(R.string.member_recommended, it), R.color.ink)
            }
            member.figures.forEach { figure(card, it) }
        }
        val mode = if (detail.live) R.string.experience_live else R.string.experience_paper
        val measured = resources.getQuantityString(
            R.plurals.experience_measured, told.minScored, told.minScored,
        )
        val roles = if (told.automatic) R.string.roles_automatic else R.string.roles_confirmed
        hint(listOf(getString(mode), measured, getString(roles)).joinToString(" "))
    }

    /** A card of figures under [title], each under its name. */
    private fun figures(title: String, told: List<AgentDetail.Line>, paper: Boolean = false) {
        val card = card()
        top(card, title, paper = paper)
        told.forEach { figure(card, it) }
    }

    /** A figure under its name, with what is said of it under it. */
    private fun figure(card: ViewGroup, told: AgentDetail.Line) {
        fact(card, told.name, told.figure.text, Words.colorOf(told.figure.tone))
        told.others.forEach { line(card, it.text, Words.colorOf(it.tone), end = true) }
        told.share?.let { meter(card, it, R.color.accent_text) }
        told.notes.forEach { line(card, it, R.color.muted, end = true) }
        if (told.unreliable) line(card, getString(R.string.unreliable), R.color.accent_text, end = true)
    }

    /** An amount of an asset. Without its asset until the exchange has told that. */
    private fun amount(quantity: String, asset: String): String =
        if (asset.isEmpty()) quantity else getString(R.string.amount, quantity, asset)

    private fun holder(holder: AgentDetail.Holder?): String? =
        holder?.let { getString(R.string.holder, it.model, it.provider) }

    private fun card(): ViewGroup {
        val card = layoutInflater.inflate(R.layout.card, records, false) as ViewGroup
        records.addView(card)
        return card
    }

    /** What a card is of, whether that is on paper, and how it stands. */
    private fun top(
        card: ViewGroup,
        title: String,
        paper: Boolean = false,
        end: String? = null,
        endColor: Int = R.color.ink,
    ) {
        val top = layoutInflater.inflate(R.layout.card_top, card, false)
        top.text(R.id.title).text = title
        top.findViewById<View>(R.id.paper).visibility = visibleIf(paper)
        val stands = top.text(R.id.end)
        stands.text = end
        stands.setTextColor(getColor(endColor))
        stands.visibility = visibleIf(end != null)
        card.addView(top)
    }

    private fun fact(card: ViewGroup, of: Int, value: String?, color: Int = R.color.ink) =
        fact(card, getString(of), value, color)

    /** A line of a card. What is not known is shown as a dash, and said to be not known. */
    private fun fact(card: ViewGroup, of: String, value: String?, color: Int = R.color.ink) {
        val row = layoutInflater.inflate(R.layout.fact_row, card, false)
        row.text(R.id.of).text = of
        val told = row.text(R.id.value)
        told.text = value ?: getString(R.string.unknown)
        told.contentDescription = getString(R.string.unknown_said).takeIf { value == null }
        told.setTextColor(getColor(color))
        card.addView(row)
    }

    private fun line(into: ViewGroup, words: String, color: Int = R.color.soft, end: Boolean = false) {
        val line = layoutInflater.inflate(R.layout.line, into, false) as TextView
        line.text = words
        line.setTextColor(getColor(color))
        if (end) line.textAlignment = View.TEXT_ALIGNMENT_VIEW_END
        into.addView(line)
    }

    private fun meter(card: ViewGroup, percent: Int, color: Int) {
        val meter = layoutInflater.inflate(R.layout.meter, card, false) as ProgressBar
        meter.progress = percent.coerceIn(0, meter.max)
        meter.progressTintList = ColorStateList.valueOf(getColor(color))
        card.addView(meter)
    }

    /** A card that says that there is nothing, and when there will be. */
    private fun empty(title: Int, hint: Int) {
        val card = card()
        top(card, getString(title))
        line(card, getString(hint))
    }

    private fun heading(title: Int) = words(R.layout.heading, getString(title))

    private fun note(words: String) = words(R.layout.note, words)

    private fun hint(words: String) = words(R.layout.hint, words)

    /** A line of its own among the records, as [layout] writes it. */
    private fun words(layout: Int, words: String) {
        val line = layoutInflater.inflate(layout, records, false) as TextView
        line.text = words
        records.addView(line)
    }

    private fun text(id: Int): TextView = findViewById(id)

    companion object {
        private const val AGENT = "agent"
        private const val NAME = "name"
        private const val TAB = "tab"
        private const val NO_AGENT = -1L

        /** Opens the agent [id] of the dashboard. [name] is shown until the service tells it. */
        fun open(from: Activity, id: Long, name: String) {
            val agent = Intent(from, AgentActivity::class.java)
            from.startActivity(agent.putExtra(AGENT, id).putExtra(NAME, name))
        }
    }
}
