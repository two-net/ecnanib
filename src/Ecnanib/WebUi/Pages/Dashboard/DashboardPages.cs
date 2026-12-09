using System.Globalization;
using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.Notifications;
using Ecnanib.Shared;
using Ecnanib.WebUi.Animation;
using Ecnanib.WebUi.Pages.Agents;

namespace Ecnanib.WebUi.Pages.Dashboard;

/// <summary>
/// The texts of the dashboard, in one place (NFR-USA-4): what it says, how it writes an amount,
/// and the ids of its parts, which are there once for each mode (FR-RPT-1). A table of another
/// page names its column of agents and its column of markets with the headings here. See
/// docs/dashboard.md.
/// </summary>
public static class DashboardPages
{
    /// <summary>What the page says under its heading: that nothing of one mode is with anything of the other (FR-BIN-11).</summary>
    public static string Sub => "Demo and Live results are kept apart and never combined.";

    /// <summary>The name of the choice between the two modes, as a screen reader says it.</summary>
    public static string ModeChoice => "Mode";

    /// <summary>
    /// The name of the choice of a mode in the address of the page: <c>?mode=demo</c> and
    /// <c>?mode=live</c>. Without it the page is of the mode that its device last chose: see
    /// <see cref="DeviceMode"/>.
    /// </summary>
    public const string ModeKey = "mode";

    /// <summary>What that choice says for Demo.</summary>
    public const string DemoWord = "demo";

    /// <summary>What that choice says for Live.</summary>
    public const string LiveWord = "live";

    /// <summary>A mode as an address says it.</summary>
    public static string WordOf(TradingMode mode) => mode == TradingMode.Live ? LiveWord : DemoWord;

    /// <summary>The mode that a word says, in its one spelling, or null for anything else.</summary>
    public static TradingMode? ModeOfWord(string? word) => word switch
    {
        DemoWord => TradingMode.Demo,
        LiveWord => TradingMode.Live,
        _ => null,
    };

    /// <summary>The address of the dashboard of a mode, which says the mode.</summary>
    public static string PathOf(TradingMode mode) => $"{WebUiModule.DashboardPath}?{ModeKey}={WordOf(mode)}";

    /// <summary>
    /// Whether an address makes a choice of a mode at all. One that makes none is of the mode
    /// that its device last chose.
    /// </summary>
    public static bool SaysMode(IQueryCollection query)
    {
        ArgumentNullException.ThrowIfNull(query);

        return query.ContainsKey(ModeKey);
    }

    /// <summary>
    /// The mode that an address says: Demo for <c>?mode=demo</c>, Live for <c>?mode=live</c>,
    /// and null for an address that says none, and for a choice that there is not, which has no
    /// page.
    /// </summary>
    public static TradingMode? ModeOf(IQueryCollection query)
    {
        ArgumentNullException.ThrowIfNull(query);

        var said = query[ModeKey];

        return said.Count == 1 ? ModeOfWord(said[0]) : null;
    }

    /// <summary>The name of the figure of the equity of all agents of a mode.</summary>
    public static string EquityStat => "Equity";

    /// <summary>The name of the figure of what they made in the UTC day.</summary>
    public static string TodayStat => "Today";

    /// <summary>The name of the figure of how many of them hold a position.</summary>
    public static string PositionsStat => "Open positions";

    /// <summary>The name of the figure of how many of them run.</summary>
    public static string RunningStat => "Running agents";

    /// <summary>How many agents a mode has, under their equity: <c>4 Demo agents</c>.</summary>
    public static string AgentsOf(int agents, TradingMode mode) =>
        $"{agents.ToString(CultureInfo.InvariantCulture)} {AgentPages.NameOf(mode)} agent{(agents == 1 ? string.Empty : "s")}";

    /// <summary>What the agents made today as a share of what they were worth as the UTC day began, with its arrow.</summary>
    public static string SinceDayBegan(decimal percent) => $"{Amounts.Arrow(percent)}{Amounts.Percent(percent)} since the UTC day began";

    /// <summary>What the open positions were entered for, together, under how many there are.</summary>
    public static string PositionValue(string amount) => $"{amount} position value";

