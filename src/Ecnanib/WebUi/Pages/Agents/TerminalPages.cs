using System.Globalization;
using Ecnanib.Agents;
using Ecnanib.DecisionEngine;
using Ecnanib.Shared;

namespace Ecnanib.WebUi.Pages.Agents;

/// <summary>The parts of the records of an agent that its screen shows one at a time.</summary>
public enum AgentTab
{
    /// <summary>The latest decisions of its team.</summary>
    Decisions,

    /// <summary>The orders that rest on the exchange.</summary>
    OpenOrders,

    /// <summary>Every order that it sent.</summary>
    OrderHistory,

    /// <summary>Its closed trades.</summary>
    Trades,

    /// <summary>Its figures and its equity after each trade.</summary>
    Performance,

    /// <summary>The prompts of its roles.</summary>
    Prompts,

    /// <summary>The lessons of its closed positions.</summary>
    Lessons,

    /// <summary>The changes of its state.</summary>
    Changes,
}

/// <summary>
/// The texts of the screen of an agent that are new with its terminal, in one place
/// (NFR-USA-4): the bar of its pair, its chart, the order book, the trades of the market, what
/// stands beside its records, and the parts of those records. What the screen had before is
/// said by <see cref="AgentStatePages"/>, <see cref="AgentReportPages"/>, <see cref="CyclePages"/>
/// and <see cref="DeskPages"/>. See docs/agent-screen.md.
/// </summary>
public static class TerminalPages
{
    /// <summary>The link above the name of the agent, which leads back to the list.</summary>
    public static string Agents => "Agents";

    /// <summary>
    /// What stands under the name of an agent: its state with since when, and why it is in it:
    /// <c>Halted, since 24 November 2026, 09:00 UTC. The agent's loss in the UTC day reached…</c>
    /// </summary>
    public static string StateSince(string state, string since, string why) => $"{state}, {since}. {why}";

    /// <summary>
    /// What a state means, as it is said after why the agent is in it (NFR-USA-2). Where both
    /// begin with the same sentence, as "You paused the agent." does, it is said once: the
    /// meaning then goes on from its second sentence.
    /// </summary>
    /// <param name="why">Why the agent is in the state.</param>
    /// <param name="means">What the state means.</param>
    public static string MeaningAfter(string why, string means)
    {
        ArgumentNullException.ThrowIfNull(why);
        ArgumentNullException.ThrowIfNull(means);

        var end = means.IndexOf(". ", StringComparison.Ordinal);

        return end > 0 && why.StartsWith(means[..(end + 1)], StringComparison.Ordinal) ? means[(end + 2)..] : means;
    }

    /// <summary>The controls of the head.</summary>
    public static string RunTestCycle => "Run a test cycle";

    public static string Stop => "Stop";

    public static string Edit => "Edit";

    /// <summary>What the notice says after a test cycle was recorded.</summary>
    public static string TestRecorded => "Test cycle recorded";

    /// <summary>What it says under that.</summary>
    public static string TestRecordedSays => "It placed no orders. It is the first of the decisions below.";

    /// <summary>The link to the notifications, under the newest of what was not read about the agent: how many more there are.</summary>
    /// <param name="more">How many more were read from the store.</param>
    /// <param name="orMore">
    /// Whether there may be more still: the store hands over the newest of them, up to a number,
    /// and a count that reached it says "or more" and never a number that is too small.
    /// </param>
    public static string MoreTold(int more, bool orMore = false) => (more, orMore) switch
    {
        (1, false) => "1 more that you have not read, in your notifications",
        (_, false) => $"{more.ToString(CultureInfo.InvariantCulture)} more that you have not read, in your notifications",
        _ => $"{more.ToString(CultureInfo.InvariantCulture)} or more that you have not read, in your notifications",
    };

    /// <summary>The heading of what the service has to tell about the agent, for a screen reader.</summary>
    public static string ToldHeading => "Not read yet";

    // The bar of the pair.

