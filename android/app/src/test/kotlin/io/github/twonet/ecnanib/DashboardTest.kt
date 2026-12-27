package io.github.twonet.ecnanib

import org.json.JSONException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class DashboardTest {
    /** What `GET /app/v1/agents` answers: two agents, one of which holds a position. */
    private val told = """
        {
          "account": {"email": "ada@example.com", "administrator": false, "unread": 2},
          "agents": [
            {
              "id": 7, "name": "Swing", "pair": "BTCUSDT", "market": "futures", "leverage": 5,
              "timeframe": "15m", "mode": "paper", "state": "running", "halted_by": null,
              "unit": "USDT", "allocated": "1,000.00", "realized": "+13.20",
              "made": "+13.20", "share": "+1.32%", "tone": "rise", "holding": null,
              "cost": {"thirty_days": "$1.24", "today": "$0.08", "notes": []},
              "stage": "Next cycle", "next": 1798365600000
            },
            {
              "id": 9, "name": "Scalper", "pair": "ETHUSDT", "market": "spot", "leverage": 1,
              "timeframe": "1H", "mode": "live", "state": "paused",
              "halted_by": "It reached its daily loss limit",
              "unit": "USDT", "allocated": "500.00", "realized": "\u22124.10",
              "made": null, "share": null, "tone": "",
              "holding": {"long": true, "quantity": "0.25", "asset": "ETH", "entry": "3,410.5"},
              "cost": {"thirty_days": "Unknown", "today": "$0.00", "notes": ["2 calls without a price"]},
              "stage": "No cycles while it is paused", "next": null
            }
          ],
          "worth": [
            {"mode": "live", "unit": "USDT", "agents": 1, "allocated": "500.00", "worth": null,
             "made": null, "tone": "", "after": null, "without": null},
            {"mode": "paper", "unit": "USDT", "agents": 1, "allocated": "1,000.00",
             "worth": "1,013.20", "made": "+13.20 (+1.32%)", "tone": "rise", "after": "+11.96",
             "without": null}
          ],
          "unlisted": [],
          "archived": 3,
          "in_use": {"agents": 2, "of": 10},
          "running": {"agents": 1, "of": 5},
          "halted": false,
          "spent": {"figure": "$1.24", "notes": ["2 calls without a price"]}
        }
    """.trimIndent()

    @Test
    fun theDashboardIsReadAsTheServiceTellsIt() {
        val dashboard = Dashboard.read(told)
        assertEquals("ada@example.com", dashboard.email)
        assertEquals(3, dashboard.archived)
        assertEquals(2, dashboard.inUse.agents)
        assertEquals(10, dashboard.inUse.of)
        assertEquals(1, dashboard.running.agents)
        assertFalse(dashboard.halted)
        assertEquals("$1.24", dashboard.spent)
        assertEquals(listOf("2 calls without a price"), dashboard.spentNotes)

        val swing = dashboard.agents[0]
        assertEquals(7L, swing.id)
        assertEquals("Swing", swing.name)
        assertTrue(swing.futures)
        assertEquals(5, swing.leverage)
        assertEquals("15m", swing.timeframe)
        assertFalse(swing.live)
        assertEquals(Dashboard.State.RUNNING, swing.state)
        assertNull(swing.haltedBy)
        assertEquals("+13.20", swing.made)
        assertEquals("+1.32%", swing.share)
        assertEquals(Dashboard.Tone.RISE, swing.tone)
        assertNull(swing.holding)
        assertEquals(1798365600000L, swing.next)
    }

    /** What is not known is `null`, and never the text "null" or a zero. */
    @Test
    fun whatIsNotKnownIsNotMadeUp() {
        val dashboard = Dashboard.read(told)
        val scalper = dashboard.agents[1]
        assertTrue(scalper.live)
        assertFalse(scalper.futures)
        assertEquals(Dashboard.State.PAUSED, scalper.state)
        assertEquals("It reached its daily loss limit", scalper.haltedBy)
        assertNull(scalper.made)
        assertNull(scalper.share)
        assertNull(scalper.next)
        assertEquals(Dashboard.Tone.NEITHER, scalper.tone)
        assertEquals("\u22124.10", scalper.realized)
        val holding = scalper.holding!!
        assertTrue(holding.long)
        assertEquals("0.25", holding.quantity)
        assertEquals("ETH", holding.asset)
        assertEquals("3,410.5", holding.entry)

        val live = dashboard.worth[0]
        assertTrue(live.live)
        assertNull(live.worth)
        assertNull(live.made)
        val paper = dashboard.worth[1]
        assertFalse(paper.live)
        assertEquals("1,013.20", paper.worth)
        assertEquals("+13.20 (+1.32%)", paper.made)
    }

    /** UI-004: only what the service calls Live is Live. A state that is not known runs nothing. */
    @Test
    fun whatIsNotKnownIsNeitherLiveNorRunning() {
        val changed = told.replace("\"mode\": \"live\"", "\"mode\": \"shadow\"")
            .replace("\"state\": \"running\"", "\"state\": \"dreaming\"")
        val dashboard = Dashboard.read(changed)
        assertTrue(dashboard.agents.none { it.live })
        assertTrue(dashboard.worth.none { it.live })
        assertEquals(Dashboard.State.ERROR, dashboard.agents[0].state)
    }

    /** An answer that is no dashboard is refused whole: nothing of it is shown. */
    @Test
    fun whatIsNoDashboardIsRefused() {
        assertThrows(JSONException::class.java) { Dashboard.read("<html>Sign in</html>") }
        assertThrows(JSONException::class.java) { Dashboard.read("{}") }
        assertThrows(JSONException::class.java) { Dashboard.read(told.replace("\"name\": \"Swing\", ", "")) }
    }
}
