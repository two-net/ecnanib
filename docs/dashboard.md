# Dashboard

The dashboard shows, per mode: total equity across agents, profit and loss for the day, open positions, a status card per agent, recent decisions, and alerts (FR-RPT-1). Demo results are labeled as Demo everywhere and are never combined with Live results (FR-BIN-11): the page is of one mode, and nothing of the other mode is on it. It opens in the mode that its user last chose on the device, and in Live until they choose.

It is one screen for all of the agents of the user who is signed in (FR-UI-2). Nothing of its figures is stored: each is worked out from the rows of that user each time the page is asked for.

A first-time user sees a setup checklist above them: add keys, create a Demo agent, review its decisions, then consider Live (FR-UI-4). Each step shows as done once its user has completed it. What the user says on it is the one thing that the page stores: see "The setup checklist".

The page is `DashboardOverview.razor` in `src/Ecnanib/WebUi/Pages/Dashboard`, with its texts and its address in `DashboardPages.cs`, and the mode that a device last chose in `DeviceMode.cs` in `src/Ecnanib/WebUi/Pages`, which the experience screen goes by as well. How it writes an amount is `Amounts.cs` in `src/Ecnanib/WebUi/Pages`, and the small line of a card is `Sparkline.razor` in `src/Ecnanib/WebUi/Layout`. What it reads is `IStoredAgents` in `src/Ecnanib/Agents`, `IAgentEquities` and `IRecordedCycles` in `src/Ecnanib/DecisionEngine`, `INotifications` in `src/Ecnanib/Notifications`, and `IGlobalHaltSwitch`. The setup checklist is `SetupChecklist.razor` beside the page, with `SetupProgress.cs` and its texts in `SetupPages.cs`, and reads `IStoredKeys` in `src/Ecnanib/Credentials` and `ISetupMarks` in `src/Ecnanib/Accounts` as well. What keeps the prices followed for it is `LiveFeed` in `src/Ecnanib/WebUi/Live`, with `IOpenPositions` of the Decision Engine and `IExchangePriceWatch` of the Exchange Gateway. The rules below are enforced by `DashboardPageTests` in `tests/Ecnanib.Tests/Dashboard`, by `AgentEquityTests`, `EquityTotalsTests`, `OpenPositionTests`, and `CycleRecordTests` in `tests/Ecnanib.Tests/DecisionEngine`, by `LiveFeedTests` and `LivePageTests` in `tests/Ecnanib.Tests/LiveUpdates`, by `NotificationTests` in `tests/Ecnanib.Tests/Notifications`, and for the setup checklist by `SetupChecklistPageTests` and `SetupProgressTests` in `tests/Ecnanib.Tests/Dashboard` and `SetupMarkTests` in `tests/Ecnanib.Tests/Accounts`.

What the equity of an agent is, is in "The equity of an agent" in [orders.md](orders.md), and what a loss limit counts from in "The loss limits" in [risk-guard.md](risk-guard.md). What a cycle is and how it ends is in [team.md](team.md), what a notification is in [notifications.md](notifications.md), how a page follows what changes in [live-updates.md](live-updates.md), and whose rows a request reaches in [ownership.md](ownership.md). The frame around the page, with the bar, the strip, and the notifications of the bar, is in [layout.md](layout.md).

## One mode for each page