    /// <summary>The name of the bar, for a screen reader.</summary>
    public static string PairLabel(string symbol) => $"The market of {symbol}";

    /// <summary>How far the price moved in a day: <c>▲ +812.40 (+1.24%) in 24h</c>.</summary>
    public static string Moved(decimal change, decimal percent, int places) =>
        $"{Amounts.Arrow(change)}{Amounts.Signed(change, places)} ({Amounts.Percent(percent)}) in 24h";

    public static string High => "24h high";

    public static string Low => "24h low";

    /// <summary>The name of a volume of a day, with the asset that it is in.</summary>
    public static string Volume(string asset) => $"24h volume ({asset})";

    public static string MarkPrice => "Mark price";

    public static string IndexPrice => "Index price";

    public static string Funding => "Funding / next at";

    /// <summary>A funding rate with when it is next paid: <c>0.0100% / 16:00</c>.</summary>
    public static string FundingOf(string rate, string at) => $"{rate} / {at}";

    /// <summary>What the bar says in place of a figure that is not known.</summary>
    public static string NotKnown => "Not known";

    /// <summary>What it says of where its figures are from, for an agent in a mode.</summary>
    public static string Source(Market market, TradingMode mode) =>
        $"Market data of Binance {AgentPages.NameOf(market)}, {AgentPages.NameOf(mode)}: the environment that this agent trades in.";

    // The chart.

    /// <summary>The heading of the chart: <c>1H candles</c>.</summary>
    public static string Candles(Timeframe timeframe) => $"{timeframe.Code()} candles";

    public static string UpCandle => "Up candle";

    public static string DownCandle => "Down candle";

    public static string Ema20 => "EMA 20";

    public static string Ema50 => "EMA 50";

    /// <summary>The four prices of the candle that is forming, each with its letter: <c>O 67,120.5</c>.</summary>
    public static string Open(string price) => $"O {price}";

    public static string HighOf(string price) => $"H {price}";

    public static string LowOf(string price) => $"L {price}";

    public static string Close(string price) => $"C {price}";

    /// <summary>What the chart shows, in words, for whoever does not see it.</summary>
    public static string ChartLabel(string symbol, Timeframe timeframe) =>
        $"Candle chart of {symbol}, {timeframe.Code()}, with its moving averages. The table under it has the same figures.";

    /// <summary>What opens the table of the chart.</summary>
    public static string ShowAsTable(int candles) => $"Show the last {candles.ToString(CultureInfo.InvariantCulture)} candles as a table";

    /// <summary>The name of that table.</summary>
    public static string CandleTable(string symbol, Timeframe timeframe) => $"The latest {timeframe.Code()} candles of {symbol}";

    public static string CandleHeading => "Candle";

    public static string OpenHeading => "Open";

    public static string HighHeading => "High";

    public static string LowHeading => "Low";

    public static string CloseHeading => "Close";

    public static string VolumeHeading(string asset) => $"Volume ({asset})";

    public static string RsiHeading => "RSI";

    /// <summary>What the panel says in place of the chart while Binance gave no candles.</summary>
    public static string NoCandles => "The candles are not known at the moment. They are read from Binance when the page is written.";

    /// <summary>The names that the script of the chart writes beside what it draws, by what each is for.</summary>
    public static IReadOnlyDictionary<string, string> ChartNames => new Dictionary<string, string>(StringComparer.Ordinal)
    {
        ["entry"] = "Entry",
        ["stop"] = "Stop",
        ["target"] = "Target",
        ["last"] = "Last",
        ["open"] = "Open",
        ["high"] = "High",
        ["low"] = "Low",
        ["close"] = "Close",
        ["volume"] = "Volume",
        ["ema20"] = "EMA 20",
        ["ema50"] = "EMA 50",
        ["forming"] = "Forming",
    };

    // The order book and the trades of the market.

    public static string OrderBook => "Order book";

    /// <summary>What the book says of how deep it is.</summary>
    public static string Levels(int levels) => $"Best {levels.ToString(CultureInfo.InvariantCulture)} levels each side";