    /// <summary>What the page says under that figure while no agent holds a position.</summary>
    public static string NoneOpen => "None open";

    /// <summary>How many of the agents of a mode run: <c>3 of 4</c>.</summary>
    public static string RunningOf(int running, int agents) =>
        $"{running.ToString(CultureInfo.InvariantCulture)} of {agents.ToString(CultureInfo.InvariantCulture)}";

    /// <summary>What the page says under that figure while every agent runs.</summary>
    public static string AllRunning => "All running";

    /// <summary>What it says while some do not.</summary>
    public static string SomeNotRunning => "Some are not running";

    /// <summary>What it says while the global halt is on (FR-OPS-3).</summary>
    public static string HaltOn => "Global halt is on";

    /// <summary>What an agent made of its capital, on its card, with its arrow: <c>▼ −$263.96 (−5.3%) since start</c>.</summary>
    public static string SinceStart(decimal made, decimal percent, string asset) =>
        $"{Amounts.Arrow(made)}{Amounts.SignedMoney(made, asset)} ({Amounts.Percent(percent, 1)}) since start";

    /// <summary>What a card says of an agent that runs and holds nothing.</summary>
    public static string NoOpenPosition => "No open position";

    /// <summary>
    /// What a card says of the position of its agent: its side, its quantity in the asset that
    /// was bought or sold, and what it would make now, when the price is known:
    /// <c>Long 0.513 ETH, +$5.67</c>.
    /// </summary>
    public static string Holding(OpenPosition position, decimal? unrealized)
    {
        ArgumentNullException.ThrowIfNull(position);

        var held = $"{(position.Side == PositionSide.Long ? "Long" : "Short")} {AgentPages.Number(position.Quantity)} {BaseOf(position.Symbol, position.QuoteAsset)}";

        return unrealized is { } made ? $"{held}, {Amounts.SignedMoney(made, position.QuoteAsset)}" : held;
    }

    /// <summary>The asset that a symbol trades, which is the symbol without the asset that it is priced in: <c>ETH</c> of <c>ETHUSDT</c>.</summary>
    public static string BaseOf(string symbol, string quoteAsset) =>
        symbol.EndsWith(quoteAsset, StringComparison.Ordinal) && symbol.Length > quoteAsset.Length ? symbol[..^quoteAsset.Length] : symbol;

    /// <summary>What the page says in place of the cards while its user has no agent in a mode, before the link that creates one.</summary>
    public static string NoAgentsYet(TradingMode mode) => $"No {AgentPages.NameOf(mode)} agents yet.";

    /// <summary>The link that creates an agent, after that sentence, for Demo.</summary>
    public static string CreateOne => "Create one";

    /// <summary>What ends the sentence that the link is the last words of.</summary>
    public static string Stop => ".";

    /// <summary>What stands between two figures that are in different assets, which are never added (FR-RPT-1).</summary>
    public static string Between => " · ";

    /// <summary>A figure with the asset that it is in, where the figures of a mode are in several: <c>$300.00 USDC</c>.</summary>
    public static string InAsset(string figure, string asset) =>
        figure.EndsWith(asset, StringComparison.Ordinal) ? figure : $"{figure} {asset}";

    /// <summary>The asset that a mode without an agent says its figures in: there is nothing, and nothing is zero.</summary>
    public static string AssetOfNothing => "USDT";

    /// <summary>What follows that sentence for Live: how an agent comes to be in Live (FR-AGT-7).</summary>
    public static string LiveStartsInDemo => "New agents start in Demo. Switch one to Live from its settings.";

    /// <summary>
    /// Why a cycle ended as it did, in a line, beside how it ended: what the Strategist gave as
    /// its reason, or which role gave no valid answer, or why no entry was placed. Nothing for a
    /// cycle that says none of these, as one whose calls are kept no longer.
    /// </summary>
    public static string? Why(CycleReason? reason) => reason switch
    {
        null => null,
        { Rationale: { Length: > 0 } rationale } => rationale,
        { Failed: { } role } => NoAnswerFrom(role),
        { NoEntry: { } none } => CyclePages.Explain(none),
        _ => null,
    };

