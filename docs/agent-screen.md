# Agent screen

The agent screen shows: live team status, the current position and protective orders, an equity curve, the trade list, performance figures (return, win rate, average R, profit factor, largest drawdown, fees, funding), and the decision timeline with every role's output and the Risk Guard result (FR-RPT-2). A Demo or Live badge is always visible on it (FR-UI-3), and Demo results are never combined with Live results (FR-BIN-11). The agent screen shows the team at work as an animated pipeline: each role appears with its provider and model, moves through waiting, working, done, or failed, and the hand-off between roles is visible as the cycle progresses (FR-ANI-1).

It is the page of the state of an agent, `/agents/<id>/state`, which the dashboard, the list of the agents, the bell, and every other page of the agent lead to (FR-UI-2). So one screen says what the agent is doing now, what the market of its pair does, how it has performed, and why it made each decision, beside the controls that start, pause, resume, and stop it. Nothing of it is stored for the screen: every figure is worked out from the rows of its user each time the page is asked for.

The page is `AgentStatus.razor` in `src/Ecnanib/WebUi/Pages/Agents`. Its parts are beside it: the market of the pair in `TerminalMarket.razor`, the desk in `AgentDeskPanel.razor` and `Desk.razor`, with what a desk is made from in `DeskBuilder.cs` and `DeskView.cs`, what stands beside the records in `AgentSide.razor`, and the records in `AgentDecisions.razor` with `RoleCallAnswer.razor` and `RiskCheckRules.razor`, `AgentOrdersTab.razor`, `AgentTradeList.razor`, `AgentPerformance.razor`, `AgentPromptsTab.razor`, `AgentLessonsTab.razor`, and `AgentChangesTab.razor`. The texts are in `TerminalPages.cs` and `DeskPages.cs`, with `AgentReportPages.cs`, `AgentStatePages.cs`, and `AgentPages.cs`. What it reads is `IStoredAgents` and `IAgentControls` in `src/Ecnanib/Agents`, `IAgentReports`, `IRecordedCycles`, `IOrderRecords`, `IAgentCharts`, `IPromptTemplates`, `IAiUsage`, and `ITestCycles` in `src/Ecnanib/DecisionEngine`, `ILessons` in `src/Ecnanib/Experience`, `ICatalogModels` in `src/Ecnanib/Catalog`, `INotifications` in `src/Ecnanib/Notifications`, and `IExchangeMarketWatch` in `src/Ecnanib/ExchangeGateway`. What is written to it over its connection is `LiveFeed` and `LiveAgentMarket.razor` in `src/Ecnanib/WebUi/Live`, and what the roles of a cycle do is `ICycleProgress` in `src/Ecnanib/DecisionEngine`. What moves is in `src/Ecnanib/wwwroot/app.css`, with `desk.js` for the desk and `charts.js` for the two charts. The rules below are enforced by `AgentScreenPageTests`, `AgentTerminalPageTests`, `TerminalMarketTests`, `DeskBuilderTests`, and `AgentModeBadgeTests` in `tests/Ecnanib.Tests/Agents`, by `AgentReportTests`, `EquityCurveTests`, `OrderRecordsTests`, `CycleRecordTests`, and `CycleProgressTests` in `tests/Ecnanib.Tests/DecisionEngine`, by `LiveFeedTests`, `LivePageTests`, `LiveListenerTests`, and `LiveRuleTests` in `tests/Ecnanib.Tests/LiveUpdates`, and by `MotionStyleTests` in `tests/Ecnanib.Tests/Animation`.

What the state of an agent is, and its controls, are in [agents.md](agents.md). What the equity of an agent is, how it is recorded over time, and what the result of a position is, are in "The equity of an agent", "The equity of an agent over time", and "The results of a position" in [orders.md](orders.md). What a loss limit counts from is in "The loss limits" in [risk-guard.md](risk-guard.md), what a track record measures in "The measures" in [experience.md](experience.md), what a cycle records in [team.md](team.md), how a page follows what changes in [live-updates.md](live-updates.md), and whose rows a request reaches in [ownership.md](ownership.md).

## What stands where

```
Agents  ›  Swing
Swing  [Demo]  [Running]              Pause   Run a test cycle   Close position now   Stop   Edit
Running, since 24 November 2026, 09:00 UTC. You started the agent. …

┌ what its user has not read about the agent, the newest three ───────────────────────────────┐
┌ the pair: BTC/USDT  Spot  1h   100,250.00   +1.2%   24h high   24h low   24h volume ────────┐
┌ The desk ──────────────────────────────── Cycle of 09:00: the Strategist is writing a plan ─┐
│  MA    SA    ST    RM    RG    EX                                                           │
┌ 1h candles ──────────────────────────────────────┐ ┌ Order book ──────┐ ┌ Market trades ────┐
┌ Position ─────┐ ┌ Decisions  Open orders (2)  Order history  Trades  Performance  Prompts ──┐
│ Figures       │ │ Lessons  Changes                                                          │
│ Limits        │ │ … the part of the records that the address names …                        │
```

| Part | What it is | How it changes |
|---|---|---|
| The head | The name of the agent, the badge of its mode, its state, why it is in it, and its controls. | With the page. |
| What its user has not read | The newest three notifications about the agent that are not read, each with a button that marks it as read. | With the page. |
| The market of the pair | The bar of the pair, and under the desk the chart of its candles, the order book, and the trades of the market. | Over the connection, as the market watch says it. |
| The desk | The team at work: a cycle as it goes, and at rest the last one of the mode that the agent is in. | Over the connection, as the cycle says it. |
| Beside the records | The position, the figures, and the loss limits. | Over the connection, as the price of the position is read. |
| The records | One part at a time: the decisions, the orders, the trades, the performance, the prompts, the lessons, and the changes of the state. | With the page. |

