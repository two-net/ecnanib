using System.Globalization;
using Ecnanib.Shared;
using Ecnanib.WebUi.Pages.Agents;
using Microsoft.AspNetCore.WebUtilities;

namespace Ecnanib.WebUi.Pages.Markets;

/// <summary>What the list of the markets is sorted by.</summary>
public enum MarketSort
{
    /// <summary>The name of the pair.</summary>
    Pair,

    /// <summary>What it last traded at.</summary>
    Price,

    /// <summary>How far it moved in a day.</summary>
    Change,

    /// <summary>What was traded of it in a day.</summary>
    Volume,
}

/// <summary>What a page of the markets shows, as its address says it.</summary>
/// <param name="Market">The market.</param>
/// <param name="Sort">What the pairs are sorted by.</param>
/// <param name="Ascending">Whether the smallest comes first.</param>
/// <param name="Query">What the names of the pairs are searched for, or nothing.</param>
public sealed record MarketsView(Market Market, MarketSort Sort, bool Ascending, string Query)
{
    /// <summary>What the page shows when its address says nothing: the Spot market, the most traded pair first.</summary>
    public static MarketsView Usual { get; } = new(Market.Spot, MarketSort.Volume, Ascending: false, Query: string.Empty);

    /// <summary>The view that a press on the heading of a column leads to: the other way round for the column that sorts now, and otherwise that column the usual way round.</summary>
    public MarketsView SortedBy(MarketSort sort) =>
        this with { Sort = sort, Ascending = sort == Sort ? !Ascending : sort == MarketSort.Pair };
}

/// <summary>A pair of a market, as the list of the markets names it.</summary>
/// <param name="Symbol">Its symbol.</param>
/// <param name="Base">The asset that is bought and sold.</param>
/// <param name="Quote">The asset that it is priced in, or nothing where that is not known.</param>
/// <param name="Agents">The agents of the user who reads the list that trade it on this market.</param>
public sealed record MarketPair(string Symbol, string Base, string Quote, MarketAgent[] Agents);

/// <summary>An agent, as a row of the markets leads to it.</summary>
public sealed record MarketAgent(Guid Id, string Name);

/// <summary>
/// The texts of the list of the markets, in one place (NFR-USA-4), and how its address says
/// what it shows. See docs/markets.md.
/// </summary>
public static class MarketsPages
{
    /// <summary>The title of the page, and its heading.</summary>
    public static string Title => "Markets";

    /// <summary>What the page is for.</summary>
    public static string Sub =>
        "Every pair an agent can trade, on Spot and on USDT-margined perpetual futures. Start an agent from any row.";

    /// <summary>The name of the choice between the markets, as a screen reader says it.</summary>
    public static string MarketChoice => "Market";

    /// <summary>The name of the field that searches the pairs, and what it says while it is empty.</summary>
    public static string SearchPair => "Search pair";

    /// <summary>The button that sends the search on a browser whose scripts have not run.</summary>
    public static string Search => "Search";

    /// <summary>The name of the table, for a screen reader.</summary>
    public static string Caption(Market market) => $"The pairs of the {AgentPages.NameOf(market)} market";

    /// <summary>The headings of the columns.</summary>
    public static string PairHeading => "Pair";

    public static string PriceHeading => "Last price";

    public static string ChangeHeading => "24h change";

    public static string HighHeading => "24h high";

    public static string LowHeading => "24h low";

    /// <summary>The heading of the volume, with the asset that it is in where every pair is priced in the same.</summary>
    public static string VolumeHeading(string? quote) => string.IsNullOrEmpty(quote) ? "24h volume" : $"24h volume ({quote})";

    public static string FundingHeading => "Funding rate";

    public static string TrendHeading => "Trend";

    public static string AgentsHeading => "Agents";

    /// <summary>The heading of the last column, which a screen reader reads and the eye does not need.</summary>
    public static string ActionsHeading => "Start an agent";

    /// <summary>What the heading of a sorted column says of its order, for the eye: an arrow.</summary>
    public static string SortMark(bool ascending) => ascending ? "▲" : "▼";

    /// <summary>What stands between the two assets of a pair.</summary>
    public static string Slash => "/";

    /// <summary>What a pair is on a market, under its name.</summary>
    public static string KindOf(Market market) => market == Market.Futures ? "Perpetual" : "Spot";

    /// <summary>What the small line of a pair shows, in words: which way its price went.</summary>
    public static string TrendOf(string symbol, bool rises) => $"Recent trend of {symbol}: {(rises ? "up" : "down")}";

    /// <summary>What a cell says of a figure that is not known.</summary>
    public static string NotKnown => "Not known";

    /// <summary>What the cell of the agents says for a pair that none of the user's agents trades.</summary>
    public static string NoAgents => "None";

    /// <summary>The link of a row that starts an agent on its pair.</summary>
    public static string NewAgent => "New agent";

    /// <summary>That link for a screen reader, which reads it without its row.</summary>
    public static string NewAgentOn(string symbol) => $"New agent on {symbol}";

    /// <summary>What the table says in place of its rows when no pair matches the search.</summary>
    public static string NoMatch => "No pair matches that search.";

    /// <summary>What it says when the market has no pair that an agent may trade.</summary>
    public static string NoPairs(Market market) => $"No pair of the {AgentPages.NameOf(market)} market can be traded by an agent at the moment.";

    /// <summary>What the page says under the table: where its figures are from, and of which environment.</summary>
    public static string Source =>
        "Prices, volumes, and funding rates are Binance’s public market data for its Live environment, read once for each " +
        "pair and shared by every page. The screen of an agent shows the environment that the agent trades in.";