    /// <summary>What the line says of a cycle that ended without a decision because a role gave no valid answer.</summary>
    public static string NoAnswerFrom(Role role) => $"The {AgentPages.Describe(role).Name} gave no valid answer.";

    /// <summary>What the page says in place of the recent decisions while there are none.</summary>
    public static string NoDecisionsYet => "No decisions yet.";

    /// <summary>What the page says in place of the alerts while there are none.</summary>
    public static string NoAlertsYet => "No alerts. Halts, key problems, and retired models appear here.";

    /// <summary>The link of an alert to the screen of the agent that it is about.</summary>
    public static string Open => "Open";

    /// <summary>That link for a screen reader, which reads it without its alert.</summary>
    public static string OpenAgent(string agentName) => $"Open {agentName}";

    /// <summary>What the small line on a card shows, in words.</summary>
    public static string TrendOf(string agentName) => $"Equity trend of {agentName}";

    /// <summary>The name that the stylesheet knows how a decision ended by, for its label, or none for a cycle that held.</summary>
    public static string? ChipClassOf(CycleOutcome outcome) => outcome switch
    {
        CycleOutcome.Approved or CycleOutcome.Reduced => "chip acc",
        CycleOutcome.Unreviewed => "chip good",
        CycleOutcome.Hold => "chip",
        _ => "chip warn",
    };

    /// <summary>The name of the dashboard, in its heading and in the bar at the top.</summary>
    public static string Title => "Dashboard";

    /// <summary>What the dashboard is.</summary>
    public static string Explained =>
        "All of your agents at a glance: what they are worth, what they made today, what they hold, how each of them is doing, " +
        "what their teams decided last, and what the service has to tell you.";

    /// <summary>That Demo and Live are never added up (FR-BIN-11).</summary>
    public static string Apart => "Demo and Live are shown apart, each under its own heading, and are never added up.";

    /// <summary>What the figures of the dashboard are, and what they are not.</summary>
    public static string FiguresExplained =>
        "The equity of an agent is the capital that you allocated to it, plus its net profit or loss to date, after fees and " +
        "funding, with what its open position would make at the latest price. Profit and loss today is the equity now, less " +
        "the equity as the UTC day began. Amounts are written to 2 decimal places, and amounts in different assets are never " +
        "added up.";

    /// <summary>The name of the total equity of a mode.</summary>
    public static string TotalEquity => "Total equity";

    /// <summary>The name of what the agents of a mode made in the UTC day.</summary>
    public static string MadeToday => "Profit and loss today";

    /// <summary>What is written in place of a figure that is not known: never a number.</summary>
    public static string NotKnown => "Not known at the moment";

    /// <summary>What stands before the badge of the mode of a section.</summary>
    public static string BadgeLabel => "Mode:";

    /// <summary>The heading of the open positions of a mode.</summary>
    public static string PositionsHeading => "Open positions";

    /// <summary>
    /// The heading of a column that names an agent, in a table of any page: the positions and
    /// the decisions here, and the usage by day on the page of the AI usage.
    /// </summary>
    public static string AgentHeading => "Agent";

    /// <summary>The heading of the symbol of a position.</summary>
    public static string SymbolHeading => "Symbol";

    /// <summary>
    /// The heading of a column that names a market, in a table of any page: of a position here,
    /// and of a slice of the strength scores on an experience screen.
    /// </summary>
    public static string MarketHeading => "Market";

    /// <summary>The heading of the side of a position: long or short.</summary>
    public static string SideHeading => "Side";

    /// <summary>The heading of the quantity of a position.</summary>
    public static string QuantityHeading => "Quantity";

    /// <summary>The heading of the price that a position was entered at.</summary>
    public static string EntryPriceHeading => "Entry price";

    /// <summary>The heading of the stop-loss that rests for a position.</summary>
    public static string StopLossHeading => "Stop-loss";

    /// <summary>The heading of the take-profit that rests for a position.</summary>
    public static string TakeProfitHeading => "Take-profit";

    /// <summary>The heading of what a position would make at the price that it is valued at.</summary>
    public static string WouldMakeHeading => "Would make now";

    /// <summary>The heading of when a position was opened.</summary>
    public static string OpenSinceHeading => "Open since";

    /// <summary>The heading of the agents of a mode, each with its card.</summary>
    public static string AgentsHeading => "Agents";

