package io.github.twonet.ecnanib

import android.app.Activity
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.format.DateUtils
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.ListView
import android.widget.ProgressBar
import android.widget.TextView

/**
 * The dashboard (APP-005): what the agents of the account are worth together, and each agent
 * with its market, its state, its result and its AI cost. It tells what the service tells, and
 * changes nothing.
 *
 * It is also where the app starts. Without a service or without a session it shows nothing,
 * and [Screen.start] leads to [ServerActivity] or to [SignInActivity].
 *
 * While it is shown it is read again every [EVERY] milliseconds, so it stays current without
 * anybody asking (UI-002). What could not be read again stays, and is said to be of when it
 * was read.
 */
class DashboardActivity : Activity() {
    private lateinit var store: Store
    private lateinit var server: ServerAddress
    private lateinit var rows: AgentRows
    private lateinit var header: View
    private lateinit var agents: ListView
    private lateinit var waiting: ProgressBar
    private lateinit var status: TextView

    private val later = Handler(Looper.getMainLooper())
    private val again = Runnable { read() }
    private var shown = false
    private var asking = false

    /** When the dashboard that is shown was read. */
    private var readAt: Long? = null

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        store = Store(this)
        val server = store.server
        if (server == null || !store.signedIn) {
            return Screen.start(this, intent.getStringExtra(Screen.NOTICE))
        }
        this.server = server

        setContentView(R.layout.dashboard)
        Screen.keepClear(findViewById(R.id.content))
        waiting = findViewById(R.id.waiting)
        status = findViewById(R.id.status)
        agents = findViewById(R.id.agents)
        findViewById<TextView>(R.id.email).text = store.email

        header = layoutInflater.inflate(R.layout.dashboard_header, agents, false)
        val footer = layoutInflater.inflate(R.layout.dashboard_footer, agents, false)
        agents.addHeaderView(header, null, false)
        agents.addFooterView(footer, null, false)
        rows = AgentRows(this)
        agents.adapter = rows
        footer.findViewById<View>(R.id.web).setOnClickListener {
            Screen.browse(this, server, "/agents")
        }
        val signOut = findViewById<Button>(R.id.sign_out)
        signOut.setOnClickListener {
            signOut.isEnabled = false
            signOut()
        }
    }

    override fun onResume() {
        super.onResume()
        shown = true
        if (::rows.isInitialized) read()
    }

    override fun onPause() {
        shown = false
        later.removeCallbacks(again)
        super.onPause()
    }

    private fun read() {
        later.removeCallbacks(again)
        if (asking) return
        asking = true
        val ask = { store.token()?.let { Api(server).dashboard(it) } ?: Answer.SignedOut }
        Work.run(this, ask) { answer ->
            asking = false
            when (answer) {
                is Answer.Done -> show(answer.value)
                // The session has ended, at the service or on the device.
                Answer.SignedOut -> return@run leave(getString(R.string.session_ended))
                is Answer.Refused -> say(answer.words)
                Answer.Unreachable -> say(getString(R.string.unreachable, server.host))
                Answer.NotUnderstood -> say(getString(R.string.not_understood, server.host))
            }
            if (shown) later.postDelayed(again, EVERY)
        }
    }

    /** Ends the session at the service, and forgets it here whatever the service answers. */
    private fun signOut() {
        later.removeCallbacks(again)
        Work.run(this, { store.token()?.let { Api(server).signOut(it) } }) { leave(null) }
    }

    private fun leave(notice: String?) {
        store.signOut()
        Screen.start(this, notice)
    }

    /** Says that the dashboard could not be read, and of when what is shown is. */
    private fun say(words: String) {
        val read = readAt
        status.text = when (read) {
            null -> words
            else -> {
                val at = DateUtils.formatDateTime(this, read, DateUtils.FORMAT_SHOW_TIME)
                getString(R.string.read_at, words, at)
            }
        }
        status.visibility = View.VISIBLE
        waiting.visibility = View.GONE
    }

    private fun show(dashboard: Dashboard) {
        readAt = System.currentTimeMillis()
        status.visibility = View.GONE
        waiting.visibility = View.GONE
        agents.visibility = View.VISIBLE
        rows.show(dashboard.agents)

        header.findViewById<View>(R.id.halted).visibility = visibleIf(dashboard.halted)
        val totals = header.findViewById<ViewGroup>(R.id.totals)
        totals.removeAllViews()
        dashboard.worth.forEach { totals.addView(total(it, totals)) }
        header.text(R.id.no_totals).visibility = visibleIf(dashboard.worth.isEmpty())

        val counts = getString(
            R.string.counts,
            dashboard.running.agents, dashboard.running.of,
            dashboard.inUse.agents, dashboard.inUse.of,
        )
        val spent = getString(R.string.spent, dashboard.spent)
        val archived = resources.getQuantityString(
            R.plurals.archived, dashboard.archived, dashboard.archived,
        )
        val figures = listOf(counts, spent) + dashboard.spentNotes +
            listOfNotNull(archived.takeIf { dashboard.archived > 0 })
        header.text(R.id.figures).text = figures.joinToString("\n")

        val unlisted = header.text(R.id.unlisted)
        unlisted.text = getString(R.string.unlisted, dashboard.unlisted.joinToString(", "))
        unlisted.visibility = visibleIf(dashboard.unlisted.isNotEmpty())
        header.findViewById<View>(R.id.no_agents).visibility = visibleIf(dashboard.agents.isEmpty())
        header.findViewById<View>(R.id.agents_title).visibility =
            visibleIf(dashboard.agents.isNotEmpty())
    }

    /** What the agents of one mode are worth together. Paper and Live are never added up (UI-004). */
    private fun total(worth: Dashboard.Worth, parent: ViewGroup): View {
        val total = layoutInflater.inflate(R.layout.total, parent, false)
        total.text(R.id.title).setText(if (worth.live) R.string.total_live else R.string.total_paper)
        total.findViewById<View>(R.id.paper).visibility = visibleIf(!worth.live)
        val worthOf = total.text(R.id.worth)
        worthOf.text = when (val known = worth.worth) {
            null -> getString(R.string.unknown)
            else -> getString(R.string.amount, known, worth.unit)
        }
        // A dash is read out as a dash: what is not known is said to be that.
        val notKnown = getString(R.string.unknown_said)
        worthOf.contentDescription = notKnown.takeIf { worth.worth == null }
        val from = if (worth.live) R.plurals.total_from_live else R.plurals.total_from_paper
        total.text(R.id.from).text =
            resources.getQuantityString(from, worth.agents, worth.allocated, worth.agents)
        val made = total.text(R.id.made)
        made.text = worth.made ?: getString(R.string.unknown)
        made.contentDescription = notKnown.takeIf { worth.made == null }
        made.setTextColor(getColor(Words.colorOf(worth.tone)))
        // Not known while an agent holds a position: its price is not told here.
        total.text(R.id.open).visibility = visibleIf(worth.worth == null)
        return total
    }

    private fun visibleIf(visible: Boolean): Int = if (visible) View.VISIBLE else View.GONE

    private fun View.text(id: Int): TextView = findViewById(id)

    private companion object {
        /** How often the dashboard is read again while it is shown. */
        const val EVERY = 15_000L
    }
}