The page asks for itself again when something of its agent changes, so what is written with the page is that of now as well: see "The page".

## Per mode

| Rule | Detail |
|---|---|
| **The head has the badge of the agent,** beside its name. | As every page of an agent has (FR-UI-3). `AgentModeBadgeTests` holds every route of the pages of an agent to it. |
| **The figures and the charts are of the mode that the agent is in.** | The performance figures, the equity, the limits, the orders, and the market of the pair are those of the mode that the agent is in now, in the asset that its symbol is priced in. An agent that was switched to Live has made nothing there, whatever it made in Demo. |
| **A trade, a decision, and a change of the state say the mode that they were of.** | The trade list is every position that the agent closed, the decisions are its latest cycles, and the changes are every change of its state, in either mode. Each says the mode that the agent was in then, which stays as it was when the agent is switched: a trade and a change in a column of their table, and a decision that was made in the other mode than the agent is in with the badge of that mode, before why it ended as it did. |
| **Nothing is added up over both modes.** | A trade of the other mode is on the list, and in no figure. |
| **The exchange of the desk names the market and the mode that the orders go to.** | "Binance Spot, Demo", as the agent is now. |

## The head

| Rule | Detail |
|---|---|
| **Under the name it says the state, since when, and why** (FR-AGT-10). | "Running, since 24 November 2026, 09:00 UTC. You started the agent." Then until when a daily loss limit halts the agent (FR-RSK-8), and what the state means, where the state appears (NFR-USA-2). The state is beside the name as well, as a label that says it in a word. |
| **It offers the controls of the state that the agent is in.** | Start, Pause, and Resume, each in the states that `AgentStates.After` names: see [agents.md](agents.md). For an agent in Demo each is a form with one button. For an agent in Live each leads to the page that asks once more, and a form that is posted here all the same changes nothing (FR-UI-3). |
| **Stopping and closing the position each ask once more.** | "Stop", where the agent can be stopped, and "Close position now", where it holds one (FR-AGT-11, FR-AGT-12). Each leads to a page of its own, which the frame opens over the screen: see "What opens over a page" in [layout.md](layout.md). |
| **A test cycle is run from here** (FR-CYC-12). | "Run a test cycle" is a form with one button: the team is asked as at a candle close, the Risk Guard checks what it plans, and no order is placed. The request lasts as long as the cycle, and the desk shows the cycle as it goes. When it is recorded, the screen is asked for again, says "Test cycle recorded", and has the test as the first of its decisions. What kept one from running is said on the screen, as what kept a control from working is. See "A test cycle" in [cycles.md](cycles.md). |
| **"Edit" leads to the settings of the agent.** | The form of [agents.md](agents.md). |
| **A form that changed nothing is answered on the screen with why.** | Above the market, in a part that is read out: the key that blocks, the roles that have no model, what stands in the way at Binance, or until when the agent is halted, with where to go about it. |
| **What its user has not read about the agent is said first** (FR-RSK-7, FR-NTF-1). | The newest three, each with what it is about, when it was raised, what it says, and "Mark as read", and under them a link to the rest. Marking one leads back to the screen. |

## The market of the pair

`TerminalMarket.razor` is written twice: as the bar of the pair above the desk, and as the chart with the order book and the trades under it.

| Rule | Detail |
|---|---|
| **It is the market that the agent trades in** (FR-BIN-3). | The public market data of Binance for the market and the environment of the agent: Spot or Futures, Demo or Live. The figures are what the market watch of the Exchange Gateway holds, `IExchangeMarketWatch`: one reading serves every page that is open, and no page asks Binance for anything by itself. See "Market streams" in [exchange.md](exchange.md). |
| **The bar says the pair and the figures of its day.** | The pair with its market and the timeframe of the agent, what it last traded at, how far it moved in 24 hours, the high and the low of the day, and its volume in both assets. A contract of the Futures market says its mark price, its index price, and its funding rate with when funding is next due. |
| **The chart is of the candles that the cycles of the agent are given.** | `IAgentCharts` reads them for the user of the page, with their two moving averages and their RSI, as the data package works them out: see "The indicators" in [cycles.md](cycles.md). The candle that is forming is drawn after them, and when a candle closes the candles are read again. The chart of an agent of another user is not found (NFR-SEC-3). |
| **It draws the open position, and the closed trades.** | The entry, the stop-loss, and the take-profit of the position as lines, and each closed trade of the page that was read, whose exit price is known, as a mark where it was opened and one where it was closed. |
| **A script draws it, and computes nothing.** | `charts.js` draws what the part writes into its element. The page carries no style and no script of its own: see [security.md](security.md). |
| **What the chart shows is in a table as well.** | "Show the last 12 candles as a table": the open, the high, the low, and the close of each, its volume, the two averages, and the RSI. The open, high, low, and close of the newest candle stand beside the heading as text. |
| **The order book says the best 9 levels of each side,** | with the spread between them and how the two sides weigh. On Futures it says the mark price between them. |
| **The trades of the market are listed newest first,** | with the executions of the agent among them, each marked as the agent's. |
| **Rows that change several times a second are not read out.** | A screen reader is given a sentence in place of the rows of the book and of the trades, which is not announced as it changes. |
| **What is not known says so, and is never written as a number.** | "Not known", and where no candle is known that the candles are not known at the moment. The rest of the screen is there. |
| **A price that rose and one that fell are told apart by more than a colour** (FR-THM-5). | By an arrow or a sign, where the direction matters. |
| **It follows the watch over the connection of the page** (FR-NTF-2). | The watch tells it no oftener than twice a second what changed, and the part writes that again. On pages that are paused it is written once, with what the watch held then. The two parts are told apart by the agent, so they stay as the page asks for itself again and as another part of the records is opened. |

## The desk