    /// <summary>The heading of the recent decisions of a mode.</summary>
    public static string DecisionsHeading => "Recent decisions";

    /// <summary>The heading of the close of the candle that started a cycle, which leads to the cycle.</summary>
    public static string CandleCloseHeading => "Candle close";

    /// <summary>The heading of how a cycle ended.</summary>
    public static string OutcomeHeading => "Outcome";

    /// <summary>The heading of the alerts of a mode.</summary>
    public static string AlertsHeading => "Alerts";

    /// <summary>The heading of the alerts that are about no mode.</summary>
    public static string AccountAlertsHeading => "Alerts about your account";

    /// <summary>What the alerts that are about no mode are.</summary>
    public static string AccountAlertsExplained =>
        "What the service has told you that is about neither Demo nor Live, such as a key of an AI provider, and that you have " +
        "not read, latest first.";

    /// <summary>What is written where no stop-loss or no take-profit rests on the exchange for a position: the price alone protects nothing.</summary>
    public static string NoneRests => "None rests";

    /// <summary>The name of the state of an agent, on its card.</summary>
    public static string StateLabel => "State";

    /// <summary>The name of the equity of an agent, on its card.</summary>
    public static string EquityLabel => "Equity";

    /// <summary>The name of what an agent made in the UTC day, on its card.</summary>
    public static string TodayLabel => "Today";

    /// <summary>The name of what an agent holds, on its card.</summary>
    public static string PositionLabel => "Position";

    /// <summary>What a card says of an agent that holds no position.</summary>
    public static string HoldsNothing => "Holds no position";

    /// <summary>The text of the link that leads from the dashboard to the agents.</summary>
    public static string AgentsLink => "Your agents";

    /// <summary>The heading of the column that says the price that a position is valued at.</summary>
    public static string PriceHeading => "Valued at";

    /// <summary>Which price a position is valued at, and what "would make now" leaves out, under the table of the positions.</summary>
    public static string PricesExplained =>
        "A position on Futures is valued at its mark price, and one on Spot at the price that its symbol last traded at. What " +
        "it would make is before fees and funding.";

    /// <summary>The modes of the dashboard, in the order of its sections: Live first, where real money is at stake.</summary>
    public static IReadOnlyList<TradingMode> Modes { get; } = [TradingMode.Live, TradingMode.Demo];

    /// <summary>The heading of the section of a mode.</summary>
    public static string Heading(TradingMode mode) => $"Your agents in {AgentPages.NameOf(mode)}";

    /// <summary>What a mode is, under the heading of its section.</summary>
    public static string ModeExplained(TradingMode mode) => mode == TradingMode.Live
        ? "In Live your agents trade in your real Binance account, with real money."
        : "In Demo your agents trade in Binance's test environment, and no money is at stake.";

    /// <summary>What the section of a mode says when its user has no agent in it.</summary>
    public static string NoAgents(TradingMode mode) => $"You have no agent in {AgentPages.NameOf(mode)}.";

    /// <summary>What the section of a mode says when none of its agents holds a position.</summary>
    public static string NoPositions(TradingMode mode) => $"No agent in {AgentPages.NameOf(mode)} holds a position.";

    /// <summary>What the cell of a decision says of an agent that was deleted since: a cell never says nothing (NFR-USA-1).</summary>
    public static string DeletedAgent => "Deleted agent";

    /// <summary>What the section of a mode says when no cycle was recorded in it.</summary>
    public static string NoDecisions(TradingMode mode) => $"No team has decided anything in {AgentPages.NameOf(mode)} yet.";

    /// <summary>What the section of a mode says when its user has read everything that is about it.</summary>
    public static string NoAlerts(TradingMode mode) => $"Nothing about {AgentPages.NameOf(mode)} waits to be read.";

    /// <summary>What the recent decisions of a mode are.</summary>
    public static string DecisionsExplained(TradingMode mode) =>
        $"The latest cycles that a candle close started in {AgentPages.NameOf(mode)}, latest first, each with how it ended. " +
        "A test cycle is not among them: it is on the page of the cycles of its agent.";