| Rule | Detail |
|---|---|
| **An address that says a mode is of that mode.** | `/dashboard?mode=demo` is the dashboard of Demo, and `/dashboard?mode=live` the dashboard of Live: `DashboardPages.PathOf` and `DashboardPages.ModeOf`. The mode is in the address so that the choice is a link, the page works on a browser whose scripts have not run, and a page can be kept: a page of Demo and a page of Live stand open side by side, and each stays what it is. |
| **An address that says none is of the mode that was chosen last.** | `/dashboard`, which the bar and every other link to the dashboard lead to, is the dashboard of the mode that its user last chose on the device, each time that it is written: `DeviceMode.Of`. So whoever looked at Live comes back to Live. |
| **It is of Live until its user chooses.** | `DeviceMode.Usual`. A user who has no agent in Live yet is told so in place of the cards, with how one comes to be there, and Demo is one link away. |
| **The choice is two links beside the heading.** | "Demo" and "Live", in a navigation with the name "Mode", each to the address that says its mode. The link of the mode that is open says so, `aria-current="page"`, and looks pressed, also on the page whose address says no mode. |
| **Asking for the page of a mode is choosing it.** | The device keeps the mode when the page is asked for at an address that says one: with a link of the choice, or with an address that was kept. It is the one thing that asking for the dashboard changes, and it is on the device: nothing is written to the database. |
| **A page that asks for itself again chooses nothing.** | A dashboard follows what changes, and asks for itself again by itself, at the address that it is at. Were that a choice, a dashboard of Live that is left open in one window would take back what its user chose in another, as often as it does. The request is told apart as the one that is no activity of its user either, `SignedInUser.AskedAgain`: see "The session of a connection" in [accounts.md](accounts.md). |
| **The choice is of both screens that have one.** | The experience screen has the same choice, and the device keeps one mode for the two: whoever chose Live here finds the experience screen in Live where its address says no mode, and what is chosen there is what `/dashboard` opens in. See "The experience screen" in [experience.md](experience.md). No other page chooses: the page of a model has its mode as a filter of its own. |
| **The choice is kept on the device.** | The cookie `__Host-ecnanib-mode`, which `DeviceMode` alone reads and writes: `demo` or `live`, for a year, and none for a device that has chosen nothing. It is what was last looked at there, as the pause of the pages is of the device, and is not stored with the account: another device of the same user has its own. It says nothing of who uses the device, and signing in or out neither sets it nor takes it back: see [security.md](security.md). A cookie that says anything else is taken for none. |
| **An address that names a mode which there is not has no page.** | `?mode=Demo`, `?mode=Live`, `?mode=both`, the choice said twice, and the choice with nothing after it: not found, as everywhere, and nothing is chosen by it. A mode is said in one spelling. |
| **Nothing of one mode is on the page of the other.** | Each part is asked for by mode, or handed over with its mode, and shown on the page of the mode that it says. No total crosses the two, and no page has a figure of both. Under its heading the page says so: "Demo and Live results are kept apart and never combined." |
| **The mode of a figure is the mode that its agent is in.** | The equity of an agent is the result of the mode that the agent is in: see "The equity of an agent" in [orders.md](orders.md). An agent that was switched to Live is worth its capital there, whatever it made in Demo, and is counted in Live alone. |
| **The mode of what happened is the mode that it happened in.** | A cycle says the mode that its agent was in then, and a notification the mode that whoever raised it said. So what a team decided in Demo, and what its user was told about Demo, stay on the page of Demo when the agent is switched to Live: they are never read through the mode that the agent is in now. |
| **What is about no mode is on both pages.** | A notification about a key of an AI provider, which the agents of both modes use. See "Alerts". |
| **Every card says its mode.** | With the badge of the mode, `DEMO` or `LIVE`, as a word (FR-UI-3, FR-THM-5), and the figure of the equity says under it how many agents of which mode it counts: "2 Demo agents". |

## The four figures

Above the cards the page has four figures of the mode, each with its name over it and a line under it: "Equity", "Today", "Open positions", and "Running agents".

`IAgentEquities` reads what the first three are worked out from, for every agent of a user, and `EquityTotals` adds it up:

```csharp
public interface IAgentEquities
{
    Task<IReadOnlyList<AgentEquity>> OfUserAsync(Guid userId, CancellationToken cancellationToken);

    Task<IReadOnlyList<AgentSummary>> SummariesOfUserAsync(Guid userId, CancellationToken cancellationToken);
}

public sealed record AgentEquity(
    Guid AgentId, TradingMode Mode, string Asset, decimal Capital,
    decimal? Equity, decimal? MadeToday, OpenPosition? Position, WatchedPrice? Price, LossLimitUse? Limits = null);

public sealed record AgentSummary(AgentEquity Equity, int Closed, int Counted, int Won, IReadOnlyList<EquityPoint> Trend);

public sealed record EquityTotal(
    TradingMode Mode, string Asset, int Agents, decimal Capital, decimal? Equity, decimal? MadeToday, DateTimeOffset? PricedAt);

public static class EquityTotals
{
    public static IReadOnlyList<EquityTotal> Of(IEnumerable<AgentEquity> equities);
}
```

