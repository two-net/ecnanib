package io.github.twonet.ecnanib

import android.app.Activity
import android.content.Context
import android.text.format.DateUtils
import android.view.View
import android.view.ViewGroup
import android.widget.BaseAdapter

/**
 * The agents of the dashboard, one card each (APP-005). A card is pressed to open its agent
 * (APP-009).
 *
 * Paper is told from Live by a badge, which Live has not (UI-004). A state, a side and a result
 * are told in words and by their signs: a color says nothing that the text does not.
 */
class AgentRows(private val screen: Activity) : BaseAdapter() {
    private var agents: List<Dashboard.Agent> = emptyList()

    fun show(agents: List<Dashboard.Agent>) {
        this.agents = agents
        notifyDataSetChanged()
    }

    override fun getCount(): Int = agents.size

    override fun getItem(position: Int): Dashboard.Agent = agents[position]

    override fun getItemId(position: Int): Long = agents[position].id

    override fun hasStableIds(): Boolean = true

    override fun getView(position: Int, recycled: View?, parent: ViewGroup): View {
        val row = recycled ?: screen.layoutInflater.inflate(R.layout.agent_row, parent, false).also {
            // That it is pressed shows within its rounded corners.
            it.clipToOutline = true
        }
        val agent = agents[position]
        row.text(R.id.name).text = agent.name
        row.text(R.id.market).text = market(agent)
        row.findViewById<View>(R.id.paper).visibility = if (agent.live) View.GONE else View.VISIBLE

        val state = row.text(R.id.state)
        state.setText(Words.of(agent.state))
        state.setTextColor(screen.getColor(Words.colorOf(agent.state)))
        val why = row.text(R.id.halted_by)
        why.text = agent.haltedBy
        why.visibility = if (agent.haltedBy == null) View.GONE else View.VISIBLE

        row.text(R.id.position).text = position(agent)
        val result = row.text(R.id.result)
        result.text = result(agent)
        result.setTextColor(screen.getColor(Words.colorOf(agent.tone)))
        row.findViewById<View>(R.id.open).visibility =
            if (agent.made == null) View.VISIBLE else View.GONE
        row.text(R.id.cost).text = cost(agent)
        row.text(R.id.stage).text = stage(agent)
        return row
    }

    private fun market(agent: Dashboard.Agent): String =
        Words.market(screen, agent.pair, agent.futures, agent.leverage, agent.timeframe)

    private fun position(agent: Dashboard.Agent): String {
        val holding = agent.holding ?: return screen.getString(R.string.agent_no_position)
        val side = if (holding.long) R.string.agent_long else R.string.agent_short
        return screen.getString(side, holding.quantity, holding.asset, holding.entry)
    }

    /**
     * What the agent made. While it holds a position that depends on a price, which the web
     * interface tells: here it is what its closed trades made, and said to be that. The line
     * under it says where the rest is told.
     */
    private fun result(agent: Dashboard.Agent): String {
        val made = agent.made
            ?: return screen.getString(R.string.agent_realized, agent.realized, agent.unit).trim()
        val amount = "$made ${agent.unit}".trim()
        val share = agent.share ?: return amount
        return screen.getString(R.string.agent_result, share, amount)
    }

    private fun cost(agent: Dashboard.Agent): String {
        val cost = screen.getString(R.string.agent_cost, agent.costThirtyDays, agent.costToday)
        return (listOf(cost) + agent.costNotes).joinToString("\n")
    }

    /** What the team is at, with when the next cycle begins, in the time of the device (UI-003). */
    private fun stage(agent: Dashboard.Agent): String {
        val next = agent.next ?: return agent.stage
        return screen.getString(R.string.agent_next, agent.stage, Words.at(screen, next))
    }
}

/** How a state, a result and a time are worded and colored, wherever they are shown. */
object Words {
    /**
     * A time as the device tells it, in its own time zone (UI-003): the time of day, with the
     * day where that is not today, and with the year where that is not this one.
     */
    fun at(context: Context, time: Long): String {
        val day = when {
            DateUtils.isToday(time) -> 0
            else -> DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_ABBREV_MONTH
        }
        return DateUtils.formatDateTime(context, time, DateUtils.FORMAT_SHOW_TIME or day)
    }

    /** The market of an agent in a line: its pair, its market and its timeframe. */
    fun market(context: Context, pair: String, futures: Boolean, leverage: Int, timeframe: String): String =
        when {
            futures -> context.getString(R.string.agent_futures, pair, leverage, timeframe)
            else -> context.getString(R.string.agent_spot, pair, timeframe)
        }

    fun of(state: Dashboard.State): Int = when (state) {
        Dashboard.State.DRAFT -> R.string.state_draft
        Dashboard.State.RUNNING -> R.string.state_running
        Dashboard.State.PAUSED -> R.string.state_paused
        Dashboard.State.STOPPED -> R.string.state_stopped
        Dashboard.State.ERROR -> R.string.state_error
    }

    fun colorOf(state: Dashboard.State): Int = when (state) {
        Dashboard.State.RUNNING -> R.color.rise_text
        Dashboard.State.PAUSED -> R.color.accent_text
        Dashboard.State.ERROR -> R.color.fall_text
        Dashboard.State.DRAFT, Dashboard.State.STOPPED -> R.color.muted
    }

    fun colorOf(tone: Dashboard.Tone): Int = when (tone) {
        Dashboard.Tone.RISE -> R.color.rise_text
        Dashboard.Tone.FALL -> R.color.fall_text
        Dashboard.Tone.NEITHER -> R.color.ink
    }

    /** The records of an agent, as their tab names them. */
    fun of(tab: AgentDetail.Tab): Int = when (tab) {
        AgentDetail.Tab.POSITIONS -> R.string.tab_positions
        AgentDetail.Tab.DECISIONS -> R.string.tab_decisions
        AgentDetail.Tab.TRADES -> R.string.tab_trades
        AgentDetail.Tab.COST -> R.string.of_cost
        AgentDetail.Tab.EXPERIENCE -> R.string.tab_experience
    }

    /** How far a step of a cycle is. */
    fun of(progress: AgentDetail.Progress): Int = when (progress) {
        AgentDetail.Progress.WAITING -> R.string.progress_waiting
        AgentDetail.Progress.RUNNING -> R.string.progress_running
        AgentDetail.Progress.COMPLETED -> R.string.progress_completed
        AgentDetail.Progress.FAILED -> R.string.progress_failed
        AgentDetail.Progress.SKIPPED -> R.string.progress_skipped
    }

    /** How far a cycle is: one that has come to its end has decided. */
    fun ofCycle(progress: AgentDetail.Progress): Int = when (progress) {
        AgentDetail.Progress.RUNNING -> R.string.decision_running
        AgentDetail.Progress.COMPLETED -> R.string.decision_completed
        else -> of(progress)
    }

    /** What has come to its end is in no color: what it came to is told beside it. */
    fun colorOf(progress: AgentDetail.Progress): Int = when (progress) {
        AgentDetail.Progress.RUNNING -> R.color.accent_text
        AgentDetail.Progress.COMPLETED -> R.color.ink
        AgentDetail.Progress.FAILED -> R.color.fall_text
        AgentDetail.Progress.WAITING, AgentDetail.Progress.SKIPPED -> R.color.muted
    }

    fun colorOf(standing: AgentDetail.Standing): Int = when (standing) {
        AgentDetail.Standing.WITHIN -> R.color.rise_text
        AgentDetail.Standing.NEAR -> R.color.accent_text
        AgentDetail.Standing.OVER -> R.color.fall_text
    }
}