    public static string PriceOf(string asset) => string.IsNullOrEmpty(asset) ? "Price" : $"Price ({asset})";

    public static string AmountOf(string asset) => $"Amount ({asset})";

    public static string TotalOf(string asset) => $"Total ({asset})";

    public static string Spread(string spread) => $"Spread {spread}";

    public static string Mark(string price) => $"Mark {price}";

    public static string Bids(int percent) => $"Bids {percent.ToString(CultureInfo.InvariantCulture)}%";

    public static string Asks(int percent) => $"{percent.ToString(CultureInfo.InvariantCulture)}% Asks";

    /// <summary>What the book says, in a sentence, for whoever does not see its rows.</summary>
    public static string BookSays(string bid, string ask, int bidPercent) =>
        $"Best bid {bid}, best ask {ask}. Bids are {bidPercent.ToString(CultureInfo.InvariantCulture)}% of the amount within the levels shown.";

    public static string NoBook => "The order book is not available at the moment.";

    public static string MarketTrades => "Market trades";

    public static string TimeHeading => "Time";

    /// <summary>What a row of the trades says in place of its time when it is a fill of the agent.</summary>
    public static string OwnFill => "Agent";

    /// <summary>The latest trade, in a sentence, for whoever does not see the rows.</summary>
    public static string TradeSays(bool buy, string price, string amount, string at) =>
        $"Latest trade: {(buy ? "a buy" : "a sell")} of {amount} at {price}, {at}.";

    public static string NoTrades => "The trades of the market are not available at the moment.";

    // Beside the records.

    public static string Position => "Position";

    public static string Long => "▲ Long";

    public static string Short => "▼ Short";

    /// <summary>What an open position would make now, in R, under the amount: <c>▲ +0.35R unrealized, after entry fee</c>.</summary>
    public static string Unrealized(decimal? inR, bool funding) =>
        $"{(inR is { } r ? $"{Amounts.Arrow(r)}{Amounts.InR(r)} unrealized" : "Unrealized")}, after entry fee{(funding ? " and funding" : string.Empty)}";

    public static string PriceNotKnown => "The price is not known at the moment.";

    public static string Size => "Size";

    public static string Entry => "Entry";

    public static string StopLoss => "Stop-loss";

    public static string TakeProfit => "Take-profit";

    /// <summary>What a stop-loss says after the team moved it.</summary>
    public static string Moved(string price) => $"{price} (moved)";

    public static string NoneRests => "None rests";

    public static string Leverage => "Leverage";

    public static string Isolated(string leverage) => $"{leverage}, isolated";

    public static string Margin => "Margin";

    public static string Liquidation => "Liquidation";

    public static string Value => "Value";

    /// <summary>How the protection of a position rests on the exchange.</summary>
    public static string Protection(Market market) => market == Market.Futures
        ? "Stop and target rest on the exchange as reduce-only orders, triggered on the mark price."
        : "Stop and target rest on the exchange as a pair: when one fills, the other is cancelled.";

    public static string NoPosition => "No open position. The team reviews at each candle close.";

    public static string Figures => "Figures";

    public static string Equity => "Equity";

    public static string SinceStart => "Since start";

    public static string ClosedTrades => "Closed trades";

    public static string WinRate => "Win rate";

    public static string AverageResult => "Average result";

    public static string FeesPaid => "Fees paid";

    public static string FundingPaid => "Funding paid";

    /// <summary>The names of the two figures of the AI usage, which are of the last 90 days.</summary>
    public static string AiCalls => "AI calls, 90 days";

    public static string Tokens => "Tokens, 90 days";

    /// <summary>What a figure says that needs a closed trade, while there is none.</summary>
    public static string NotApplicable => "n/a";

    public static string Limits => "Limits";

    public static string DailyLoss => "Daily loss";

    public static string Drawdown => "Drawdown";