| Figure | What it says | Under it |
|---|---|---|
| Equity | The equity of the agents of the mode together: the capital that their user allocated to them, plus their net profit or loss to date. | How many agents the mode has: "2 Demo agents". |
| Today | What they made in the UTC day, with its sign: the equity now, less the equity as the day began. | That as a share of what they were worth as the day began, with an arrow: "▼ −0.41% since the UTC day began". Nothing where the mode has no agent, where the figure is not known, where the agents are in more than one asset, and where they were worth nothing as the day began. |
| Open positions | How many agents of the mode hold a position. | What those positions were entered for, together: each quantity times the price that it was entered at, to the whole unit, as "$1,000 position value", and for each asset on its own where they are in several. "None open" where none is. |
| Running agents | How many of the agents of the mode run, of how many there are: "1 of 2". | "All running", or "Some are not running". While the global halt is on, "Global halt is on" in their place (FR-OPS-3): the agents keep their state, and the figure says why none of them opens a position. |

| Rule | Detail |
|---|---|
| **It is the equity that the loss limits are held to, by one rule.** | `AgentResults.RowsAsync` works out what is settled of the result of an agent from its positions, its orders, its executions, and its funding, with the sums of `ResultSums`: the same rows, read the same way, as for a cycle and for a halt. Fees and funding are in it (FR-BIN-10). What differs is where the price of an open position comes from. |
| **Every agent of the mode counts.** | A draft, and an agent that its user paused or stopped, as one that runs: the equity of an agent that has traded nothing is its capital. |
| **The agents of a user are read at one moment.** | In one snapshot, with how each closed its trades and how its equity went of late: a stop-loss that is executed while the page is written is in every figure of the page, or in none. See "Reads that agree" in [persistence.md](persistence.md). |
| **An open position is valued at the price that the watch has.** | `IExchangePriceWatch.Latest`: the mark price on Futures, and the price that the symbol last traded at on Spot, as `PositionValues.PriceOf` says for the equity everywhere. The watch has the price of what someone follows. **The page never waits for Binance,** and asks it nothing: see "Following a price" in [exchange.md](exchange.md). |
| **What is not known is said as not known, and never as a number.** | Where the watch has no price for an open position, the equity of its agent is not known, and neither is its day: "Not known at the moment". It is not what is settled of it, and not nothing. So is the result of an agent of which an order that closed a part of a position says no price yet. `AgentEquity.Equity` and `MadeToday` are empty then. |
| **A total that has a part which is not known is not known.** | It is not the sum of the agents that are: that would be a number which is wrong, and looks right. The agents that are known say their own equity on their cards. How many positions are open, and what they were entered for, is known all the same: neither needs a price of now. |
| **A total is of one mode and one asset.** | The equity of an agent is in the asset that its symbol is priced in. Amounts in two assets are not added up: a mode whose agents are in two assets has a figure for each, in the order of the names of the assets, each with its asset after it and a dot between them: `$300.00 USDC · $1,250.00 USDT`. A user whose symbols are all priced in one asset has one figure, without the name. |
| **A mode without an agent is worth nothing, and says so.** | `$0.00` for its equity and for its day, `0` open positions, and `0 of 0` running. |
| **Profit and loss for the day is the equity now, less the equity as the UTC day began.** | The result as the day began is the one that `EquityMarks.At` says, which the daily loss limit of the agent is counted from: the first result that was worked out in the UTC day, at a cycle or a reconciliation. An agent that was not evaluated in the day has made nothing in it. It includes unrealized profit and loss, as the limit does (FR-RSK-8). |
| **A capital that its user changed today is no profit.** | The marks of an agent are worked out anew for its capital as it is now, so that the agent has lost the same share of its equity in the day as before: see "The loss limits" in [risk-guard.md](risk-guard.md). The amount of the day is then of that share, and not the amount that was lost before the change. |
| **It only reads.** | It writes no mark and no equity over time: what watches the loss limits does, when it evaluates them. Asking for the dashboard halts no agent. |
| **It logs no warning for a price that nobody follows.** | That is how a page finds a price that was not asked for yet, and no failure. |

## How an amount is written

`Amounts` writes every figure of the page, as it writes those of the other screens.