Under the bar of the pair the page has "The desk". It is the live team status of the screen (FR-RPT-2), and shows the team at work (FR-ANI-1): six stations in the order that a cycle goes through them, joined by wires, and a ticket that carries the plan from the Strategist to the exchange.

```
┌ MA ──────────┐   ┌ ST ──────────┐   ┌ RM ──────────┐   ┌ RG ──────────┐   ┌ EX ──────────┐
│ Market       │──▶│ Strategist   │──▶│ Risk Manager │──▶│ Risk Guard   │──▶│ Exchange     │
│ Analyst      │   │ gpt-…        │   │ grok-…       │   │ Fixed rules, │   │ Binance Spot,│
│ claude-…     │   │ Writing a    │   │              │   │ not AI       │   │ Demo         │
│ Bullish, …   │   │ plan.        │   │              │   │ ✓ ✓ ✓ ✓ ✓ …  │   │              │
└──────────────┘   │ ┌ ticket ──┐ │   └──────────────┘   └──────────────┘   └──────────────┘
┌ SA ──────────┐──▶│ │OPEN LONG │ │
│ Sentiment    │   └──────────────┘
│ Analyst …    │
└──────────────┘
```

| Rule | Detail |
|---|---|
| **The four roles, each with its provider and model.** | The Market Analyst, the Sentiment Analyst, the Strategist, and the Risk Manager, each as a station, with its model by the name that the catalog has for it, and the mark of the provider of the model. A role that was given none says "No model chosen". |
| **The Risk Guard and the exchange are stations as well.** | The Risk Guard says "Fixed rules, not AI" in place of a model (FR-RSK-3), and the exchange the market and the mode that the orders go to. So the desk shows the whole way of a decision, and where a plan was stopped. |
| **Each station says what it does now, as a word.** | Waiting, working, done, failed, or not needed: see "What a station does". The word is beside the mark of the station, for whoever does not see the mark (NFR-USA-1). |
| **Each station says what it found, in words.** | An analyst its bias with its reasons, the Strategist the reasons of its plan, the Risk Manager its verdict with its reasons, the Risk Guard what its rules came to, and the exchange what became of each order. What a model answered is written as text, like everything else on a page (NFR-SEC-4). |
| **The hand-off is the wire into the next station, and the ticket.** | A wire flows while the station that it leads to works, and is drawn through once that station, or one after it, has done something. The ticket lies at the station that has the plan, and is stamped by each that it passed: "Approved", "Reduced ×0.50", "Vetoed", "Cleared", "Rejected", "Sent", "Not sent", "Test only". A plan that holds writes no ticket. |
| **The ticket says the plan.** | What it does, in capitals, the symbol with the timeframe and the candle, and its entry, stop-loss, take-profit, and risk fraction, with the quantity and the leverage once the Risk Guard sized it. A ticket that was vetoed or rejected stays at the station that refused it, and says so. |
| **The Risk Guard shows one mark for each rule.** | A rule that held, one that did not, and one that was not applied are told apart by their mark, and the station says in words what they came to: "All 17 rules passed. Size 0.01 BTC.", or "Rejected:" with the first rule that did not hold (FR-RSK-9). |
| **It follows the cycle as it runs.** | What each station does and says is written to the page as it changes, over the connection of the page: see "The pages" in [live-updates.md](live-updates.md) and "The progress of a cycle" in [cycles.md](cycles.md). What a role found is on the desk as soon as its answer is validated, before the cycle is recorded. |
| **The line beside the heading says what the team is at.** | While a cycle runs: "Cycle of 09:00: the analysts are reading the market", and for a test "Cycle of 09:00 (test)". The steps that no station stands for are said there: the orders that are settled, the data package, and the record. While none runs and the agent does: how the last cycle ended, and "Next candle closes at 10:00", with a ring that fills as the candle goes. For an agent that does not run: "Last cycle:" with how it ended, or the state of the agent. |
| **A cycle that has ended stays for 5 seconds,** with how each station ended. | A cycle is gone the moment that its record is stored. Then the desk is at rest. A cycle of the agent that starts within those seconds takes its place. |
| **At rest, the desk is of the mode that the agent is in.** | It shows the last cycle of that mode, as the exchange that it names is of that mode (FR-BIN-11). An agent whose last cycle was in the other mode has a desk with nothing on it: that cycle is among the decisions, where it says its mode. |
| **A Strategist that was not asked says why.** | That a required report is missing, when the Market Analyst gave none. That the cycle ended before its turn, when the report is there: a cycle that a loss limit ended is one. |
| **At rest the desk shows the last cycle that was recorded,** a test cycle among them. | `DeskBuilder.For` makes it from the record, as the page read it: what each role answered, the checks of the Risk Guard, and what became of the orders. It has no ticket: the orders are said by the exchange. An agent that has run no cycle has every station waiting, and its two analysts say "Waiting for the next candle close.", or "Not running." for an agent that does not run. |
| **A cycle that runs and the same cycle as it is recorded are one desk.** | `DeskBuilder.Of` makes a desk from either, by the same rules, so nothing jumps when the record takes the place of the cycle. `DeskBuilderTests` holds that, station by station. |
| **A test cycle is shown on the same desk.** | The desk shows the cycle that started last, and says in its line that it is a test. Its exchange says "A test cycle sends no order.", and its ticket is stamped "Test only". |
| **The other pages that show a cycle which runs have no desk.** | The list of the cycles and the page that runs a test cycle say its steps as words: see "The pages" in [live-updates.md](live-updates.md). |

### What a station does