    /// <summary>What the alerts of a mode are, and how many of them the page lists.</summary>
    public static string AlertsExplained(TradingMode mode, UnreadOfMode unread)
    {
        ArgumentNullException.ThrowIfNull(unread);

        return $"What the service has told you about {AgentPages.NameOf(mode)} and you have not read, latest first. {Listed(unread)}".TrimEnd();
    }

    /// <summary>How many of the notifications that its user has not read a list holds, where it does not hold them all.</summary>
    public static string Listed(UnreadOfMode unread)
    {
        ArgumentNullException.ThrowIfNull(unread);

        return unread.Total > unread.Latest.Count ? $"The latest {Count(unread.Latest.Count)} of {Count(unread.Total)}." : string.Empty;
    }

    /// <summary>The name of the table of the open positions of a mode, which is read out and not shown.</summary>
    public static string PositionsCaption(TradingMode mode) => $"The open positions of your agents in {AgentPages.NameOf(mode)}";

    /// <summary>The name of the table of the recent decisions of a mode.</summary>
    public static string DecisionsCaption(TradingMode mode) => $"The recent decisions of your agents in {AgentPages.NameOf(mode)}";

    /// <summary>
    /// The id of a part of the section of a mode: the section is on the page once for each
    /// mode, and an id is on a page once.
    /// </summary>
    public static string Id(TradingMode mode, string part) => $"dashboard-{mode.ToString().ToLowerInvariant()}-{part}";

    /// <summary>How many agents a total counts, and what was allocated to them.</summary>
    public static string Counted(EquityTotal total)
    {
        ArgumentNullException.ThrowIfNull(total);

        var agents = total.Agents == 1 ? "1 agent" : $"{Count(total.Agents)} agents";

        return $"Of {agents}, with {Amount(total.Capital, total.Asset)} of allocated capital.";
    }

    /// <summary>
    /// What the figures of a total are valued at, or why they are not known. A figure that is
    /// not known is never written as a number: what would be missing of it is what an open
    /// position is worth.
    /// </summary>
    /// <param name="total">The total.</param>
    /// <param name="equities">The equities that it adds up.</param>
    public static string Valued(EquityTotal total, IEnumerable<AgentEquity> equities, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(total);
        ArgumentNullException.ThrowIfNull(equities);

        if (total.Equity is not null)
        {
            return total.PricedAt is { } pricedAt
                ? $"Open positions are valued at prices as of {times.AtSecond(pricedAt)}."
                : "No agent holds a position, so no price is in these figures.";
        }

        // The symbols whose price is not known, each once, in the order of their names.
        var unpriced = equities
            .Where(equity => equity.Position is not null && equity.Price is null)
            .Select(equity => equity.Position!.Symbol)
            .Distinct(StringComparer.Ordinal)
            .Order(StringComparer.Ordinal)
            .ToList();

        return unpriced.Count > 0
            ? $"An open position cannot be valued right now: the price of {string.Join(", ", unpriced)} is not known at the moment. " +
              "The page asks for it, and shows the figures once it is read."
            : "A part of what an agent made is not known yet: an order that closed a part of a position says no price that it " +
              "was executed at so far. The figures are shown once it does.";
    }

    /// <summary>An amount of an asset, to 2 decimal places: <c>1012.4 USDT</c>.</summary>
    public static string Amount(decimal amount, string asset) => AmountFigure(amount, asset).Text;

    /// <summary>That amount as a figure that counts when it changes (FR-ANI-2): the number, and the asset after it.</summary>
    public static PageFigure AmountFigure(decimal amount, string asset) =>
        PageFigure.Of(Rounded(amount).ToString("0.##", CultureInfo.InvariantCulture), after: $" {asset}");

    /// <summary>
    /// A profit or a loss in an asset, to 2 decimal places, with its sign, so that it is told
    /// apart without its colour (FR-THM-5): <c>+12.4 USDT</c>, <c>-5.99 USDT</c>, <c>0 USDT</c>.
    /// </summary>
    public static string Signed(decimal amount, string asset) => SignedFigure(amount, asset).Text;