| Rule | Detail |
|---|---|
| **An amount has two decimal places, and its digits are grouped in threes.** | `$1,012.40`. So a column of amounts lines up, and an amount keeps its width as it changes. |
| **An amount in an asset that is a dollar each is written with the dollar sign.** | USDT, USDC, FDUSD, BUSD, TUSD, and USD: `Amounts.Money`. An amount in any other asset is written with the code of the asset after it. |
| **A profit and a loss carry their sign.** | `+$12.40`, `−$5.99`, and `$0.00` for neither: `Amounts.SignedMoney`. The minus is the sign of arithmetic, which is as wide as a plus, and no hyphen. |
| **A rise and a fall have an arrow as well.** | `▲` and `▼` before a share and before what an agent made of its capital, and nothing before what is neither. So a loss is told from a profit without its colour (FR-THM-5): the colour is there too, green for a gain and red for a loss, and says nothing that the sign and the arrow do not. |
| **A share has its sign and a percent sign.** | `−0.41%` for the day, to two places, and `−0.8%` for what an agent made of its capital, to one. |

## A status card per agent

Each agent of the mode has a card, which is a link to the screen of the agent as a whole (see [agent-screen.md](agent-screen.md)).

| Part of the card | What it says |
|---|---|
| Its head | The name of the agent, and its state as a label: `StatePill`, in the words of the pages of the agent (FR-AGT-10). What the states of the cards mean is under the cards, closed until it is asked for: `AgentStateMeanings`, for the states that the cards show (NFR-USA-2). |
| What it trades | Its symbol, its market, its timeframe, and the badge of its mode. |
| Its equity | The equity of the agent, or "Not known at the moment". Beside it, a small line of how its equity went: see below. |
| What it made of its capital | Its equity less its capital, with its arrow, its sign, and the share of the capital: `▼ −$8.20 (−0.8%) since start`. "Not known at the moment" where the equity is not. |
| What it holds | For an agent that holds a position: its side, its quantity in the asset that was bought or sold, and what it would make at the price that it is valued at, where that is known: `Long 0.01 BTC, +$2.50`. For an agent that runs and holds none, "No open position". For any other, its state. |
| Its team | The mark of the model of each of its four roles, in the order of the roles: two letters of the provider, in the colour that the pages give it. Each says its model by name to a screen reader. See "Names and logos" in [legal.md](legal.md). |

| Rule | Detail |
|---|---|
| **The trend is drawn by the server.** | `Sparkline`, from the newest recordings of the equity of the agent in the mode that it is in, 28 at the most (`AgentSummary.TrendPoints`), and what it is worth now, where that is known, as the last point, with a dot. An agent whose equity was never recorded and is not known has no line. It is on a page whose scripts have not run. |
| **It is named in words.** | "Equity trend of Swing", as an image with a name (NFR-USA-1). The figure beside it says the equity as a number, and the line under it what the agent made of its capital. |
| **A card says what is known of its agent.** | An equity that is not known says so on the card of that agent, and the cards of the others say theirs. |
| **The position is the one that the equity counts.** | `AgentEquity.Position` is the open position of the agent as the rows of its equity hold it, read in the same snapshot. An agent has one at the most. An entry that is on its way is no position. |
| **What it would make is before fees and funding.** | It is what `OpenPosition.UnrealizedAt` says at the price that the watch has. The protection of a position, and the price that it is valued at, are on the screen of its agent. |
| **The agents are in the order of the list of the agents:** | the oldest first. |
| **A mode without an agent says so in place of the cards.** | In Demo with the link that creates one: "No Demo agents yet. Create one." In Live with how an agent comes to be there (FR-AGT-7): "No Live agents yet. New agents start in Demo. Switch one to Live from its settings." |
| **The cards stand side by side as far as they fit.** | Two beside each other on a screen of medium width, and one under another on a narrow one (FR-UI-1). |

## Recent decisions

The recent decisions of the mode are a list of the latest cycles that a candle close started in that mode, the latest first, 10 at most (`RecentCycle.Shown`). Each is a link to the timeline of its cycle. `IRecordedCycles` reads them:

```csharp
Task<IReadOnlyList<RecentCycle>> LatestOfUserAsync(Guid userId, TradingMode mode, CancellationToken cancellationToken);

public sealed record RecentCycle(Guid AgentId, CycleListing Cycle, CycleReason? Reason = null);

public sealed record CycleReason(PlanAction? Action, string? Rationale, Role? Failed, NoEntryReason? NoEntry);
```