    /// <summary>How much of a limit is used: <c>0.4% of 3.0%</c>.</summary>
    public static string Used(decimal used, decimal limit) => $"{Amounts.Share(Math.Max(0m, used))} of {Amounts.Share(limit)}";

    /// <summary>What the limits say under the two bars.</summary>
    public static string LimitsNote(AgentRisk risk, Market market)
    {
        ArgumentNullException.ThrowIfNull(risk);

        var leverage = market == Market.Futures ? $", and leverage is capped at {Amounts.Times(risk.LeverageCap)}" : string.Empty;

        return $"Risk per trade is {Amounts.Share(risk.RiskPerTradePercent)} of equity{leverage}. Fixed rules enforce these. No model can change them.";
    }

    // The parts of the records.

    /// <summary>The name of the choice between the parts, for a screen reader.</summary>
    public static string Records => "Records of the agent";

    /// <summary>The name of a part, as its tab says it.</summary>
    public static string NameOf(AgentTab tab, int openOrders = 0) => tab switch
    {
        AgentTab.Decisions => "Decisions",
        AgentTab.OpenOrders => $"Open orders ({openOrders.ToString(CultureInfo.InvariantCulture)})",
        AgentTab.OrderHistory => "Order history",
        AgentTab.Trades => "Trades",
        AgentTab.Performance => "Performance",
        AgentTab.Prompts => "Prompts",
        AgentTab.Lessons => "Lessons",
        _ => "State changes",
    };

    /// <summary>The name of the choice of a part in the address of the screen.</summary>
    public const string TabKey = "tab";

    /// <summary>The name of the choice of a role, for the prompts, in the address.</summary>
    public const string RoleKey = "role";

    private static readonly (AgentTab Tab, string Word)[] Tabs =
    [
        (AgentTab.Decisions, "decisions"),
        (AgentTab.OpenOrders, "orders"),
        (AgentTab.OrderHistory, "order-history"),
        (AgentTab.Trades, "trades"),
        (AgentTab.Performance, "performance"),
        (AgentTab.Prompts, "prompts"),
        (AgentTab.Lessons, "lessons"),
        (AgentTab.Changes, "changes"),
    ];

    /// <summary>The parts, in the order of their tabs.</summary>
    public static IReadOnlyList<AgentTab> AllTabs { get; } = [.. Tabs.Select(tab => tab.Tab)];

    /// <summary>The word of a part in an address.</summary>
    public static string WordOf(AgentTab tab) => Tabs.Single(known => known.Tab == tab).Word;

    /// <summary>The address of the screen of an agent at a part: the decisions are where it opens.</summary>
    public static string PathOf(Guid agentId, AgentTab tab) =>
        tab == AgentTab.Decisions ? WebUiModule.AgentStatePath(agentId) : $"{WebUiModule.AgentStatePath(agentId)}?{TabKey}={WordOf(tab)}";

    /// <summary>The part that an address asks for, or null for one that names a part which there is not.</summary>
    public static AgentTab? TabOf(IQueryCollection query)
    {
        ArgumentNullException.ThrowIfNull(query);

        var said = query[TabKey];

        return said.Count switch
        {
            0 => AgentTab.Decisions,
            1 when Tabs.FirstOrDefault(known => known.Word == said[0]) is { Word: not null } known && known.Tab != AgentTab.Decisions => known.Tab,
            _ => null,
        };
    }

    // The decisions.

    public static string NoDecisions => "No decisions yet. The first one arrives when the next candle closes.";

    /// <summary>What marks a decision of a test cycle.</summary>
    public static string Test => "Test";

    /// <summary>How many rules of the Risk Guard held, beside a decision: <c>9 of 9 rules</c>.</summary>
    public static string RulesHeld(int held, int rules) =>
        $"{held.ToString(CultureInfo.InvariantCulture)} of {rules.ToString(CultureInfo.InvariantCulture)} rules";

    public static string RiskGuard => "Risk Guard";

    public static string Orders => "Orders";

