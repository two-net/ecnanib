package io.github.twonet.ecnanib

import io.github.twonet.ecnanib.AgentDetail.Records
import org.json.JSONException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class AgentDetailTest {
    /** What `GET /app/v1/agents/7` answers of an agent, with [records] of it. */
    private fun told(records: String) = """
        {
          "id": 7, "name": "Swing", "pair": "BTCUSDT", "market": "futures", "leverage": 5,
          "timeframe": "15m", "mode": "paper", "state": "running", "halted_by": null,
          "base": "BTC", "unit": "USDT", "archived": null, "next": 1798365600000,
          "halted": false, "blockers": [],
          "cycle": {"id": 41, "mode": "paper", "at": 1798364700000, "status": "completed",
                    "action": "Open long", "why": "The trend is up.", "cost": "$0.0160"},
          "steps": [
            {"name": "Snapshot", "holder": "Market data and indicators", "state": "completed",
             "came": "Taken"},
            {"name": "Strategist", "holder": "Claude Opus", "state": "running", "came": ""},
            {"name": "Risk Guard", "holder": "Fixed limits, no AI", "state": "waiting", "came": ""}
          ],
          "holds": {"positions": 1, "orders": 2},
          "records": $records
        }
    """.trimIndent()

    private val position = """
        {"of": "positions",
         "position": {
           "mode": "paper", "long": true, "quantity": "0.02", "entry": "50,001.5", "leverage": 5,
           "margin": "200.01", "liquidation": "40,001.2", "estimated": true,
           "take_profit": {"price": "52,000.0", "rests": false},
           "stop_loss": {"price": "49,000.0", "rests": true},
           "proposed": {"model": "Claude Opus", "provider": "Claude"}, "approved": null,
           "opened": 1798354800000,
           "facts": [["Risk at entry", "10.03 USDT"], ["Fees so far", "0.50"]],
           "closing": false, "unprotected": false
         },
         "orders": [
           {"id": 3, "at": 1798354860000, "kind": "Stop-loss", "side": "Sell", "buys": false,
            "quantity": "0.02", "price": "Triggers at 49,000.0", "filled": "Nothing",
            "state": "Resting"}
         ]}
    """.trimIndent()

    private val nothingHeld = """{"of": "positions", "position": null, "orders": []}"""

    private val decisions = """
        {"of": "decisions", "decisions": [
          {"id": 42, "mode": "paper", "at": 1798365600000, "status": "running",
           "action": "Deciding", "why": "The cycle is running.", "cost": ""},
          {"id": 41, "mode": "live", "at": 1798364700000, "status": "skipped",
           "action": "No decision", "why": "The market was closed.", "cost": "$0.0000"}
        ]}
    """.trimIndent()

    private val trades = """
        {"of": "trades", "trades": [
          {"id": 9, "mode": "live", "at": 1798361100000, "long": false, "quantity": "0.02",
           "entry": "50,500.0", "exit": "51,025.5",
           "result": {"text": "\u221210.51", "tone": "fall"}, "fees": "0.71",
           "funding": "0.10 received", "net": {"text": "\u221211.12", "tone": "fall"},
           "in_risk_units": "\u22121.11R", "why": "Stop-loss",
           "proposed": {"model": "Claude Opus", "provider": "Claude"},
           "approved": {"model": "Gemini Pro", "provider": "Gemini"},
           "lesson": "The stop was too tight."},
          {"id": 8, "mode": "paper", "at": null, "long": true, "quantity": "0.01",
           "entry": "49,000.0", "exit": "Unknown", "result": {"text": "Unknown", "tone": ""},
           "fees": "0.00", "funding": "None", "net": {"text": "Unknown", "tone": ""},
           "in_risk_units": null, "why": "Unknown", "proposed": null, "approved": null,
           "lesson": null}
        ]}
    """.trimIndent()

    private val cost = """
        {"of": "cost",
         "periods": [
           {"name": "Today", "figure": {"text": "$0.08", "tone": ""}, "others": [],
            "notes": ["6 calls"]},
           {"name": "Lifetime", "figure": {"text": "Unknown", "tone": ""}, "others": [],
            "notes": ["96 calls", "2 calls of unknown cost left out"]}
         ],
         "by_provider": [
           {"name": "Claude", "figure": {"text": "$1.00", "tone": ""}, "others": [], "notes": [],
            "share": 100},
           {"name": "Grok", "figure": {"text": "Unknown", "tone": ""}, "others": [], "notes": [],
            "share": null}
         ],
         "by_role": [],
         "efficiency": [
           {"name": "Trading result", "figure": {"text": "+13.20 USDT", "tone": "rise"},
            "others": [{"text": "\u22120.002 BTC", "tone": "fall"}], "notes": []}
         ],
         "budgets": [
           {"name": "Daily budget", "used": "$2.80 of $3.50 used in this UTC day: 80%",
            "level": "Close to the budget", "percent": 80, "standing": "near",
            "then": "At 100% the agent is paused.", "not_counted": null},
           {"name": "Monthly budget", "used": "$9.00 of $9.00 used in this UTC month: 100%",
            "level": "Used up", "percent": 100, "standing": "over",
            "then": "No model is asked.", "not_counted": "1 call of unknown cost is not counted."}
         ]}
    """.trimIndent()

    private val experience = """
        {"of": "experience",
         "members": [
           {"role": "Strategist",
            "model": {"name": "Claude Opus", "provider": "Claude", "deprecated": true,
                      "removed": false, "unpriced": false},
            "measured": "Strength 62%, from 40 scored decisions and 9 closed trades.",
            "recommended": "Gemini Pro of Gemini, strength 71%",
            "figures": [
              {"name": "Correct", "figure": {"text": "62%", "tone": ""}, "others": [],
               "sample": "25 of 40", "note": null, "unreliable": false},
              {"name": "Net result", "figure": {"text": "+4.10 USDT", "tone": "rise"},
               "others": [], "sample": null, "note": "After fees", "unreliable": true}
            ]},
           {"role": "Risk Reviewer", "model": null,
            "measured": "Not measured yet: 0 of 20 scored decisions.", "recommended": null,
            "figures": []}
         ],
         "shared": "Claude", "automatic": false, "min_scored": 20}
    """.trimIndent()

    @Test
    fun anAgentIsReadAsTheServiceTellsIt() {
        val agent = AgentDetail.read(told(position))
        assertEquals(7L, agent.id)
        assertEquals("Swing", agent.name)
        assertTrue(agent.futures)
        assertEquals(5, agent.leverage)
        assertFalse(agent.live)
        assertEquals(Dashboard.State.RUNNING, agent.state)
        assertEquals("BTC", agent.base)
        assertNull(agent.archived)
        assertEquals(1798365600000L, agent.next)
        assertEquals(1, agent.positions)
        assertEquals(2, agent.orders)

        val cycle = agent.cycle!!
        assertEquals(41L, cycle.id)
        assertEquals(1798364700000L, cycle.at)
        assertEquals(AgentDetail.Progress.COMPLETED, cycle.progress)
        assertEquals("Open long", cycle.action)
        val progress = agent.steps.map { it.progress }
        val expected = listOf(
            AgentDetail.Progress.COMPLETED, AgentDetail.Progress.RUNNING, AgentDetail.Progress.WAITING,
        )
        assertEquals(expected, progress)
        assertEquals("Claude Opus", agent.steps[1].holder)
    }

    @Test
    fun aPositionIsReadWithItsLevelsAndTheOrdersThatRest() {
        val records = AgentDetail.read(told(position)).records as Records.Positions
        assertEquals(AgentDetail.Tab.POSITIONS, records.tab)
        val held = records.position!!
        assertTrue(held.long)
        assertFalse(held.live)
        assertEquals("0.02", held.quantity)
        assertEquals("200.01", held.margin)
        assertEquals("40,001.2", held.liquidation)
        assertTrue(held.estimated)
        assertEquals(AgentDetail.Level("52,000.0", false), held.takeProfit)
        assertEquals(AgentDetail.Level("49,000.0", true), held.stopLoss)
        assertEquals(AgentDetail.Holder("Claude Opus", "Claude"), held.proposed)
        assertNull(held.approved)
        assertEquals(1798354800000L, held.opened)
        assertEquals(listOf("Risk at entry" to "10.03 USDT", "Fees so far" to "0.50"), held.facts)

        val order = records.orders.single()
        assertEquals("Stop-loss", order.kind)
        assertFalse(order.buys)
        assertEquals("Triggers at 49,000.0", order.price)

        // An agent that holds nothing holds no position, and none is made up.
        val none = AgentDetail.read(told(nothingHeld)).records as Records.Positions
        assertNull(none.position)
        assertTrue(none.orders.isEmpty())
    }

    @Test
    fun decisionsAndTradesAreReadWithTheModeThatEachWasIn() {
        val decided = (AgentDetail.read(told(decisions)).records as Records.Decisions).decisions
        assertEquals(AgentDetail.Progress.RUNNING, decided[0].progress)
        assertEquals("", decided[0].cost)
        assertFalse(decided[0].live)
        assertEquals(AgentDetail.Progress.SKIPPED, decided[1].progress)
        // UI-004: one agent can have decided on paper and with real funds.
        assertTrue(decided[1].live)

        val closed = (AgentDetail.read(told(trades)).records as Records.Trades).trades
        val lost = closed[0]
        assertTrue(lost.live)
        assertFalse(lost.long)
        assertEquals(1798361100000L, lost.at)
        assertEquals(AgentDetail.Figure("\u221211.12", Dashboard.Tone.FALL), lost.net)
        assertEquals("\u22121.11R", lost.inRiskUnits)
        assertEquals("The stop was too tight.", lost.lesson)
        assertEquals(AgentDetail.Holder("Gemini Pro", "Gemini"), lost.approved)
        // What is not known is `null`, or what the service says in its place: never a zero.
        val unknown = closed[1]
        assertNull(unknown.at)
        assertNull(unknown.inRiskUnits)
        assertNull(unknown.proposed)
        assertNull(unknown.lesson)
        assertEquals(AgentDetail.Figure("Unknown", Dashboard.Tone.NEITHER), unknown.net)
    }

    @Test
    fun theCostIsReadWithWhatIsSaidOfEachFigure() {
        val spent = AgentDetail.read(told(cost)).records as Records.Cost
        assertEquals(listOf("Today", "Lifetime"), spent.periods.map { it.name })
        assertEquals("Unknown", spent.periods[1].figure.text)
        assertEquals(listOf("96 calls", "2 calls of unknown cost left out"), spent.periods[1].notes)
        assertEquals(100, spent.byProvider[0].share)
        // A cost that is not known has no share of the whole.
        assertNull(spent.byProvider[1].share)
        assertTrue(spent.byRole.isEmpty())
        val result = spent.efficiency.single()
        assertEquals(Dashboard.Tone.RISE, result.figure.tone)
        assertEquals(listOf(AgentDetail.Figure("\u22120.002 BTC", Dashboard.Tone.FALL)), result.others)

        val (daily, monthly) = spent.budgets
        assertEquals("Close to the budget", daily.level)
        assertEquals(80, daily.percent)
        assertEquals(AgentDetail.Standing.NEAR, daily.standing)
        assertNull(daily.notCounted)
        assertEquals(AgentDetail.Standing.OVER, monthly.standing)
        assertEquals("1 call of unknown cost is not counted.", monthly.notCounted)
    }

    @Test
    fun theExperienceIsReadWithWhatEachFigureIsTakenFrom() {
        val team = AgentDetail.read(told(experience)).records as Records.Experience
        assertEquals("Claude", team.shared)
        assertFalse(team.automatic)
        assertEquals(20, team.minScored)

        val strategist = team.members[0]
        assertTrue(strategist.model!!.deprecated)
        assertFalse(strategist.model!!.removed)
        assertEquals("Gemini Pro of Gemini, strength 71%", strategist.recommended)
        val (correct, net) = strategist.figures
        assertEquals(listOf("25 of 40"), correct.notes)
        assertFalse(correct.unreliable)
        assertEquals(listOf("After fees"), net.notes)
        assertTrue(net.unreliable)

        val reviewer = team.members[1]
        assertNull(reviewer.model)
        assertNull(reviewer.recommended)
        assertTrue(reviewer.figures.isEmpty())
    }

    /**
     * UI-004 and the like: only what the service calls Live is Live, and what it names that
     * this version does not know is never taken for the better.
     */
    @Test
    fun whatIsNotKnownIsNotTakenForTheBetter() {
        val changed = told(position).replace("\"mode\": \"paper\"", "\"mode\": \"shadow\"")
            .replace("\"state\": \"running\"", "\"state\": \"dreaming\"")
            .replace("\"status\": \"completed\"", "\"status\": \"pondering\"")
        val agent = AgentDetail.read(changed)
        assertFalse(agent.live)
        assertFalse((agent.records as Records.Positions).position!!.live)
        assertEquals(Dashboard.State.ERROR, agent.state)
        assertEquals(AgentDetail.Progress.FAILED, agent.cycle!!.progress)
        assertEquals(AgentDetail.Progress.FAILED, agent.steps[1].progress)

        val budget = cost.replace("\"standing\": \"near\"", "\"standing\": \"elsewhere\"")
        val spent = AgentDetail.read(told(budget)).records as Records.Cost
        assertEquals(AgentDetail.Standing.NEAR, spent.budgets[0].standing)
    }

    /** What is told a second time is the same, so that a screen leaves what it shows alone. */
    @Test
    fun whatIsToldAgainIsTheSame() {
        for (records in listOf(position, nothingHeld, decisions, trades, cost, experience)) {
            assertEquals(AgentDetail.read(told(records)), AgentDetail.read(told(records)))
        }
        val before = AgentDetail.read(told(position))
        val after = AgentDetail.read(told(position.replace("\"rests\": false", "\"rests\": true")))
        assertNotEquals(before, after)
        assertNotEquals(before.records, after.records)
        assertEquals(before.steps, after.steps)
    }

    /** The records are asked for by the names that the service knows them by. */
    @Test
    fun theRecordsAreNamedAsTheServiceNamesThem() {
        val slugs = AgentDetail.Tab.entries.map { it.slug }
        assertEquals(listOf("positions", "decisions", "trades", "cost", "experience"), slugs)
        assertEquals(AgentDetail.Tab.TRADES, AgentDetail.Tab.named("trades"))
        assertEquals(AgentDetail.Tab.POSITIONS, AgentDetail.Tab.named("settings"))
        assertEquals(AgentDetail.Tab.POSITIONS, AgentDetail.Tab.named(null))
    }

    /** An answer that is no agent is refused whole: nothing of it is shown. */
    @Test
    fun whatIsNoAgentIsRefused() {
        assertThrows(JSONException::class.java) { AgentDetail.read("<html>Sign in</html>") }
        assertThrows(JSONException::class.java) { AgentDetail.read("{}") }
        assertThrows(JSONException::class.java) {
            AgentDetail.read(told(position).replace("\"name\": \"Swing\", ", ""))
        }
        // Records that this version does not know, and records that are not what they say.
        assertThrows(JSONException::class.java) { AgentDetail.read(told("""{"of": "prompts"}""")) }
        assertThrows(JSONException::class.java) { AgentDetail.read(told("""{"of": "trades"}""")) }
        assertThrows(JSONException::class.java) {
            AgentDetail.read(told(position.replace("\"opened\": 1798354800000,", "")))
        }
    }
}