| Rule | Detail |
|---|---|
| **A decision is how a cycle ended.** | Its outcome, as a label in the words of the list of the cycles of an agent: `CyclePages.Describe`. What each role answered is on the timeline. See "The outcome of a cycle" in [team.md](team.md). |
| **It says when, whose, and on which timeframe.** | The close of the candle, as short as the timeframe lets it be told apart, `PageTimes.Short`: the time of day for 15m and 1H, the day with the time of day for 4H, and the day alone for 1D. Then the name of the agent, and the timeframe as a label. The time is in the time zone of the page, and says no distance from UTC itself: the strip of a wide screen says it, with the time that its prices were read at. See "Short times" in [times.md](times.md). |
| **It says why, in a line.** | `DashboardPages.Why`, from the `CycleReason` of the cycle. The rationale that the Strategist gave for its plan, in the Strategist's words, where the record has one. Otherwise the role that gave no valid answer: "The Strategist gave no valid answer." Otherwise why no entry was placed for a plan that the Risk Guard accepted, in the words of the timeline: `CyclePages.Explain`. A cycle that says none of these, as one whose calls are kept no longer (NFR-DAT-5), says its outcome alone. |
| **What a model wrote is text.** | The rationale is written into the page as text, as everything that a model answers is, and the page acts on nothing in it (NFR-SEC-4). |
| **A cycle is of the mode that its row says.** | The mode that its agent was in then (FR-BIN-11). |
| **A test cycle is not among them.** | Its user ran it to see what the team would decide, and it placed no orders (FR-CYC-12). It is on the list of the cycles of its agent. |
| **It is asked for by owner, across the agents of the user.** | With an index of the cycles of a user in a mode by their closes, which `AddDashboard` adds: no other index of the cycles starts with their owner. The calls of those cycles are read once for all of them, by owner as the cycles are. |
| **A mode in which no team has decided says so.** | "No decisions yet." |

## Alerts

The alerts of the mode are the critical events that the service told its user of in that mode, the latest first, 6 at most (`NotificationGlance.Alerts`), whether their user has read them or not. `INotifications.AlertsAsync` reads them. See "The interface" in [notifications.md](notifications.md).

| Rule | Detail |
|---|---|
| **An alert is a notification of a critical event.** | An agent that was halted or waits for its user, a key that is invalid, a model that is unavailable, an order or a protection that failed, a position that approaches liquidation, and an outage of the exchange: `NotificationTypes.IsCritical`, which also says what an email is sent for. A position that was opened or closed, an entry that was skipped, records that did not match Binance, roles that were reassigned, and an agent that resumed are told in the bar and on the page of the notifications, and are no alerts. |
| **One that was read is still an alert.** | The alerts are what happened, and reading one takes nothing off the list. The page marks nothing as read and has no form for it: what is new is read in the notifications of the bar, and on their page. |
| **It is of the mode that the notification says.** | The mode is stored with the notification when it is raised, and stays as it is. One about a Binance key for Live is an alert of Live, though it names no agent. |
| **What is about no mode is among the alerts of each mode.** | A key of an AI provider. Nothing of one mode is among those of the other (FR-BIN-11). |
| **An alert says what it is about, and what the notification says.** | In a few words, with the agent where it is about one that its user still has, "Swing: Agent halted" (`NotificationPages.Heading`), and under them the text of the notification. Before them a drawing in a colour says how it is to be taken, which the words say themselves (FR-THM-5): `Tones.Of`. |
| **One that is about an agent leads to the screen of that agent,** | while its user has the agent. The link says "Open", and names its agent to a screen reader, which reads a link without its row: "Open Swing" (NFR-USA-1). |
| **A mode without one says so.** | "No alerts. Halts, key problems, and retired models appear here." |

## The setup checklist

A first-time user sees a setup checklist: add keys, create a Demo agent, review its decisions, then consider Live (FR-UI-4). It is a panel of the dashboard, "Getting started", under the head of the page and above the figures. Beside its heading it says how many of its four steps are done, and each step, in the order of the requirement, says whether it is done and what there is to do for it. It is the same on the page of each mode: it is about its user, and not about a mode. `SetupProgress` works out where a user stands from what the page reads:

```csharp
public sealed record SetupProgress(bool AiKeyStored, bool DemoKeyStored, bool AgentCreated, AgentView? Decided, SetupMarks Marks)
{
    public static SetupProgress Of(
        StoredKeysState keys, IReadOnlyList<AgentView> agents,
        IReadOnlyList<RecentCycle> demoDecisions, IReadOnlyList<RecentCycle> liveDecisions, SetupMarks marks);

    public bool IsDone(SetupStep step);
    public bool CanMarkReviewed { get; }
    public bool CanMarkConsidered { get; }
    public bool Finished { get; }
}
```