| It says | When | Of a role | Of the Risk Guard and the exchange |
|---|---|---|---|
| **waiting** | Nothing was asked of it yet, or no cycle runs. | Its model is not called: the cycle has not come to it. | The cycle has not come to it. |
| **working** | It is at work now. | Its model is being called, also when it is called once more (FR-TEAM-9): "No valid answer. Asking once more." | The rules are being applied, or the orders are going to the exchange. |
| **done** | It did what it is there for. | It gave a valid result, and says what it found. | Every rule held, or the orders were sent. |
| **failed** | It did not. | It gave no valid result, also when it was called once more. A Sentiment Analyst that failed does not end the cycle: "The cycle goes on without sentiment." | A rule did not hold, or an entry was not placed, with why. |
| **not needed** | The cycle went by it. | The Strategist when a report that it needs is missing, and the Risk Manager for a plan that opens no position: "Not required: this action reduces risk." | A cycle that made no plan to check, or placed no order. |

| Rule | Detail |
|---|---|
| **Nothing relies on a colour, or on what moves** (FR-THM-5). | The word says what a station does, and its text what it found. The mark beside the word is for the eye alone, and is hidden from a screen reader. The marks of the rules are hidden as well, and the Risk Guard says what they came to. |
| **A page whose scripts have not run tells it all.** | Everything of the cycle is in the page as words. `desk.js` draws the wires where the stations stand on this screen, sets the ticket on its tray, and shows what a station says letter by letter: it reads what the page says, and computes nothing of the cycle. |
| **The page carries no style and no script for it.** | The content security policy allows neither: see [security.md](security.md). A station names its state and a wire its own, and the look and what moves are in `app.css`. |
| **The desk is one part of the page, in every state.** | The desk of a cycle, of a cycle that has ended, and of the team at rest are the same part, at the same place, and the browser changes what a station says in the station that is there: that is what lets a change be shown as one. `LivePageTests` holds that nothing of the desk is taken away as a cycle starts, goes on, and ends. |

### What moves

What moves on the desk, and for how long, is in "What moves" in [motion.md](motion.md): the ticket that travels, hops, is stamped, and leaves, the wire that flows while work is handed over, the ring of a station that works, and the line beside the heading, which is highlighted when it changes.

| Rule | Detail |
|---|---|
| **When the device asks for reduced motion, nothing moves** (FR-ANI-4). | Nor when the user reduced it: see "Choosing how much moves" in [motion.md](motion.md). A station goes from one state to the next at once, and the ticket lies where it is. |
| **A change takes between 150 and 400 milliseconds, and what moves by itself is of a state that is live** (FR-ANI-5). | The ring of a station that works and the wire that flows, for as long as that lasts. Nothing that moves holds up a click or a key. |
| **What nobody sees rests** (FR-ANI-6). | The desk says `data-moves`, and the script of the pages marks it `data-offscreen` while it is off the screen, and the page `data-hidden` while its tab is in the background. The stylesheet pauses the ring and the wire for either. |
| **`MotionStyleTests` holds `app.css` to these.** | The rules are those of everything that moves: see [motion.md](motion.md). |

## The position, the figures, and the limits

Beside the records the page says the open position of the agent, its figures, and how much of its two loss limits is used. The three are one part of the page, which is written over the connection as the position changes and as its price is read: see "The pages" in [live-updates.md](live-updates.md) and "The position on a page" in [orders.md](orders.md).

| Rule | Detail |
|---|---|
| **The position says what it would make now, first.** | After the fee of its entry, and on Futures after its funding, with its sign, and the same in R where the risk of the position is known. Beside its heading the position says its side, "▲ Long" or "▼ Short". |
| **Then what it holds, and its protection as it rests on the exchange.** | Its size, its entry price, its stop-loss, and its take-profit. A stop-loss and a take-profit are said when an order for each rests on the exchange, and "None rests" otherwise: the price alone protects nothing. A stop-loss that the team moved says so. |
| **A position of the Futures market says its leverage, its margin, and where it would be liquidated,** | and a position of the Spot market what it is worth. |
| **An agent that holds nothing says so.** | "No open position. The team reviews at each candle close." |
| **It is valued at the price that the page follows for it.** | The mark price on Futures, and the price that the symbol last traded at on Spot, as the equity of the agent is worked out. The feed of the part follows that one price, and the part values the position again each time that it is read (FR-NTF-2). |
| **The equity and the limits are valued again with it.** | The equity is what the page worked out, by the rule of the dashboard, with the open position at the price of now in place of the price that the page had. How much of the daily loss limit and of the drawdown limit is used is measured at that equity, as the Risk Guard measures it (FR-RSK-8): "1.2% of 5.0%", with a bar that says the same. So the three are of now without the page being written again. |
| **What is not known is said as not known, and never as a number.** | Where the watch has no price for the position, what it would make says "Not known", with "The price is not known at the moment.", and the equity is what the page worked out, or "Not known". |
| **The page never waits for Binance.** | It asks the exchange nothing. It is written with the price that the watch has, and the connection brings the price within a second. |
| **The figures that no price moves are written with the page.** | The closed trades, the win rate, the average result in R, the fees, on Futures the funding, and the AI calls and the tokens of the last 90 days, of which the calls lead to the usage of the agent. They are of the mode that the agent is in. |
| **Under the limits it says what holds them.** | The risk per trade, on Futures the leverage cap, and that fixed rules enforce these and no model can change them (FR-RSK-3). |
| **A gain and a loss carry their sign and an arrow as well as their colour** (FR-THM-5). | A figure that changed counts to its new value, and its ground flashes once in the colour of the way that it went (FR-ANI-2): see [motion.md](motion.md). |

## The records

The records of the agent are shown one part at a time, as the address says: `/agents/<id>/state` is the decisions, and `?tab=` names another part.

