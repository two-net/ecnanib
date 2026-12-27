package io.github.twonet.ecnanib

import android.app.Activity
import android.text.format.DateUtils
import android.view.View
import android.view.ViewGroup
import android.widget.BaseAdapter
import android.widget.TextView

/**
 * The agents of the dashboard, one card each (APP-005).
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

    // A card leads nowhere yet: nothing of it is pressed.
    override fun areAllItemsEnabled(): Boolean = false

    override fun isEnabled(position: Int): Boolean = false

    override fun getView(position: Int, recycled: View?, parent: ViewGroup): View {
        val row = recycled ?: screen.layoutInflater.inflate(R.layout.agent_row, parent, false)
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

    private fun market(agent: Dashboard.Agent): String = when {
        agent.futures -> screen.getString(
            R.string.agent_futures, agent.pair, agent.leverage, agent.timeframe,
        )
        else -> screen.getString(R.string.agent_spot, agent.pair, agent.timeframe)
    }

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
        val day = if (DateUtils.isToday(next)) 0 else DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_ABBREV_MONTH
        val at = DateUtils.formatDateTime(screen, next, DateUtils.FORMAT_SHOW_TIME or day)
        return screen.getString(R.string.agent_next, agent.stage, at)
    }

    private fun View.text(id: Int): TextView = findViewById(id)
}

/** How a state and a result are worded and colored, wherever they are shown. */
object Words {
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
}