    /// <summary>What follows that while the figures come in: when the newest was read.</summary>
    public static string AsOf(string at) => $"As of {at}.";

    /// <summary>What follows it while nothing has come from Binance for a while.</summary>
    public static string LastKnownAt(string at) => $"Nothing has come from Binance since {at}.";

    /// <summary>What follows it while no figure is known.</summary>
    public static string NothingKnown => "No figure is known at the moment.";

    /// <summary>The name of the choice of a market in the address of the page.</summary>
    public const string MarketKey = "market";

    /// <summary>The name of what the pairs are sorted by, in the address.</summary>
    public const string SortKey = "sort";

    /// <summary>The name of which way round they are sorted, in the address.</summary>
    public const string DirectionKey = "dir";

    /// <summary>The name of what the pairs are searched for, in the address and in the form.</summary>
    public const string QueryKey = "q";

    /// <summary>The longest search that the page takes: no symbol is longer.</summary>
    public const int LongestQuery = 20;

    private const string Futures = "futures";
    private const string Ascending = "asc";
    private const string Descending = "desc";

    private static readonly (MarketSort Sort, string Word)[] Sorts =
    [
        (MarketSort.Pair, "pair"),
        (MarketSort.Price, "price"),
        (MarketSort.Change, "change"),
        (MarketSort.Volume, "volume"),
    ];

    /// <summary>The address of a view, which says only what is not the usual.</summary>
    public static string PathOf(MarketsView view) => QueryHelpers.AddQueryString(WebUiModule.MarketsPath, QueryOf(view));

    /// <summary>What the address of a view says, by the names of <see cref="MarketKey"/> and the others: only what is not the usual.</summary>
    public static IReadOnlyDictionary<string, string?> QueryOf(MarketsView view)
    {
        ArgumentNullException.ThrowIfNull(view);

        var says = new Dictionary<string, string?>(StringComparer.Ordinal);

        if (view.Market == Market.Futures)
        {
            says[MarketKey] = Futures;
        }

        if (view.Sort != MarketsView.Usual.Sort || view.Ascending != MarketsView.Usual.Ascending)
        {
            says[SortKey] = Sorts.Single(sort => sort.Sort == view.Sort).Word;
            says[DirectionKey] = view.Ascending ? Ascending : Descending;
        }

        if (view.Query.Length > 0)
        {
            says[QueryKey] = view.Query;
        }

        return says;
    }

    /// <summary>
    /// The view that an address asks for, or null for an address that names a market, an order,
    /// or a direction that there is not, which has no page. A search is taken as it is typed:
    /// its letters and digits, in capitals, as a symbol is written.
    /// </summary>
    public static MarketsView? Of(IQueryCollection query)
    {
        ArgumentNullException.ThrowIfNull(query);

        if (query.Keys.Any(key => key is not (MarketKey or SortKey or DirectionKey or QueryKey)) || query.Any(said => said.Value.Count != 1))
        {
            return null;
        }

        var market = Market.Spot;

        if (query.TryGetValue(MarketKey, out var named))
        {
            if (named[0] != Futures)
            {
                return null;
            }

            market = Market.Futures;
        }

        var sort = MarketsView.Usual.Sort;
        var ascending = MarketsView.Usual.Ascending;

        if (query.ContainsKey(SortKey) || query.ContainsKey(DirectionKey))
        {
            // Both or neither: an order is said with its direction.
            if (!query.TryGetValue(SortKey, out var by) || !query.TryGetValue(DirectionKey, out var way)
                || Sorts.All(known => known.Word != by[0]) || way[0] is not (Ascending or Descending))
            {
                return null;
            }

            sort = Sorts.Single(known => known.Word == by[0]).Sort;
            ascending = way[0] == Ascending;
        }

        return new MarketsView(market, sort, ascending, Searched(query.TryGetValue(QueryKey, out var typed) ? typed[0] : null));
    }

    /// <summary>What a search looks for, of what was typed: its letters and digits, in capitals, and no more of them than a symbol has.</summary>
    public static string Searched(string? typed)
    {
        var kept = new string([.. (typed ?? string.Empty).Where(char.IsAsciiLetterOrDigit).Take(LongestQuery)]);

        return kept.ToUpper(CultureInfo.InvariantCulture);
    }

    /// <summary>The address that starts an agent on a pair of a market.</summary>
    public static string NewAgentPath(Market market, string symbol) =>
        QueryHelpers.AddQueryString(
            WebUiModule.NewAgentPath,
            new Dictionary<string, string?>(StringComparer.Ordinal) { [AgentPages.MarketKey] = market.ToString(), [AgentPages.SymbolKey] = symbol });

    // The assets that a pair is priced in, the longest first, for a pair whose listing is not known.
    private static readonly string[] Quotes = ["FDUSD", "USDT", "USDC", "BUSD", "TUSD", "BTC", "ETH", "BNB", "EUR", "TRY"];

    /// <summary>
    /// A pair by its symbol alone, where the exchange has not said what it is of: the symbol
    /// without the asset that it ends with, when that is one that pairs are priced in.
    /// </summary>
    public static (string Base, string Quote) Split(string symbol)
    {
        ArgumentNullException.ThrowIfNull(symbol);

        var quote = Quotes.FirstOrDefault(known => symbol.Length > known.Length && symbol.EndsWith(known, StringComparison.Ordinal));

        return quote is null ? (symbol, string.Empty) : (symbol[..^quote.Length], quote);
    }
}