| Part | Address | What it shows |
|---|---|---|
| Decisions | `/agents/<id>/state` | The latest decisions of the team. See "Decision timeline". |
| Open orders | `?tab=orders` | The orders of the agent that rest on the exchange now, with how many they are in the name of the part. |
| Order history | `?tab=order-history`, and `&orders=<page>` | Every order that the agent sent and that is over, newest first, 25 to a page. |
| Trades | `?tab=trades`, and `&trades=<page>` | The closed trades. See "Trade list". |
| Performance | `?tab=performance` | The equity after each closed trade, and the performance figures. See "Performance figures". |
| Prompts | `?tab=prompts`, and `&role=<role>` | The prompt templates that the roles of the agent are called with now, one role at a time (FR-PRM-7): see "The page" in [prompts.md](prompts.md). Its user reads them and cannot edit them. |
| Lessons | `?tab=lessons` | The newest lessons of the agent, each with a switch that keeps it in or out of later prompts, and a way to delete it, which asks once more (FR-EXP-6, FR-EXP-7): see "Lessons" in [experience.md](experience.md). |
| Changes | `?tab=changes` | Every change of the state of the agent, newest first, each with its cause, its time, and its mode (FR-AGT-10), and what each state means. |

| Rule | Detail |
|---|---|
| **The parts are links.** | Each part has an address, and the link of the part that is shown says so to a screen reader. Another part opens as a page of its own, with the market, the desk, and what stands beside the records staying as they are: their parts are the same on every address of the screen. |
| **An address that names a part which there is not has no page.** | An unknown part, a part twice, a role that there is not, no whole number for a page, a page after the last one, and a page or a role on another part than its own are each answered with "not found": the screen shows what its address asks for, and never something else in its place. |
| **An order says its client order id,** by which the exchange knows it (FR-BIN-9). | With when it was placed, its type, its side, its prices, its amount, and what became of it. An order that rests says how far it is from what the symbol last traded at. Whether it only reduces a position is said for an order of the Futures market, and is "n/a" for one of the Spot market, which has no such orders. A buy and a sell are told apart by an arrow as well as a colour (FR-THM-5). See "The orders of an agent" in [orders.md](orders.md). |
| **The switch of a lesson sends its form as it is set.** | The page has no field that its user types in: see "The page". |
| **Each part is asked for by owner.** | The orders, the lessons, and the changes of an agent of another user are not found (NFR-SEC-3). |

## Performance figures

`IAgentReports` reads how one agent has performed, in one snapshot:

```csharp
public interface IAgentReports
{
    Task<AgentReport?> OfAgentAsync(Guid userId, Guid agentId, int tradesPage, CancellationToken cancellationToken);
}

public sealed record AgentReport(
    AgentEquity Equity, AgentFigures Figures, EquityCurve Curve, AgentTrades Trades, IReadOnlyList<TradePoint> TradeCurve);

public sealed record AgentFigures(
    decimal? NetResult, decimal? ReturnPercent, TrackRecord Record, int Closed, decimal Fees, bool FeesValued, decimal Funding);
```

| Figure | What it is |
|---|---|
| **Equity** | The capital that its user allocated to the agent, plus its net profit or loss to date, with what its open position would make now. |
| **Net result** | The equity, less the capital: what the agent made or lost to date, after fees and funding, with its sign. |
| **Return** | The net result in percent of the capital that the agent is allocated now, with its sign. |
| **Win rate** | The trades that made more than nothing, among the counted trades, in percent. |
| **Average R** | The mean result of a counted trade, in R, with its sign. |
| **Profit factor** | The R of the winning trades over the R of the losing ones, or "No losing trade". |
| **Largest drawdown** | The deepest fall of the recorded equity from its peak, in percent of the peak. See "The largest drawdown". |
| **Fees** | What Binance charged for the executions of the orders of the agent, as far as they are valued: a cost, written with no sign. |
| **Funding** | What its positions received as funding on the Futures market, less what they paid, with its sign. |

| Rule | Detail |
|---|---|
| **They are the part "Performance" of the records.** | Under the chart of the equity, each with its name, and under them what each is of. The equity, the win rate, the average result, the fees, and the funding stand beside the records as well, on every part. |
| **The equity is worked out as the dashboard works it out, by one rule.** | `AgentEquities.Valued`, from what `AgentResults.RowsAsync` says is settled of the result of the agent, with its open position at the price that the watch has: see "The four figures" in [dashboard.md](dashboard.md). So the screen of an agent and its card on the dashboard say the same equity. |
| **What is not known is said as not known, and never as a number.** | Where the watch has no price for the open position, the equity, the net result, and the return say "Not known". They are not what is settled of them. What is settled is said all the same: the fees, the funding, and the figures of the closed trades. |
| **The return is on the capital that the agent is allocated now.** | The specification names a return and does not define it. Agent equity is the capital plus the net result, so the return is the net result as a share of the capital. A capital that its user changed changes the return, and the page says the capital that it is a share of. |
| **The win rate, the average R, and the profit factor are those of a track record,** in R. | `TrackRecord.Of`, by the rule of the experience screens: see "The measures" in [experience.md](experience.md). They are of the positions that the agent closed in the mode that it is in. A trade counts once it has a result in R, and the page says how many trades the figures are of, how many closed trades are not counted yet, that a record is a small sample, and how many results are estimates. |
| **The fees and the funding are the sums that are in the equity.** | `AgentRows.Fees` and `AgentRows.Funding`, which `AgentResults.RowsAsync` reads with `ResultSums` for the equity (FR-BIN-10), each said on its own. The fee of an entry that opened nothing is among the fees. A fee that could not be valued is not, and the page says so. |
| **An amount is written as the dashboard writes it.** | See "How a figure is written" in [layout.md](layout.md). A profit or a loss has its sign, so a loss is told from a profit without a colour (FR-THM-5). |

### The largest drawdown