| Step | Done when | While it is not done |
|---|---|---|
| Add keys | Its user has a key of at least one AI provider and a Binance key for Demo. | It says which of the two is missing, and leads to the API keys. |
| Create a Demo agent | Its user has an agent. Every agent is created in Demo (FR-AGT-7). | It leads to the form of a new agent. |
| Review its decisions | Its user said so, with the button "Mark as reviewed". | While no team of theirs has decided, it says so. Once one has, it names the agent, leads to the screen of that agent, where its decisions are, and has the button. |
| Consider Live | Its user said so, with the button "I have considered Live", or switched an agent to Live. | Before the review, it says that it comes after it. After the review, it says what Live is and what a switch takes (FR-AGT-7), leads to the agents and to the risk disclosure, and has the button. |

| Rule | Detail |
|---|---|
| **The first two steps say the account as it is now.** | They are read from the keys and the agents each time the page is written, `IStoredKeys.StateAsync` and `IStoredAgents.ListAsync`, and nothing is stored for them. A key that is deleted is a step that is open again, while the checklist is shown. A key counts while it is stored, whatever its last check found: a key that its provider refuses is told to its user by a notification. |
| **The Binance key is the one for Demo.** | It is what a Demo agent trades with, and a key for Live alone does not do the step. A key of one AI provider does: a user can give all four roles models of one provider (FR-AGT-5). |
| **The last two steps are what the user says.** | Nothing that is stored tells that someone read a decision, or weighed going to Live, and opening a page proves neither. So each has a form with a button, and no page marks anything by being opened. |
| **A mark is stored with the account, with when it was set.** | `users.decisions_reviewed_at` and `users.live_considered_at`, behind `ISetupMarks` of Accounts: see "The setup marks" in [accounts.md](accounts.md). The first time stands, and no mark is taken back. Both are in the export of the account. |
| **There is a decision to review once a team of the user has decided.** | A cycle that the close of a candle started, among the latest that the dashboard lists: one of Demo first, as the checklist leads there, and one of Live for a user who has none in Demo, so that whoever went straight to Live can finish the checklist. The page of either mode reads the latest cycles of the other for it. A cycle that its user ran as a test is no decision (FR-CYC-12). A decision alone does not do the step. |
| **Live is offered after the review.** | "Then consider Live": its button is on the page once the decisions are marked as reviewed. Staying in Demo is a choice too, and the step says so: the button says that Live was considered, and not that it was chosen. |
| **A switch of an agent to Live does the last step.** | Whoever switched an agent to Live has considered it. `AgentModes` stores the mark in the transaction of the switch, with `SetupMarking.RecordAsync`, beside the event of the audit trail: see "The switch to Live" in [agents.md](agents.md). An account that switched an agent to Live before there was a checklist is given the time of its first switch by the migration `AddSetupMarks`, from the audit trail. |
| **The checklist is shown until both marks are set, and then no more.** | Whoever reviewed decisions and considered Live is no first-time user. In the order of the checklist, all four steps are done by then. It does not come back when its user deletes a key or an agent later. For a user who has set both, the page reads the two marks, and nothing else for the checklist. |
| **The steps do not wait for one another,** | except Live for the review. A user who has no key yet creates an agent all the same: see [agents.md](agents.md). |
| **A form is on the page only while its step can be marked.** | `setup-reviewed` and `setup-considered`. One that is posted while it is not on the page is answered with "bad request", and marks nothing, as is one without the token of the page. Each leads back to the dashboard, at `/dashboard`, which is of the mode that was chosen last, by a request that changes nothing. They are the forms of `SetupChecklist.razor`, a part of the page, which answers them itself. |
| **Whether a step is done is said as a word** (FR-THM-5). | "Done" or "Not done yet", ahead of what the step says. A step has no colour and no mark of its own for it. The word, and how many steps are done, are told to the script of what moves as what they say now, and each step is an item of its list by its key: see "How a page says what may move" in [motion.md](motion.md). |
| **It changes as the page does.** | The page asks for itself again when an agent or a cycle of its user changes, so an agent that is created and a team that decides show with no reload. A key says nothing to a page that follows: the step of the keys is as of when the page was written, which is when its user comes back from the keys. See [live-updates.md](live-updates.md). |
| **It is on the dashboard alone.** | The start page, which a user arrives at after signing in, leads to the dashboard: see "The start page" in [layout.md](layout.md). |