    /// <summary>That profit or loss as a figure that counts when it changes (FR-ANI-2): the number with its sign, and the asset after it.</summary>
    public static PageFigure SignedFigure(decimal amount, string asset) =>
        PageFigure.Of(Rounded(amount).ToString("+0.##;-0.##;0", CultureInfo.InvariantCulture), after: $" {asset}");

    /// <summary>An amount that may not be known: the amount, or that it is not known, and never nothing.</summary>
    public static string AmountOrNot(decimal? amount, string asset) => AmountFigureOrNot(amount, asset)?.Text ?? NotKnown;

    /// <summary>That amount as a figure, or null when it is not known: the page then says <see cref="NotKnown"/>.</summary>
    public static PageFigure? AmountFigureOrNot(decimal? amount, string asset) => amount is { } known ? AmountFigure(known, asset) : null;

    /// <summary>A profit or a loss that may not be known.</summary>
    public static string SignedOrNot(decimal? amount, string asset) => SignedFigureOrNot(amount, asset)?.Text ?? NotKnown;

    /// <summary>That profit or loss as a figure, or null when it is not known.</summary>
    public static PageFigure? SignedFigureOrNot(decimal? amount, string asset) => amount is { } known ? SignedFigure(known, asset) : null;

    /// <summary>The market, the symbol, and the timeframe of an agent, as its card says them.</summary>
    public static string Trades(Market market, Timeframe timeframe) => $"on {AgentPages.NameOf(market)}, {timeframe.Code()}";

    /// <summary>The state of an agent, with since when, as its card says it.</summary>
    public static string StateOf(AgentState state, DateTimeOffset since, PageTimes times) => $"{AgentPages.Describe(state)}, since {times.At(since)}";

    /// <summary>
    /// Whether the card of an agent says why the agent is in its state: an agent that is halted,
    /// or that waits for its user, which is what its user has to know of at a glance.
    /// </summary>
    public static bool SaysWhy(AgentState state) => state is AgentState.Halted or AgentState.AttentionRequired;

    /// <summary>What an agent holds, as its card says it: <c>Holds 0.01 in BTCUSDT, long</c>.</summary>
    public static string Holds(OpenPosition position)
    {
        ArgumentNullException.ThrowIfNull(position);

        return $"Holds {AgentPages.Number(position.Quantity)} in {position.Symbol}, {Side(position).ToLowerInvariant()}";
    }

    /// <summary>The side of a position, as a word.</summary>
    public static string Side(OpenPosition position)
    {
        ArgumentNullException.ThrowIfNull(position);

        return position.Side == PositionSide.Long ? "Long" : "Short";
    }

    /// <summary>The price of an order that protects a position, or that none rests for it.</summary>
    public static string Rests(decimal? price) => price is { } resting ? AgentPages.Number(resting) : NoneRests;

    /// <summary>What an open position would make at the price that it is valued at, before fees and funding, or that this is not known.</summary>
    public static string WouldMake(AgentEquity equity)
    {
        ArgumentNullException.ThrowIfNull(equity);

        return SignedOrNot(equity.Unrealized, equity.Asset);
    }

    /// <summary>That as a figure, or null when it is not known.</summary>
    public static PageFigure? WouldMakeFigure(AgentEquity equity)
    {
        ArgumentNullException.ThrowIfNull(equity);

        return SignedFigureOrNot(equity.Unrealized, equity.Asset);
    }

    /// <summary>The price that an open position is valued at, with when it was read, or that it is not known.</summary>
    public static string PriceOf(AgentEquity equity, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(equity);

        return PriceFigure(equity, times)?.Text ?? NotKnown;
    }

    /// <summary>That price as a figure, with when it was read after it, or null when it is not known.</summary>
    public static PageFigure? PriceFigure(AgentEquity equity, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(equity);

        return equity.Price is { } price
            ? PageFigure.Of(AgentPages.Number(price.Price), after: $", as of {times.AtSecond(price.ReadAt)}")
            : null;
    }

    /// <summary>The text of the link from an alert to the page of the state of the agent that it is about.</summary>
    public static string StateLink(string agentName) => $"State of {agentName}";

    private static decimal Rounded(decimal amount) => Math.Round(amount, 2, MidpointRounding.AwayFromZero);

    private static string Count(int count) => count.ToString(CultureInfo.InvariantCulture);
}