```csharp
public sealed record EquityDrawdown(decimal Percent, decimal Amount, DateTimeOffset? PeakAt, DateTimeOffset LowAt);

public static class EquityCurves
{
    public static EquityCurve Of(IReadOnlyList<EquityPoint> recorded, int mostPoints = MostPoints);
    public static EquityDrawdown? LargestDrawdown(IReadOnlyList<EquityPoint> recorded);
}
```

| Rule | Detail |
|---|---|
| **It is counted as the drawdown limit counts a drawdown** (FR-RSK-8). | The fall of the equity from its peak, in percent of the peak, by `LossLimits.LossPercent`: the measure that the agent is halted on, so its user reads it against the limit that they set. The specification names a largest drawdown and does not say its unit. The drawdown in R of the experience screens is not on this page, so the page has one figure of that name. |
| **It is counted over the recorded equity,** every recording of it. | The rows of the agent in its mode and its asset, in the order of time: see "The equity of an agent over time" in [orders.md](orders.md). The peak is the highest result that was seen, and starts at the capital, which is a result of nothing: an agent that only lost fell from the capital that it began with, and the page says so. |
| **Of a day of longer ago than 90 days, one recording is stored.** | The equity over time is thinned to the latest recording of each day after 90 days (NFR-DAT-5), so a fall within such a day is no longer counted, and the largest drawdown that the page says can be smaller once the day of a fall is thinned. The drawdown limit is not counted from these rows. See "Thinning the equity over time" in [retention.md](retention.md). |
| **A capital that its user changed makes no drawdown, and takes none away.** | The peak is worked out anew for the capital of a recording, by `EquityMarks.Under`, as what watches the loss limits does it: the fall is the same share of the peak as before. |
| **The largest is the largest in percent.** | Two amounts under two capitals are not told which is the larger. The page says the fall as an amount as well, and from when to when it was. |
| **It differs from the limit in two things,** which the page does not hide. | The peak that the limit is counted from starts anew when the limit halts the agent, and this one never does: it is the largest fall that there was. And it is counted over the recordings, of which an agent that holds a position has one in a quarter of an hour at the most, so a fall between two of them is not in it. |
| **An equity that never fell from a peak has none.** | The figure says "None". |

## Equity curve

The equity curve of the screen is the equity of the agent after each of its closed trades, above the performance figures:

```csharp
public sealed record TradePoint(DateTimeOffset ClosedAt, decimal NetResult, decimal Equity);
```

| Rule | Detail |
|---|---|
| **It goes from the capital to what the agent is worth now.** | It starts at the capital that the agent is allocated, has one point after each closed trade of the mode that the agent is in, which is the capital plus the net results of its closed trades up to that one, and ends at the equity of now, with the open position where there is one. A trade whose result is not recorded yet is not on it. `TradeCurves` makes it, of the newest `TradeCurves.MostPoints` trades at the most. |
| **A script draws it, and computes nothing.** | `charts.js`, from what the part writes into its element: the points, the capital, and the equity of now. The page carries no style and no script of its own: see [security.md](security.md). |
| **The capital is on the chart whatever the equity is.** | The line is read against it. |
| **What the chart shows is said in words.** | Above it, that it is the equity after each closed trade, in which mode and in which asset. Whoever does not see it is told that the trades are listed under "Trades", where each says what it made, and its values are read with the arrow keys. |
| **It has no colour for a profit and none for a loss that words do not say** (FR-THM-5). | The figures under it carry their signs. |
| **The equity as it was recorded over time is not drawn.** | It is read all the same: the largest drawdown is counted over it. See "Not built yet". |

## Trade list

The trades of an agent are the positions that it closed, the latest close first, 25 to a page:

```csharp
public sealed record AgentTrades(int Total, int Page, int Pages, IReadOnlyList<AgentTrade> Trades);

public sealed record AgentTrade(
    Guid PositionId, TradingMode Mode, Market Market, string Symbol, string Asset, PositionSide Side,
    decimal? Quantity, decimal EntryPrice, decimal? ExitPrice, DateTimeOffset OpenedAt, DateTimeOffset ClosedAt,
    ExitReason? ExitReason, AgentTradeResult? Result, bool Estimate);

public sealed record AgentTradeResult(decimal NetResult, decimal Fees, decimal Funding, decimal? ResultInR, TimeSpan Held);
```

| Rule | Detail |
|---|---|
| **A trade is a position that is closed.** | The open position is no trade yet: it is the position beside the records. |
| **A row says when it was closed, its side, its entry and its exit, its size, what it made, the same in R, why it was closed, how long it was held, and its mode.** | How long it was held is said in candles of the timeframe of the agent. |
| **What it held is what was executed of its entry.** | A position has one entry. What the position holds grows less as it is closed in parts, so the position itself does not say how much it held. A position that no entry of the agent is stored for says "Not known". |
| **The exit price is the average of the orders that closed it,** by what each executed. | A stop-loss, a take-profit, and a close at the market, each at its average price. Where no order of the agent closed it, because it was closed at Binance, and where one of them says no price, the exit price says "Not known": an average of the others would be a price that looks right, and is not. |
| **Its result is the one that was recorded for it.** | The net result with its sign, the same in R, from its row of `position_results`: see "The results of a position" in [orders.md](orders.md). A result is recorded some minutes after the close. Until then the trade says "Not recorded yet". |
| **What an estimate is, is said under the list,** when a trade of the page is one. | A result of which not all is what Binance said, and a position of which a part left the agent by no order of the agent. |
| **How it was closed is said in words.** | By its stop-loss, by its take-profit, by the team, by its user, by the service because its protection could not be placed or a loss limit was reached, or at Binance by no order of the agent. |
| **A profit and a loss carry their sign as well as their colour, and a side its arrow** (FR-THM-5). | |
| **The pages are links.** | "Older trades" and "Newer trades", to `/agents/<id>/state?tab=trades&trades=<page>`. An address that names a page which there is not is answered with "not found": see "The records". |
| **The trades of the page that was read are the marks of the chart.** | See "The market of the pair". |