## The page

A signed-in user opens the dashboard at `/dashboard`, which the bar at the top of every page leads to, and the navigation at the foot of a narrow screen: it opens in the mode that they last chose on the device, and in Live until they choose. See "One mode for each page". A visitor is sent to sign in.

| Rule | Detail |
|---|---|
| **It is rendered on the server for each request.** | As every page is. Its forms are posted with the token of the page: see [security.md](security.md). |
| **Everything is asked for by owner.** | Agents and Notifications take the request, and the Decision Engine, which may not use Accounts, is handed the user who is signed in. Nothing of another user is on the page: see [ownership.md](ownership.md). |
| **It follows what changes** (FR-NTF-2). | When an agent of its user, what one holds, the equity of one, a cycle, or a notification changes, the page asks for itself again: the subjects `Agent`, `Holdings`, `Equity`, `Cycle`, and `Notification`. So the states, the positions, the figures, the decisions, and the alerts are those of now, without a manual refresh. |
| **It has the prices of what its user holds followed.** | The feed of the page follows the price of each symbol that an agent of its user holds a position in, while the page is open, so that the watch has them. The first time that such a price is read, the page asks for itself again, and is written with it. So a dashboard that was written with "Not known at the moment" shows its figures within a second or two. See "The feed of a page" in [live-updates.md](live-updates.md). |
| **Its figures follow a price that moves, at most every two seconds.** | A price that is read again and differs from the one that the page was valued at has the page ask for itself again: no sooner than two seconds after it last did for a price, `LiveFeed.ValuesAtMostEvery`. So what the agents are worth is of now within two seconds (FR-NTF-2), and the page is not written for every tick of a price. A price that is read again and is the same asks for nothing. |
| **What changes is marked for what moves.** | The equity on a card says its value to the script of what moves, and flashes once in the colour of a rise or of a fall when the page is written with another (FR-ANI-2). A card, a decision, or an alert that entered its list is highlighted once (FR-ANI-3). The total equity, the profit and loss of the day, and the equity of each card count from their old value to their new one, and the label of a state that changed pops. Nothing of it moves for a device that asks for reduced motion, nor for an account that reduced it. See [motion.md](motion.md). |
| **It can be paused** (NFR-USA-1). | The button of the strip pauses the pages of this device, and has them follow again: see "The strip" in [layout.md](layout.md). A paused dashboard makes no connection and is as it was written, so it has no price followed: an open position whose price nobody follows says "Not known at the moment". See "Pausing" in [live-updates.md](live-updates.md). |
| **It has no field to type in.** | It has links, and the two forms of the setup checklist, each with a button alone. |
| **The downloads of the trades and the decisions are among the preferences** (FR-RPT-4). | The dashboard does not lead to them. The profile, `/account`, has the links to the CSV files of every agent of the user beside the export of the account: see [export.md](export.md). |
| **Its texts are in one place.** | `DashboardPages` (NFR-USA-4), and `SetupPages` for the setup checklist: see [texts.md](texts.md). How a figure is written is `Amounts`, for every screen. |
| **On a narrow screen the four figures stand two by two,** | the decisions are above the alerts, and the cards are one under another (FR-UI-1). The look is in `app.css`: a page carries no style of its own. |

## Testing