    /// <summary>The link of a decision to the timeline of its cycle.</summary>
    public static string WholeTimeline => "The whole timeline of this cycle";

    /// <summary>What a decision says of how old it was when its order was placed.</summary>
    public static string EveryCycle => "Every cycle";

    public static string RiskChecks => "Risk checks";

    // The orders.

    public static string NoOpenOrders => "No open orders. The stop-loss and take-profit appear here while a position is open.";

    public static string NoOrderHistory => "No orders yet. Every order the agent sends is listed here with its client order ID.";

    public static string OpenOrdersCaption => "The orders of the agent that rest on the exchange";

    public static string OrderHistoryCaption => "The orders of the agent that are over, newest first";

    public static string Placed => "Placed";

    public static string OrderId => "Order ID";

    public static string Type => "Type";

    public static string Side => "Side";

    public static string TriggerPrice => "Trigger price";

    public static string Price => "Price";

    public static string Amount => "Amount";

    public static string ReduceOnly => "Reduce-only";

    public static string Distance => "Distance";

    public static string Status => "Status";

    public static string Yes => "Yes";

    public static string No => "No";

    public static string Buy => "▲ Buy";

    public static string Sell => "▼ Sell";

    public static string AtMarket => "Market";

    /// <summary>How far the price of an order is from what the symbol last traded at: <c>−1.24% from last</c>.</summary>
    public static string FromLast(decimal percent) => $"{Amounts.Percent(percent)} from last";

    /// <summary>What the open orders say under their table.</summary>
    public static string OpenOrdersNote(Market market) =>
        (market == Market.Futures
            ? "Both orders rest on the exchange as reduce-only orders and trigger on the mark price."
            : "The two orders rest on the exchange as a pair: when one fills, the other is cancelled.")
        + " They stay in place while the agent is paused.";

    public static string OlderOrders => "Older orders";

    public static string NewerOrders => "Newer orders";

    public static string OrderPages => "Pages of the order history";

    // The trades and the performance.

    public static string NoClosedTrades => "No closed trades yet.";

    public static string NetResult => "Net result";

    public static string CandlesHeld => "Candles held";

    /// <summary>What the performance says above its chart.</summary>
    public static string EquityAfterTrades(TradingMode mode, string asset) =>
        $"Agent equity after each closed trade, in {AgentPages.NameOf(mode)}, in {asset}.";

    /// <summary>What the chart of the equity shows, in words.</summary>
    public static string EquityChartLabel => "The equity of the agent after each closed trade. The trades are listed under Trades.";

    /// <summary>The names that the script of that chart writes, by what each is for.</summary>
    public static IReadOnlyDictionary<string, string> EquityNames => new Dictionary<string, string>(StringComparer.Ordinal)
    {
        ["capital"] = "Allocated capital",
        ["trades"] = "Closed trades",
        ["start"] = "Start",
        ["after"] = "After trade {0}",
        ["now"] = "Now",
        ["nowOpen"] = "Now, with the open position",
        ["equity"] = "Equity",
        ["trade"] = "This trade",
        ["result"] = "Result",
        ["r"] = "In R",
    };

    // The prompts and the lessons.

    public static string RoleChoice => "Role";

    /// <summary>What the prompts say of how they are chosen.</summary>
    public static string ChosenFor(Market market, Timeframe timeframe) =>
        $"Chosen automatically for {AgentPages.NameOf(market)} and {timeframe.Code()}. Change either one and the prompt set changes.";

    public static string RoleInstructions => "Role instructions";

    public static string MarketModule => "Market module";

    public static string TimeframeModule => "Timeframe module";

    public static string ProfileModule => "Profile module";

    public static string LessonPrompt => "Lesson prompt";

    public static string LessonsExplained =>
        "After each closed position the Risk Manager writes one lesson. Up to five are added to later prompts.";

    public static string ResetLessons => "Reset lessons";

    public static string NoLessons => "No lessons yet.";

    public static string AllLessons => "All lessons, with their filters";
}