## Decision timeline

The decisions of an agent are its latest cycles, the latest first, 18 at the most, each as a complete record. `IRecordedCycles` reads them:

```csharp
Task<IReadOnlyList<CycleRecord>> LatestRecordsAsync(
    Guid userId, Guid agentId, int count, bool includeTests, CancellationToken cancellationToken);
```

| Rule | Detail |
|---|---|
| **A decision is one line that opens.** | The line says the close of its candle, how the cycle ended, why, in a line, and how many rules of the Risk Guard held. Opened, it shows the record. A decision that is open stays open when the page is written again. |
| **How the cycle ended is said in words.** | The outcome in the words of the list of the cycles: see "The outcome of a cycle" in [team.md](team.md). |
| **Every role's output.** | Each call of a role, in the order the calls were made: the role, the model that was called with the mark of its provider, how the call ended, what was made of its answer, and the structured result that the model answered with, field by field. It is `RoleCallAnswer.razor`, which the timeline of a cycle shows as well: one piece of the page says it in both places. |
| **The Risk Guard result.** | Each check of the plan: what the plan does, the verdict, why, the size of the order that the check computed, and the outcome of every rule with its numbers (FR-RSK-9). It is `RiskCheckRules.razor`, as on the timeline and on the page of the risk checks. A rule that held and one that did not are told apart by their mark and by words that a screen reader reads (FR-THM-5). |
| **The orders that the decision led to, each as it is now.** | |
| **Each decision leads to the timeline of its cycle,** | which has the rest of its record: the summary of its data package, and the usage and the prompt templates of each call (FR-CYC-10). Under the decisions, "Every cycle" leads to the list of the cycles of the agent, and "Risk checks" to its risk checks. |
| **A test cycle is among them, and says that it is one.** | Its user ran it to see what the team would decide, and it placed no orders (FR-CYC-12). The dashboard lists none. |
| **A decision of the other mode says its mode.** | See "Per mode". |
| **The records are read at one moment,** each table once for all of them. | `RecordedCycles` reads one cycle and several by the same lines, so a decision on the screen is what the timeline of its cycle says. On another part of the records the page reads the last cycle alone, for the desk at rest. |
| **What a model wrote is written as text,** | like everything else on a page (NFR-SEC-4). |

## The page

A signed-in user opens the screen of an agent at `/agents/<id>/state`. A visitor is sent to sign in.

| Rule | Detail |
|---|---|
| **It is rendered on the server for each request.** | As every page is. Its forms, which start, pause, and resume the agent, run a test cycle, mark a notification as read, and keep a lesson in or out, are posted with the token of the page: see [security.md](security.md). |
| **Everything is asked for by owner.** | Agents and Notifications take the request, and the Decision Engine and Experience, which may not use Accounts, are handed the user who is signed in. The page of an agent of another user is not found, like that of an agent that does not exist, whatever part of its records is asked for: see [ownership.md](ownership.md). Reading the screen writes nothing. |
| **How the agent has performed is read once for a request.** | A form that changes nothing is answered on the page with why, and the page still shows the desk, the position, and the records as they were read. |
| **It follows what changes** (FR-NTF-2). | When the agent, what it holds, a cycle of it that is recorded, its equity as it is recorded, or a notification of its user changes, the page asks for itself again: the subjects `Agent`, `Holdings`, `Cycle`, `Equity`, and `Notification`. So the head, the records, the desk at rest, and the figures beside the records are those of now without a manual refresh. |
| **A form of the screen leads back to the part that it was sent from.** | A control of the head, the test cycle, and a notification that is marked as read are answered with the address of the screen at the part of the records that was open, so its user stays where they were. |
| **Four parts of it are written over its connection.** | The bar of the pair, the desk, the chart with the order book and the trades, and what stands beside the records. Each stays as the page asks for itself again and as another part of the records is opened: see "The one push channel" in [live-updates.md](live-updates.md). |
| **The equity of an agent says when it is recorded.** | A trigger of `equity_snapshots` says a row that is added, with its agent: see "What the database says" in [live-updates.md](live-updates.md). The result of a position is recorded with a notification of its user, which the page follows, and the loss limits of its agent are evaluated after it, which records its equity. |
| **It asks for nothing on a price.** | The position, the equity, and the limits are valued over the connection at the price of the position: see "The feed of a page" in [live-updates.md](live-updates.md). The figures of the part "Performance" are of the moment that the page was written. |
| **A figure that changes counts to its new value** (FR-ANI-2). | What the pair last traded at, what the position would make, and the equity. The state of the agent pops when it is another, the line of the desk is highlighted when it changes, and so is a notification, an order, a trade, or a decision that entered its list (FR-ANI-3). See [motion.md](motion.md). |
| **It can be paused** (NFR-USA-1). | The button of the strip pauses the pages of the device. Paused, the screen makes no connection, and its market, its desk, its position, and its figures are as they were when it was written, until the pages follow again: see "Pausing" in [live-updates.md](live-updates.md). |
| **It has no field to type in.** | A page that asks for itself again has none. It has buttons, links, and the switches of the lessons, and the parts and the pages of the records are links. |
| **Its texts are in one place.** | `TerminalPages` for the screen and `DeskPages` for the desk, with `AgentReportPages`, `AgentStatePages`, `AgentPages`, `CyclePages`, `RiskCheckPages`, and how a figure is written in `Amounts` and `MarketFigures` (NFR-USA-4): see [texts.md](texts.md). The times are in the time zone of the page (NFR-USA-3): see [times.md](times.md). |
| **The tables scroll by themselves on a narrow screen,** | also by keyboard, and the parts stand one under another as far as they do not fit side by side (FR-UI-1). The look is in `app.css`: a page carries no style of its own. |