| Test class | What it holds |
|---|---|
| `DashboardPageTests` | The page of each mode: the choice of the mode and what it marks, the four figures with what stands under each, the cards with every part and the trend in words, the decisions, and the alerts. That an address of a mode which there is not has no page. That the page without a mode in its address is of Live until its user chooses, and then of the mode that was chosen last, on that device alone, and what the cookie says. That a page which asks for itself again chooses nothing, and that a cookie which says no mode is taken for none. That Demo and Live are never added up, also for an agent that was switched. That what is not known is said so and is never a number. That two assets are not added up. That nothing of another user is on it, and that reading it writes nothing. That the alerts are the latest six critical events of a mode, read or not, and that the page has no form for them. What the figure of the running agents says while the global halt is on. The link in the bar, and a visitor. The marks for what moves: the value of an equity, the key of a card, and the state of an agent by its name. |
| `AgentEquityTests` | The equity of each agent of a user: the capital alone, what was lost and the day that it was lost in, a position with a price and without one, the mark price of Futures, the mode of the agent, by owner, and that nothing is written. |
| `EquityTotalsTests` | What equities add up to, with no database: each mode and each asset on its own, a total that is not known, and the time of the oldest price. |
| `OpenPositionTests`, `CycleRecordTests` | The symbols that the agents of a user hold, and the latest cycles of a user in a mode. |
| `LiveFeedTests`, `LivePageTests` | That the prices of what a user holds are followed for the page, and when the page asks for itself again. That the dashboard carries one part for its connection, and no field. |
| `NotificationTests` | That a notification is stored with its mode, and what the migration made of those from before. |
| `SetupChecklistPageTests` | The setup checklist on the page: the four steps in their order with none done, each step as it is done, the two forms and what they store, that the checklist is gone for good once both are marked, a form that is not on the page, that nothing of another user counts, and a switch to Live. |
| `SetupProgressTests` | Where a user stands, with no database: what does each step, which decisions there are to review, when each button is offered, when the checklist is finished, and what each step says. |
| `SetupMarkTests` | The marks of Accounts: by owner, that the first time stands, a request that is not signed in, a mark in a transaction, and what the migration made of an account that switched an agent to Live before. |
| `CsvExportTests` | That the profile leads to the downloads of the trades and the decisions: see [export.md](export.md). |

No test of these drives a browser. `AccessibilityBrowserTests` does, when a run is told to, and opens the dashboard of a first-time user and of a user with agents: see [accessibility.md](accessibility.md). By hand:

1. `docker compose up -d`, and run the application.
2. Sign in, and open `/dashboard`: "Getting started", with none of the 4 steps done, and under it the four figures of Live, with an equity of `$0.00`, and a sentence that there are no Live agents yet. Create two agents, and choose "Demo" beside the heading: the address is `/dashboard?mode=demo`, the second step is done, each agent has a card with its badge and an equity that is its capital, and nothing of Live is on the page.
3. Choose "Dashboard" in the bar: the address is `/dashboard`, and the page is of Demo, which was chosen last. Choose "Live", and "Dashboard" in the bar again: the page is of Live. Choose "Experience" in the bar: the screen is of Live as well, and what is chosen with its segment is what the dashboard opens in.
4. Change a row at the database, such as `UPDATE agents SET state = 'Paused' WHERE id = '...'`: the card says the state within two seconds, with no reload.
5. Press the button of the strip that pauses the pages, change a row again, and wait: the page stays as it was. Press it again: the page follows.
6. Set both marks, `UPDATE users SET decisions_reviewed_at = now(), live_considered_at = now() WHERE email = '...'`, and load the page again: the checklist is gone.

## Not built yet

- A list of the open positions of a mode on the dashboard, with the price that each was entered at, its stop-loss and its take-profit, and the price that it is valued at. The page says how many positions are open and what they were entered for, and each card says what its agent holds and what that would make. The rest is on the screen of the agent: see [agent-screen.md](agent-screen.md).
- Saying when the prices that the figures are valued at were read, and which symbol has no price where a figure is not known. The page says "Not known at the moment". The time that the strip says is that of the reference prices of the markets, which are another reading: see [markets.md](markets.md).
- Why an agent is halted or waits for its user, on its card. The card says the state, and the screen of the agent says why.
- Figures that are written over the connection of the page. The page asks for itself again when a price moves, at most every two seconds, and is written whole.
- A colour for "Today" where the agents of a mode are in more than one asset. Each of its figures has its sign, and the figure as a whole has the colour of neither a rise nor a fall.
- What changes a figure and is said by no table that a page follows: a fee that is valued later, funding that is stored, and the UTC day that begins. The page shows it the next time that it is written.
- The dashboard as the page that a user lands on after signing in. A user arrives at the start page, `/`, which leads to the dashboard: see "The start page" in [layout.md](layout.md).
- The mode that was chosen last, stored with the account. It is kept on the device, so another device of the same user opens the dashboard and the experience screen in Live until a mode is chosen there.
- A banner of its own for an outage of Binance. The users whose agents run where Binance is out are told with a notification, which the dashboard shows among its alerts (NFR-REL-4): see "A Binance outage" in [reliability.md](reliability.md).