## Testing

| Test class | What it holds |
|---|---|
| `AgentScreenPageTests` | The page: every part of the screen from what an agent did, an agent that has done nothing, a figure that is not known and then is, that the figures and the curve are of one mode and that what the agent did in the other says its mode, the pages of the trades and a page that there is not, that nothing of another user is on it and that reading it writes nothing. |
| `AgentTerminalPageTests` | The head with the controls of each state in each mode. The newest three of what its user has not read, and the way to the rest. The parts of the records, each with its address, and an address that names none. The order history a page at a time. The prompts one role at a time. The lessons with their switches. What stands beside the records for a contract, with its margin and how much of the limits is used. A test cycle that is run from the screen, what keeps one from running, and the test among the decisions. That the times are in the time zone of its user. |
| `TerminalMarketTests` | The bar of the pair on each market and in each environment. The candles that the chart is handed, with their averages, and the table that says the same. The lines of the open position and the marks of the closed trades. The order book and the trades of the market, with the executions of the agent among them. That what the exchange does not give says so, and the rest of the screen is there. That the market is given a connection on a device whose pages follow, and none on one that paused them. That its times are in the time zone of the user of the page. |
| `DeskBuilderTests` | What a desk is made of, with no page: the six stations of a desk with no cycle on it, each step of a cycle that runs, a role that gave no valid result, a plan that opens no position, one that is reduced, one that is vetoed, one that the Risk Guard rejects, an entry that was not placed, and a test cycle. That the desk of a record says what became of its orders, and that the desk of a cycle that ended is the desk of its record. |
| `AgentReportTests`, `OrderRecordsTests` | How an agent has performed, as it is read: the figures, the curves, and the trades, the mode of the agent, the price of an open position, what the orders of a trade say, the pages, by owner, and that nothing is written. The orders of an agent that rest and that are over, and its latest executions. |
| `EquityCurveTests` | What the recorded equity says, with no database: the largest drawdown, a capital that was changed, and numbers that cannot be worked out with. |
| `CycleRecordTests` | The latest cycles of an agent as complete records: the latest first, by owner, and each as one cycle is read. |
| `LiveFeedTests`, `LivePageTests` | That the part beside the records has the one price of its position followed and asks its page for nothing, that an equity which is recorded has the page of its agent ask again, and that the desk and what stands beside the records travel with what the page follows. The desk as the page is written: the six stations in their order with their models, what each does, a role that failed, a cycle that has ended, the desk at rest, and that no other page has one. That the desk stays one part of the page as a cycle starts, goes on, and ends. The position as the page is written, with the price that the watch has and without one, and its protection. That the feed shows a cycle which has ended for its 5 seconds and reads the cycles again then, and tells a page without the desk none that has ended. |
| `CycleProgressTests` | What the roles of a cycle do as it runs, and what it has found so far: one analyst that is done while the other works, a role that failed, a role that the cycle never came to, and the cycle as it is kept once it has ended. |
| `StartPageDeskTests`, `MotionStyleTests`, `ScriptRuleTests`, `MotionMarkupTests` | The desk on the start page, what moves, in `app.css`, what no script does, and what the page writes for a figure: see "Testing" in [motion.md](motion.md). |
| `LiveListenerTests`, `LiveRuleTests` | That the database says an equity that is recorded, with its agent, and that the trigger is the one of `LiveRules.cs`. |
| `AgentModeBadgeTests` | That every page of an agent has the badge of its mode. |

No test of these drives a browser. `AccessibilityBrowserTests` does, when a run is told to, and opens the screen of an agent in each of its states: see [accessibility.md](accessibility.md). By hand:

1. `docker compose up -d`, and run the application.
2. Sign in, create an agent in Demo, start it, and open its screen: the market of its pair, its desk, of which every station waits, no position, and the records of an agent that has done nothing.
3. Press "Run a test cycle". On the desk the two analysts work, each says what it found in its own time, the wires into the Strategist flow, and the ticket is written, travels from station to station, and is stamped. The exchange says that a test cycle sends no order. The cycle stays for 5 seconds once it has ended, and then the desk shows it at rest, and the test is the first of the decisions. With a key that its provider refuses, a station says "failed".
4. Ask the browser to emulate reduced motion, in the rendering panel of its developer tools, and run another: each station says what it does, and nothing moves.
5. Once it has traded, look at the charts and at the desk on a light and on a dark screen, and at the width of a phone. The console of the browser shows no report of the content security policy.
6. While it holds a position, watch what the position would make, the equity, and the limits: each follows the price within a second, with no reload and no request for the page.

## Not built yet

- The equity as it was recorded over time, as a chart. The chart of the screen is of the equity after each closed trade: what the open position was worth between two trades is in the largest drawdown, and in no line.
- A choice of the time that the chart of the equity is of, and of the candles that the chart of the market shows.
- The steps of the service as stations of the desk: the orders that are settled, the data package, and the record are said in the line beside its heading.
- The desk on the list of the cycles and on the page that runs a test cycle, which say the steps as words.
- The figures of the part "Performance" that move with the price between two changes: the equity, the net result, and the return there are of the moment that the page was written. The equity beside the records is valued over the connection.
- The decisions before the latest 18 on this screen, and the cycles before the latest 50 on the list of the cycles.
- The lessons before the newest page on this screen: the page of the lessons has all of them, with its filters.
- A download of the trades and the decisions of this agent alone. The CSV files are of every agent of the user, and each row names its agent (FR-RPT-4): see [export.md](export.md). The account page and the dashboard lead to them, and this screen does not.
- A way from this screen to the page that switches the agent between Demo and Live: the form of the agent leads to it.
