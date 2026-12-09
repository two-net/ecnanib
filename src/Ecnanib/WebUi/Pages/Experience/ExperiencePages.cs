using System.Globalization;
using Ecnanib.Agents;
using Ecnanib.Catalog;
using Ecnanib.Experience;
using Ecnanib.Shared;
using Ecnanib.WebUi.Pages.Agents;
using Microsoft.Extensions.Primitives;

namespace Ecnanib.WebUi.Pages.Experience;

/// <summary>What the experience screen shows, as its address says it.</summary>
/// <param name="Role">The role whose strength it shows, and whose track records.</param>
/// <param name="Scope">Whose samples it shows: the user's own, or those of the platform.</param>
/// <param name="Mode">
/// The mode. A screen is of one, and never of both (FR-EXP-9, FR-BIN-11). It is the one that the
/// address says, and for an address that says none the one that the user of the device last
/// chose: see <see cref="SaysMode"/>.
/// </param>
/// <param name="Market">The market, or null for every market together.</param>
/// <param name="Timeframe">The timeframe, or null for every timeframe together.</param>
/// <param name="Period">How far back a trade counts for the track records under the strength.</param>
/// <param name="Agent">The agent whose recommended team it shows, or null while none is chosen.</param>
public sealed record ExperienceView(
    Role Role, StrengthScope Scope, TradingMode Mode, Market? Market, Timeframe? Timeframe, TrackPeriod Period, Guid? Agent)
{
    /// <summary>
    /// What the screen shows when its address says nothing: the Strategist, by the user's own
    /// samples, on every market and every timeframe, of all time, with no agent chosen. Its mode
    /// is the one that the user of the device last chose, which whoever reads an address is
    /// told: here it is the mode of a device that has chosen none, and the view does not say it.
    /// </summary>
    public static ExperienceView Usual { get; } =
        new(Role.Strategist, StrengthScope.Own, DeviceMode.Usual, Market: null, Timeframe: null, TrackPeriod.AllTime, Agent: null);

    /// <summary>
    /// Whether the address of the view says its mode. A view whose address said none is of the
    /// mode that was chosen last on the device, and its links say none either: so the screen
    /// follows that choice until a mode is asked for. A view that was asked for in a mode keeps
    /// it in every link, so the screen stays in the mode that its user is looking at.
    /// </summary>
    public bool SaysMode { get; init; }

    /// <summary>The view in a mode, which its address then says: what a choice of the mode leads to.</summary>
    public ExperienceView In(TradingMode mode) => this with { Mode = mode, SaysMode = true };

    /// <summary>Which trades the track records of the view count, and which slices its strength scores are of.</summary>
    public TrackRecordFilter Filter => new(Role, Market, Timeframe, Mode, Period);
}

/// <summary>
/// The texts of the experience screens, in one place (NFR-USA-4): the statements that every one
/// of them makes (FR-EXP-11), how a track record is written (FR-EXP-2), how its filter is named
/// in an address and read from one, which mode a screen shows and why (FR-EXP-9), and how a
/// strength score is worked out and written, with its formula (FR-EXP-3, FR-EXP-4). They hold
/// what the address of the experience screen says, <see cref="ExperienceView"/>, and what that
/// screen says of the recommended team of an agent and of applying it (FR-TEAM-4). The page of a
/// model writes its tables with these texts too, and what the screen says of the platform alone
/// is in <see cref="BoardPages"/>. See docs/experience.md.
/// </summary>
public static class ExperiencePages
{
    /// <summary>The name of the experience screen, in its heading and in the bar at the top.</summary>
    public static string Title => "Experience";

    /// <summary>
    /// The heading of the page of a model's experience record, by the name of the model. The
    /// catalog links each model to that page with the same words, so that the link says where
    /// it leads.
    /// </summary>
    public static string TitleOf(string modelName) => $"Experience of {modelName}";

    /// <summary>What the experience screen is for, in a sentence under its heading.</summary>
    public static string Sub =>
        "How each model has performed in each role. Strength is the role’s measure, damped toward zero when the sample is small.";

    /// <summary>What a track record is measured in, which every screen of track records says.</summary>
    public static string InRExplained =>
        "Every figure is in R: the amount that was risked on a trade, which is the distance from its entry to its stop-loss, times its quantity. "
        + "A trade that made twice what it risked is +2 R, and one that was stopped out lost about 1 R.";

    /// <summary>What the experience screen says under its track records: what a track record is, and what it is measured in.</summary>
    public static string Explained =>
        "This is how your agents' trades came out for each AI provider and each model. " + InRExplained;

    /// <summary>That past results do not predict future results (FR-EXP-11).</summary>
    public static string PastResults => "Past results do not predict future results.";

    /// <summary>That Demo results differ from Live (FR-EXP-11).</summary>
    public static string DemoDiffers =>
        "Demo results differ from Live results. Demo is Binance's test environment, with no real funds: an order is not filled there as it is on the real exchange.";

    /// <summary>That Demo and Live are never added up (FR-EXP-9, FR-BIN-11).</summary>
    public static string NeverAddedUp => "Results in Demo and results in Live are never added up.";

    /// <summary>What is written in place of a measure that a record cannot say.</summary>
    public static string NotAvailable => "Not available";

    /// <summary>What is written for the profit factor of a record that has no losing trade: there is nothing to divide by.</summary>
    public static string NoLosingTrade => "No losing trade";

    /// <summary>What is written in the notes of a record that has none.</summary>
    public static string NoNote => "None";

    /// <summary>The mark of a record that counts fewer trades than the minimum sample (FR-EXP-11).</summary>
    public static string SmallSample => "Small sample.";

    /// <summary>What a record follows, which says why a trade can leave it.</summary>
    public static string FollowsPositions =>
        "A track record is worked out from the positions that are stored. When you delete an agent, its positions are deleted with it, and its trades leave the record.";

    /// <summary>The name of the form of the filter of a track record, as a screen reader says it.</summary>
    public static string FilterHeading => "Which trades are counted";

    /// <summary>The name of the choice of a role, in the filter.</summary>
    public static string RoleLabel => "Role";

    /// <summary>The choice of the filter that names no role, and the role of a record that is of any of them.</summary>
    public static string AnyRole => "Any role";

    /// <summary>The name of the choice of a market, in the filter.</summary>
    public static string MarketLabel => "Market";

    /// <summary>The choice of the filter that names no market.</summary>
    public static string AnyMarket => "Any market";

    /// <summary>The name of the choice of a timeframe, in the filter.</summary>
    public static string TimeframeLabel => "Timeframe";

    /// <summary>The choice of the filter that names no timeframe.</summary>
    public static string AnyTimeframe => "Any timeframe";

    /// <summary>The name of the choice of a mode, in the filter.</summary>
    public static string ModeLabel => "Mode";

    /// <summary>
    /// The choice of the filter that names no mode: the screen then shows Live where it has
    /// enough closed trades, and otherwise Demo (FR-EXP-9).
    /// </summary>
    public static string LiveWhereEnough => "Live where there is enough, otherwise Demo";

    /// <summary>The name of the choice of a period, in the filter.</summary>
    public static string PeriodLabel => "Period";

    /// <summary>
    /// The button that sends the filter, for a browser whose scripts have not run: the page
    /// then shows what was chosen. With scripts, a choice that changes sends it.
    /// </summary>
    public static string Show => "Show";

    /// <summary>The name of the choice of a filter in an address: the role.</summary>
    public const string RoleKey = "role";

    /// <summary>The name of the choice of a filter in an address: the market.</summary>
    public const string MarketKey = "market";

    /// <summary>The name of the choice of a filter in an address: the timeframe.</summary>
    public const string TimeframeKey = "tf";

    /// <summary>The name of the choice of a filter in an address: the mode.</summary>
    public const string ModeKey = "mode";

    /// <summary>The name of the choice of a filter in an address: the period.</summary>
    public const string PeriodKey = "period";

    /// <summary>The name of the choice of a scope in the address of the experience screen: whose samples it shows.</summary>
    public const string ScopeKey = "scope";

    /// <summary>The name of the choice of an agent in the address of the experience screen: the one whose recommended team it shows.</summary>
    public const string AgentKey = "agent";

    /// <summary>That small samples are unreliable, with the sample size that a record is marked below (FR-EXP-11).</summary>
    public static string SmallSamples(int minSamples) =>
        $"Small samples are unreliable. A record of fewer than {Count(minSamples)} closed trades is marked as a small sample: its figures can change a great deal with the next few trades.";

    /// <summary>A role as an address names it: <c>market-analyst</c>.</summary>
    public static string Token(Role role) => role switch
    {
        Role.MarketAnalyst => "market-analyst",
        Role.SentimentAnalyst => "sentiment-analyst",
        Role.Strategist => "strategist",
        Role.RiskManager => "risk-manager",
        _ => throw new ArgumentOutOfRangeException(nameof(role), role, "The role has no name in an address."),
    };

    /// <summary>A market as an address names it: <c>spot</c> or <c>futures</c>.</summary>
    public static string Token(Market market) => market switch
    {
        Market.Spot => "spot",
        Market.Futures => "futures",
        _ => throw new ArgumentOutOfRangeException(nameof(market), market, "The market has no name in an address."),
    };

    /// <summary>A mode as an address names it: <c>demo</c> or <c>live</c>.</summary>
    public static string Token(TradingMode mode) => mode switch
    {
        TradingMode.Demo => "demo",
        TradingMode.Live => "live",
        _ => throw new ArgumentOutOfRangeException(nameof(mode), mode, "The mode has no name in an address."),
    };

    /// <summary>A scope as an address names it: <c>you</c> or <c>platform</c>.</summary>
    public static string Token(StrengthScope scope) => scope switch
    {
        StrengthScope.Own => "you",
        StrengthScope.Platform => "platform",
        _ => throw new ArgumentOutOfRangeException(nameof(scope), scope, "The scope has no name in an address."),
    };

    /// <summary>An agent as an address names it: by its id, as every page writes one.</summary>
    public static string Token(Guid agentId) => agentId.ToString("D", CultureInfo.InvariantCulture);

    /// <summary>A period as an address names it: its days, and nothing for the one that has no start.</summary>
    public static string Token(TrackPeriod period) =>
        period.Days() is { } days ? days.ToString(CultureInfo.InvariantCulture) : string.Empty;

    /// <summary>A period as a choice names it.</summary>
    public static string Describe(TrackPeriod period) =>
        period.Days() is { } days ? $"Last {Count(days)} days" : "All time";

    /// <summary>A role as users read it.</summary>
    public static string NameOf(Role role) => AgentPages.Describe(role).Name;

    /// <summary>The role of a record of a model: the role, or that it is any of them.</summary>
    public static string NameOf(Role? role) => role is { } named ? NameOf(named) : AnyRole;

    /// <summary>
    /// The filter that an address names, or null when it names none: a choice that is none of
    /// the choices there are, or one that is made twice. A choice that is absent, or empty, is
    /// not made. So a page never shows something else than what its address asks for: it is
    /// not found instead.
    /// </summary>
    /// <param name="query">What the address says after its path.</param>
    public static TrackRecordFilter? FilterOf(IQueryCollection query)
    {
        ArgumentNullException.ThrowIfNull(query);

        // Each choice is matched as it is written: `live`, and neither `Live` nor `1`.
        return Chosen(query[RoleKey], Enum.GetValues<Role>(), Token, out var role)
            && Chosen(query[MarketKey], Enum.GetValues<Market>(), Token, out var market)
            && Chosen(query[TimeframeKey], Timeframes.All, Timeframes.Code, out var timeframe)
            && Chosen(query[ModeKey], Enum.GetValues<TradingMode>(), Token, out var mode)
            && Chosen(query[PeriodKey], TrackPeriods.All.Where(period => period != TrackPeriod.AllTime), Token, out var period)
                ? new TrackRecordFilter(role, market, timeframe, mode, period ?? TrackPeriod.AllTime)
                : null;
    }

    /// <summary>
    /// What the address of the experience screen asks for, or null for an address that names
    /// what there is not: a choice that is none of the choices there are, as they are written, an
    /// agent that is no id as a page writes one, or a choice that is made twice. A choice that
    /// is absent or empty is not made, and the screen shows the usual in its place: see
    /// <see cref="ExperienceView.Usual"/>. In place of a mode that is not said, it shows the one
    /// that the user of the device last chose. What the address names besides is not gone by.
    /// Whether the agent is one of the user's is for the page to ask.
    /// </summary>
    /// <param name="query">What the address says after its path.</param>
    /// <param name="chosenLast">The mode that the user of the device last chose: see <see cref="DeviceMode"/>.</param>
    public static ExperienceView? Of(IQueryCollection query, TradingMode chosenLast)
    {
        ArgumentNullException.ThrowIfNull(query);

        // Each choice is matched as it is written: `live`, and neither `Live` nor `1`.
        if (!(Chosen(query[RoleKey], Enum.GetValues<Role>(), Token, out var role)
            && Chosen(query[ScopeKey], Enum.GetValues<StrengthScope>(), Token, out var scope)
            && Chosen(query[ModeKey], Enum.GetValues<TradingMode>(), Token, out var mode)
            && Chosen(query[MarketKey], Enum.GetValues<Market>(), Token, out var market)
            && Chosen(query[TimeframeKey], Timeframes.All, Timeframes.Code, out var timeframe)
            && Chosen(query[PeriodKey], TrackPeriods.All.Where(period => period != TrackPeriod.AllTime), Token, out var period)))
        {
            return null;
        }

        var agent = query[AgentKey];
        Guid? agentId = null;

        // A choice that is made twice is none that there is.
        if (agent.Count > 1)
        {
            return null;
        }

        // A choice that is absent or empty is not made.
        if (agent is [{ Length: > 0 } named])
        {
            // As the page itself writes an id, and in no other form of one.
            if (!Guid.TryParseExact(named, "D", out var id) || Token(id) != named)
            {
                return null;
            }

            agentId = id;
        }

        var usual = ExperienceView.Usual;

        return new ExperienceView(
            role ?? usual.Role, scope ?? usual.Scope, mode ?? chosenLast, market, timeframe, period ?? usual.Period, agentId)
        {
            SaysMode = mode is not null,
        };
    }

    /// <summary>
    /// The address of a view of the experience screen, which says only what is not the usual, in
    /// the order of role, scope, mode, market, timeframe, agent, and period. It says the mode of
    /// a view that says its mode, whichever it is: see <see cref="ExperienceView.SaysMode"/>.
    /// </summary>
    public static string PathOf(ExperienceView view)
    {
        ArgumentNullException.ThrowIfNull(view);

        var made = ChoicesOf(view).Select(choice => $"{choice.Key}={Uri.EscapeDataString(choice.Value)}").ToList();

        return made.Count == 0 ? WebUiModule.ExperiencePath : $"{WebUiModule.ExperiencePath}?{string.Join('&', made)}";
    }

    /// <summary>
    /// The choices of a view that are not the usual, each by its name in the address and as the
    /// address writes it, without those that are named here. It is what <see cref="PathOf"/>
    /// says, and what a form of the screen carries along beside its own choices, so that a choice
    /// that is made in the form leaves the others as they are.
    /// </summary>
    /// <param name="view">The view.</param>
    /// <param name="without">The names of the choices that are left out: those of the form that asks.</param>
    public static IReadOnlyList<KeyValuePair<string, string>> ChoicesOf(ExperienceView view, params string[] without)
    {
        ArgumentNullException.ThrowIfNull(view);
        ArgumentNullException.ThrowIfNull(without);

        var usual = ExperienceView.Usual;

        var choices = new (string Key, string? Value)[]
        {
            (RoleKey, view.Role == usual.Role ? null : Token(view.Role)),
            (ScopeKey, view.Scope == usual.Scope ? null : Token(view.Scope)),
            (ModeKey, view.SaysMode ? Token(view.Mode) : null),
            (MarketKey, view.Market is { } market ? Token(market) : null),
            (TimeframeKey, view.Timeframe?.Code()),
            (AgentKey, view.Agent is { } agent ? Token(agent) : null),
            (PeriodKey, view.Period == usual.Period ? null : Token(view.Period)),
        };

        return
        [
            .. choices
                .Where(choice => choice.Value is not null && !without.Contains(choice.Key, StringComparer.Ordinal))
                .Select(choice => KeyValuePair.Create(choice.Key, choice.Value!)),
        ];
    }

    /// <summary>
    /// The path of the experience screen with a filter, which a link from another page keeps: the
    /// user's own scores, by the choices of the filter. A filter that names no role leads to the
    /// role that the screen starts from, and one that names no mode says none: the screen then
    /// shows the mode that the user of the device last chose.
    /// </summary>
    public static string Path(TrackRecordFilter filter)
    {
        ArgumentNullException.ThrowIfNull(filter);

        var usual = ExperienceView.Usual;

        return PathOf(usual with
        {
            Role = filter.Role ?? usual.Role,
            Mode = filter.Mode ?? usual.Mode,
            SaysMode = filter.Mode is not null,
            Market = filter.Market,
            Timeframe = filter.Timeframe,
            Period = filter.Period,
        });
    }

    /// <summary>
    /// The path of the page of a model's experience record with a filter. The page says every
    /// role, so the role of the filter is not in it.
    /// </summary>
    public static string ModelPath(Guid modelId, TrackRecordFilter filter)
    {
        ArgumentNullException.ThrowIfNull(filter);

        return WebUiModule.ModelExperiencePath(modelId) + QueryOf(filter);
    }

    /// <summary>
    /// Which mode a screen shows, and why (FR-EXP-9): the one that was asked for, or Live where
    /// it has enough closed trades, and otherwise Demo.
    /// </summary>
    public static string ModeExplained(TrackRecordScope scope)
    {
        ArgumentNullException.ThrowIfNull(scope);

        var enough = $"the {Count(scope.MinSamples)} that are enough to go by";

        return (scope.ModeChosen, scope.Mode) switch
        {
            (false, _) => $"These are your results in {AgentPages.NameOf(scope.Mode)}, which you chose.",
            (true, TradingMode.Live) =>
                $"These are your results in Live: with {Trades(scope.LiveTrades)}, Live has {enough}.",
            (true, _) =>
                $"These are your results in Demo: with {Trades(scope.LiveTrades)}, Live has fewer than {enough}.",
        };
    }

    /// <summary>The mode that a screen does not show, which it leads to.</summary>
    public static TradingMode OtherThan(TradingMode mode) => mode == TradingMode.Live ? TradingMode.Demo : TradingMode.Live;

    /// <summary>The link to the results of the mode that a screen does not show, with how many trades it would count.</summary>
    public static string OtherModeLink(TrackRecordScope scope)
    {
        ArgumentNullException.ThrowIfNull(scope);

        var other = OtherThan(scope.Mode);

        return $"Show your results in {AgentPages.NameOf(other)}, with {Trades(other == TradingMode.Live ? scope.LiveTrades : scope.DemoTrades)}";
    }

    /// <summary>Which trades a screen counts by when they were closed.</summary>
    public static string PeriodExplained(TrackRecordScope scope, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(scope);

        return PeriodExplained(scope.ClosedFrom, times);
    }

    /// <summary>Which trades a screen counts by when they were closed, from the moment that its period starts at.</summary>
    public static string PeriodExplained(DateTimeOffset? closedFrom, PageTimes times) => closedFrom is { } from
        ? $"Counted are the trades that were closed since {times.At(from)}."
        : "Counted are the trades of all time.";

    /// <summary>For whom a trade counts on the experience screen, which says why its rows do not add up.</summary>
    public static string CountsFor(Role? role) => role is { } chosen
        ? $"A trade counts for the model that held the role of {NameOf(chosen)} when its position was opened, and for the provider of that model."
        : "A trade counts once for every model of the team that decided it, and once for every provider of that team. "
            + "So the rows do not add up to the number of your trades, and a record says how the teams with a model did, and not what the model did alone.";

    /// <summary>For which trades a model has a record on its page.</summary>
    public static string CountsForModel =>
        "A trade counts for this model when the model held a role of the team as the position was opened. "
        + "A record says how the teams with the model did, and not what the model did alone.";

    /// <summary>
    /// Whose model the page of a model is of, before the identifier that its provider names it
    /// by: <c>A model of Claude, which names it</c>.
    /// </summary>
    public static string ModelOfProvider(string providerName) => $"A model of {providerName}, which names it";

    /// <summary>What the page of a model says of whether its provider still offers it, with that status as the catalog writes it.</summary>
    public static string StatusInCatalog(string status) => $"Status in the catalog: {status}";

    /// <summary>The text of the link that leads from the page of a model back to the catalog.</summary>
    public static string BackToCatalogLink => "Back to the model catalog";

    /// <summary>The text of the link that leads from the experience screen to the agents.</summary>
    public static string AgentsLink => "Your agents";

    /// <summary>The heading of the track records of the providers, on the experience screen, in either scope.</summary>
    public static string ByProviderHeading => "By provider";

    /// <summary>The heading of the track records of the models, on the experience screen, in either scope.</summary>
    public static string ByModelHeading => "By model";

    /// <summary>The heading of the track records of a model, on its page: one for each role that it held.</summary>
    public static string ByRoleHeading => "By role";

    /// <summary>The name of the table of the track records of the providers, which says the mode that they are of.</summary>
    public static string ProvidersCaption(TradingMode mode) => $"The track record of each provider in {AgentPages.NameOf(mode)}";

    /// <summary>The name of the table of the track records of the models.</summary>
    public static string ModelsCaption(TradingMode mode) => $"The track record of each model in {AgentPages.NameOf(mode)}";

    /// <summary>The name of the table of the track records of a model, on its page.</summary>
    public static string RolesCaption(TradingMode mode) =>
        $"The track record of the model in {AgentPages.NameOf(mode)}, by the role that it held";

    /// <summary>The heading of the column that names the role of a row, in a table of records and in one of strength scores.</summary>
    public static string RoleHeading => "Role";

    /// <summary>The heading of the closed trades of a track record, which is the first of its measures.</summary>
    public static string TradesHeading => "Closed trades";

    /// <summary>The heading of the win rate of a track record.</summary>
    public static string WinRateHeading => "Win rate";

    /// <summary>The heading of the average R of a track record.</summary>
    public static string AverageRHeading => "Average R";

    /// <summary>The heading of the total R of a track record.</summary>
    public static string TotalRHeading => "Total R";

    /// <summary>The heading of the profit factor of a track record.</summary>
    public static string ProfitFactorHeading => "Profit factor";

    /// <summary>The heading of the largest drawdown of a track record.</summary>
    public static string DrawdownHeading => "Largest drawdown";

    /// <summary>The heading of the average holding time of a track record.</summary>
    public static string HeldHeading => "Average holding time";

    /// <summary>The heading of what is to be noted about a track record.</summary>
    public static string NotesHeading => "Notes";

    /// <summary>What the row of a record that counts no trade says in place of its measures.</summary>
    public static string NoneCounted => "No closed trade is counted.";

    /// <summary>What a screen says when it counts no trade.</summary>
    public static string NoTrades(TrackRecordScope scope)
    {
        ArgumentNullException.ThrowIfNull(scope);

        return $"No closed trade is counted here in {AgentPages.NameOf(scope.Mode)}.";
    }

    /// <summary>What the page of a model says when the model has no counted trade of the user.</summary>
    public static string NoTradesOfModel(TrackRecordScope scope)
    {
        ArgumentNullException.ThrowIfNull(scope);

        return $"Nothing is recorded here about how this model has traded for you in {AgentPages.NameOf(scope.Mode)}. Its track record is shown once a trade of a team with it is closed.";
    }

    /// <summary>
    /// The closed trades that a screen leaves out because their result is not recorded yet, or
    /// null when there are none.
    /// </summary>
    public static string? Awaiting(TrackRecordScope scope)
    {
        ArgumentNullException.ThrowIfNull(scope);

        return scope.AwaitingResult switch
        {
            0 => null,
            1 => "1 closed trade is not counted yet: its result is recorded some minutes after the close.",
            var count => $"{Count(count)} closed trades are not counted yet: their results are recorded some minutes after the close.",
        };
    }

    /// <summary>
    /// The closed trades that a screen leaves out because their result says no R, or null when
    /// there are none.
    /// </summary>
    public static string? WithoutR(TrackRecordScope scope)
    {
        ArgumentNullException.ThrowIfNull(scope);

        return scope.WithoutR switch
        {
            0 => null,
            1 => "1 closed trade is not counted: what was risked on it is not known, so its result has no R.",
            var count => $"{Count(count)} closed trades are not counted: what was risked on them is not known, so their results have no R.",
        };
    }

    /// <summary>A number of closed trades, in words: <c>1 closed trade</c>, <c>12 closed trades</c>.</summary>
    public static string Trades(int count) => count == 1 ? "1 closed trade" : $"{Count(count)} closed trades";

    /// <summary>The wins among the counted trades, in percent with one decimal place at most: <c>62.5 percent</c>.</summary>
    public static string WinRate(TrackRecord record)
    {
        ArgumentNullException.ThrowIfNull(record);

        return record.WinRate is { } rate ? $"{Rounded(rate * 100m, 1).ToString("0.#", CultureInfo.InvariantCulture)} percent" : NotAvailable;
    }

    /// <summary>
    /// A result in R with two decimal places at most, and with its sign, so that a profit is told
    /// from a loss without a colour (FR-THM-5): <c>+1.25 R</c>, <c>-0.5 R</c>, <c>0 R</c>.
    /// </summary>
    public static string InR(decimal? result) =>
        result is { } known ? $"{Rounded(known, 2).ToString("+0.##;-0.##;0", CultureInfo.InvariantCulture)} R" : NotAvailable;

    /// <summary>
    /// The names that the stylesheet knows the cell of a figure by, which stands at the right
    /// of its column: <c>r up</c> for one that is written with a plus sign, <c>r dn</c> for
    /// one that is written with a minus sign, and <c>r</c> for any other. The figure says its
    /// sign itself, so the colour adds nothing that the words lack (FR-THM-5).
    /// </summary>
    /// <param name="figure">The figure as the page writes it: <c>+1.25 R</c>.</param>
    public static string FigureClassOf(string figure)
    {
        ArgumentNullException.ThrowIfNull(figure);

        return figure.StartsWith('+') ? "r up" : figure.StartsWith('-') ? "r dn" : "r";
    }

    /// <summary>The profit factor of a record with two decimal places at most, or why it has none.</summary>
    public static string ProfitFactor(TrackRecord record)
    {
        ArgumentNullException.ThrowIfNull(record);

        return record switch
        {
            { ProfitFactor: { } factor } => Rounded(factor, 2).ToString("0.##", CultureInfo.InvariantCulture),
            { Trades: > 0, Losses: 0, TotalR: not null } => NoLosingTrade,
            _ => NotAvailable,
        };
    }

    /// <summary>The largest drawdown of a record in R, as the fall that it is: <c>3.2 R</c>.</summary>
    public static string Drawdown(TrackRecord record)
    {
        ArgumentNullException.ThrowIfNull(record);

        return record.LargestDrawdownR is { } fall
            ? $"{Rounded(fall, 2).ToString("0.##", CultureInfo.InvariantCulture)} R"
            : NotAvailable;
    }

    /// <summary>
    /// How long a trade was held on average, in its two largest units: <c>2 days 4 hours</c>,
    /// <c>3 hours 20 minutes</c>, <c>45 minutes</c>, <c>30 seconds</c>.
    /// </summary>
    public static string Held(TimeSpan? time)
    {
        if (time is not { } held)
        {
            return NotAvailable;
        }

        if (held < TimeSpan.FromMinutes(1))
        {
            return Unit((long)Math.Round(held.TotalSeconds, MidpointRounding.AwayFromZero), "second");
        }

        // To the minute, which is as exact as an average of trades is read.
        var minutes = (long)Math.Round(held.TotalMinutes, MidpointRounding.AwayFromZero);
        var (days, hours, left) = (minutes / 1440, minutes % 1440 / 60, minutes % 60);

        return (days, hours, left) switch
        {
            ( > 0, 0, _) => Unit(days, "day"),
            ( > 0, _, _) => $"{Unit(days, "day")} {Unit(hours, "hour")}",
            (_, > 0, 0) => Unit(hours, "hour"),
            (_, > 0, _) => $"{Unit(hours, "hour")} {Unit(left, "minute")}",
            _ => Unit(left, "minute"),
        };
    }

    /// <summary>What is to be noted about a record: that it is a small sample, and how many of its results are estimates.</summary>
    public static string Notes(TrackRecord record)
    {
        ArgumentNullException.ThrowIfNull(record);

        var estimates = record.Estimates switch
        {
            0 => null,
            1 => "1 result is an estimate.",
            var count => $"{Count(count)} results are estimates.",
        };

        return string.Join(' ', new[] { record.SmallSample ? SmallSample : null, estimates }.OfType<string>()) is { Length: > 0 } notes
            ? notes
            : NoNote;
    }

    /// <summary>What an estimate is, which a screen says under a table that may mark one.</summary>
    public static string EstimatesExplained =>
        "A result is an estimate when not all of it is what Binance said: a position that was liquidated or closed at Binance by hand, or a fee that could not be valued. Such a trade is counted all the same.";

    /// <summary>The heading of the strength scores on an experience screen.</summary>
    public static string StrengthHeading => "Strength by role";

    /// <summary>What is written for a slice that has fewer samples than the minimum (FR-EXP-4).</summary>
    public static string NotEnoughData => "Not enough data";

    /// <summary>What stands above the list that says how each role is measured.</summary>
    public static string MeasuresIntro => "The measure is of the role:";

    /// <summary>The heading of the column that names the timeframe of a slice.</summary>
    public static string TimeframeHeading => "Timeframe";

    /// <summary>The heading of the sample size of a slice.</summary>
    public static string SamplesHeading => "Samples";

    /// <summary>The heading of the measure of a slice.</summary>
    public static string MeasureHeading => "Measure";

    /// <summary>The heading of the strength score of a slice.</summary>
    public static string ScoreHeading => "Strength score";

    /// <summary>The name of the table of the strength scores of each model, which says the mode that they are of.</summary>
    public static string StrengthsCaption(TradingMode mode) => $"The strength score of each model in each role in {AgentPages.NameOf(mode)}";

    /// <summary>The name of the table of the strength scores of one model, on its page.</summary>
    public static string ModelStrengthsCaption(TradingMode mode) => $"The strength score of the model in each role in {AgentPages.NameOf(mode)}";

    /// <summary>How an analyst is measured (FR-EXP-3).</summary>
    public static string AnalystMeasure =>
        "Market Analyst and Sentiment Analyst: the share of the calls that were not neutral whose direction matched the price change "
        + "over the next 4 closed candles, minus 50 percent. It is written in percentage points: +10 is right 60 times in 100. "
        + "A sample is a call that was scored.";

    /// <summary>How the Strategist is measured (FR-EXP-3).</summary>
    public static string StrategistMeasure =>
        "Strategist: the average R of the plans that were executed. A sample is a closed trade.";

    /// <summary>How the Risk Manager is measured (FR-EXP-3).</summary>
    public static string RiskManagerMeasure =>
        "Risk Manager: the average R of the plans that it approved, minus the average R that the plans which it vetoed would have produced. "
        + "A sample is a plan that it reviewed and that has a result: an approved one whose trade is closed, or a vetoed one whose shadow trade has ended. "
        + "The measure is said once there is at least one of each.";

    /// <summary>What a shadow trade is, and that it places no order (FR-EXP-5).</summary>
    public static string ShadowTradesExplained =>
        "What a vetoed plan would have produced is worked out as a shadow trade: against the candles that closed after it, with its own entry, "
        + "stop-loss, and take-profit and with standard fees, and with the stop-loss taken to be hit first when both fall inside one candle. "
        + "A shadow trade never places an order.";

    /// <summary>What the strength scores follow, which says why a sample can leave them.</summary>
    public static string StrengthsFollow =>
        "A strength score is worked out from the cycles and the positions that are stored. When you delete an agent, they are deleted with it, "
        + "and its calls, its trades, and its shadow trades leave the scores.";

    /// <summary>What a strength score is, and of which mode the ones on a screen are.</summary>
    public static string StrengthExplained(TradingMode mode) =>
        $"A strength score says how well a model did one role, on one market and one timeframe, in {AgentPages.NameOf(mode)}. "
        + "It is the measure of the role, damped toward zero for a small sample, so that a few lucky results do not look like strength.";

    /// <summary>The formula of the strength score, as a screen shows it, with the damping of the configuration file (FR-EXP-4).</summary>
    public static string StrengthFormula(int damping) =>
        $"Strength score = measure × n ÷ (n + {Count(damping)}), where n is the sample size.";

    /// <summary>From how many samples on a slice has a score (FR-EXP-4).</summary>
    public static string EnoughExplained(int minSamples) =>
        $"A slice of fewer than {Count(minSamples)} samples says \"{NotEnoughData}\", and has no score.";

    /// <summary>What a screen says when no slice has a sample.</summary>
    public static string NoStrengths(TradingMode mode) =>
        $"Nothing is measured here in {AgentPages.NameOf(mode)} yet: no call of an analyst is scored, no plan is executed, and no vetoed plan has a result.";

    /// <summary>
    /// A measure or a score of an analyst, which is a share above or below a half, in percentage
    /// points with one decimal place at most, and with its sign: <c>+12.5 percentage points</c>.
    /// </summary>
    public static string InPoints(decimal? fraction) =>
        fraction is { } known
            ? $"{Rounded(known * 100m, 1).ToString("+0.#;-0.#;0", CultureInfo.InvariantCulture)} percentage points"
            : NotAvailable;

    /// <summary>The measure of a slice, in the unit of its role: percentage points for an analyst, and R for the Strategist and the Risk Manager.</summary>
    public static string Measure(RoleStrength slice)
    {
        ArgumentNullException.ThrowIfNull(slice);

        return InUnitOf(slice.Role, slice.Measure.Value);
    }

    /// <summary>The strength score of a slice, in the unit of its measure.</summary>
    public static string Score(RoleStrength slice)
    {
        ArgumentNullException.ThrowIfNull(slice);

        return InUnitOf(slice.Role, slice.Score);
    }

    /// <summary>The sample size of a slice, and for a Risk Manager what it is made of: <c>6 (4 approved, 2 vetoed)</c>.</summary>
    public static string Samples(RoleStrength slice)
    {
        ArgumentNullException.ThrowIfNull(slice);

        return Samples(slice.Measure);
    }

    /// <summary>The calls of analysts that a screen leaves out because they are not scored yet, or null when there are none.</summary>
    public static string? CallsAwaiting(RoleStrengthView view)
    {
        ArgumentNullException.ThrowIfNull(view);

        return view.CallsAwaiting switch
        {
            0 => null,
            1 => "1 call of an analyst is not counted yet: it is scored once 4 candles have closed after it.",
            var count => $"{Count(count)} calls of analysts are not counted yet: each is scored once 4 candles have closed after it.",
        };
    }

    /// <summary>The calls of analysts that a screen leaves out because they could not be scored, or null when there are none.</summary>
    public static string? CallsWithoutCandles(RoleStrengthView view)
    {
        ArgumentNullException.ThrowIfNull(view);

        return view.CallsWithoutCandles switch
        {
            0 => null,
            1 => "1 call of an analyst is not counted: the candles after it could no longer be had from Binance.",
            var count => $"{Count(count)} calls of analysts are not counted: the candles after them could no longer be had from Binance.",
        };
    }

    /// <summary>The shadow trades that a screen leaves out because they have not ended yet, or null when there are none.</summary>
    public static string? ShadowTradesOpen(RoleStrengthView view)
    {
        ArgumentNullException.ThrowIfNull(view);

        return view.ShadowTradesOpen switch
        {
            0 => null,
            1 => "1 vetoed plan is not counted yet: its shadow trade has reached neither its stop-loss nor its take-profit.",
            var count => $"{Count(count)} vetoed plans are not counted yet: their shadow trades have reached neither their stop-loss nor their take-profit.",
        };
    }

    /// <summary>The shadow trades that a screen leaves out because they ended with no result, or null when there are none.</summary>
    public static string? ShadowTradesWithoutResult(RoleStrengthView view)
    {
        ArgumentNullException.ThrowIfNull(view);

        const string why =
            "its entry was not reached, its stop-loss or take-profit was on the wrong side of its entry, or the candles after it could no longer be had from Binance";

        return view.ShadowTradesWithoutResult switch
        {
            0 => null,
            1 => $"1 vetoed plan is not counted, because its shadow trade has no result: {why}.",
            var count => $"{Count(count)} vetoed plans are not counted, because their shadow trades have no result: for each, {why}.",
        };
    }

    /// <summary>The name of the choice of a scope on the experience screen, as a screen reader says it.</summary>
    public static string ScopeLabel => "Scope";

    /// <summary>A scope as its choice names it: the samples of the platform, or the user's own.</summary>
    public static string NameOf(StrengthScope scope) => scope switch
    {
        StrengthScope.Own => "You",
        StrengthScope.Platform => "Platform",
        _ => throw new ArgumentOutOfRangeException(nameof(scope), scope, "The scope has no name."),
    };

    /// <summary>The name of the form of the market and the timeframe on the experience screen, as a screen reader says it.</summary>
    public static string MarketAndTimeframe => "Market and timeframe";

    /// <summary>The choice of the experience screen that names no market: every market together.</summary>
    public static string AllMarkets => "All markets";

    /// <summary>The choice of the experience screen that names no timeframe: every timeframe together.</summary>
    public static string AllTimeframes => "All timeframes";

    /// <summary>The heading of the strength of every model in one role, on the experience screen.</summary>
    public static string StrengthAs(Role role) => $"Strength as {NameOf(role)}";

    /// <summary>
    /// The formula of the strength score as the experience screen shows it beside that heading,
    /// with the damping of the configuration file (FR-EXP-4).
    /// </summary>
    public static string Formula(int damping) => $"strength = measure × n ÷ (n + {Count(damping)})";

    /// <summary>The name of the table of the strength of every model in one role, which says the role and the mode that it is of.</summary>
    public static string StrengthCaption(Role role, TradingMode mode) =>
        $"The strength of each model as {NameOf(role)} in {AgentPages.NameOf(mode)}";

    /// <summary>The heading of the measure of a role, in the table of its strength (FR-EXP-3).</summary>
    public static string MeasureHeadingOf(Role role) => role switch
    {
        Role.MarketAnalyst or Role.SentimentAnalyst => "Direction hit rate",
        Role.Strategist => "Average result of plans",
        Role.RiskManager => "Value of its vetoes",
        _ => throw new ArgumentOutOfRangeException(nameof(role), role, "The role has no measure."),
    };

    /// <summary>The heading of the strength of a model in that table: its bar, and the figure beside it.</summary>
    public static string StrengthColumn => "Strength";

    /// <summary>The heading of how many closed trades the teams with a model made, in the table of strength.</summary>
    public static string TeamTradesHeading => "Trades on its teams";

    /// <summary>The heading of the average result of those trades, in R.</summary>
    public static string AverageResultHeading => "Average result";

    /// <summary>What a cell of the table of strength says in place of a figure that there is not: a share of no trades.</summary>
    public static string NoFigure => "n/a";

    /// <summary>
    /// The name of a model in the table of strength: as the catalog names it, and that it is
    /// unavailable where its provider no longer offers it. Its record stays (FR-CAT-5).
    /// </summary>
    public static string NameInTable(CatalogModel model)
    {
        ArgumentNullException.ThrowIfNull(model);

        var name = model.DisplayName ?? model.Identifier;

        return model.Status == AiModelStatus.Unavailable ? $"{name} (unavailable)" : name;
    }

    /// <summary>The sample size of a row of the table of strength, and for a Risk Manager what it is made of: <c>6 (4 approved, 2 vetoed)</c>.</summary>
    public static string Samples(ModelStrength row)
    {
        ArgumentNullException.ThrowIfNull(row);

        return Samples(row.Measure);
    }

    /// <summary>
    /// The measure of a row of the table of strength, as the reference design writes it: for an
    /// analyst the share of its calls that matched, which is its measure and a half, for the
    /// Strategist the average result of its plans, and for the Risk Manager the average result of
    /// what it approved less that of what it vetoed (FR-EXP-3).
    /// </summary>
    public static string MeasureOf(ModelStrength row)
    {
        ArgumentNullException.ThrowIfNull(row);

        return row.Measure.Value is not { } value
            ? NotAvailable
            : row.Role switch
            {
                Role.MarketAnalyst or Role.SentimentAnalyst => $"{Amounts.Share(Rounded((RoleMeasures.Chance + value) * 100m, 1))} hit rate",
                Role.Strategist => $"{Amounts.InR(Rounded(value, 2))} average",
                _ => $"{Amounts.InR(Rounded(value, 2))} veto value",
            };
    }

    /// <summary>
    /// The strength of a row as the figure beside its bar, with its sign: in R for the Strategist
    /// and the Risk Manager, and in percentage points for an analyst. The screen says the unit
    /// under the table, and the bar says it to whoever asks it.
    /// </summary>
    public static string StrengthOf(Role role, decimal score) =>
        IsAnalyst(role) ? Amounts.Signed(Rounded(score * 100m, 1), 1) : Amounts.Signed(Rounded(score, 2), 2);

    /// <summary>
    /// What the bar of a strength says to a pointer that rests on it and to a screen reader: the
    /// strength in its unit, and the sample that it is from.
    /// </summary>
    public static string StrengthFrom(Role role, decimal score, int samples) =>
        $"Strength {InUnitOf(role, score)} from {SampleCount(samples)}";

    /// <summary>
    /// How wide the bar of a strength is, in percent of its side of the table: the model that is
    /// furthest from zero fills a side, and the others stand to it as their strength does.
    /// </summary>
    /// <param name="score">The strength of the row.</param>
    /// <param name="furthest">How far from zero the strength of any row of the table is, at the most.</param>
    public static string BarWidth(decimal score, decimal furthest) =>
        furthest == 0m ? "0" : Amounts.Plain(Rounded(Math.Abs(score) / furthest * 100m, 1));

    /// <summary>The wins among the trades of the teams of a model, as the table of strength writes them: <c>37%</c>.</summary>
    public static string WinRateOfTeams(TrackRecord record)
    {
        ArgumentNullException.ThrowIfNull(record);

        return record.WinRate is { } rate ? Amounts.Share(Rounded(rate * 100m, 0), 0) : NoFigure;
    }

    /// <summary>
    /// The average result of the trades of the teams of a model, as the table of strength writes
    /// it, with its sign, so that a profit is told from a loss without a colour (FR-THM-5): <c>+0.08R</c>.
    /// </summary>
    public static string AverageOfTeams(TrackRecord record)
    {
        ArgumentNullException.ThrowIfNull(record);

        return record.AverageR is { } average ? Amounts.InR(Rounded(average, 2)) : NoFigure;
    }

    /// <summary>
    /// The names that the stylesheet knows the cell of that average by: at the right of its
    /// column, and in the colour of a profit or of a loss beside its sign.
    /// </summary>
    public static string AverageClassOf(TrackRecord record)
    {
        ArgumentNullException.ThrowIfNull(record);

        return record.AverageR is { } average && Amounts.ClassOf(Rounded(average, 2)) is { } told ? $"r {told}" : "r";
    }

    /// <summary>
    /// Whose samples the experience screen shows in the scope of the user, and from how many
    /// samples on a row has a strength (FR-EXP-4).
    /// </summary>
    public static string OwnScope(int minSamples) =>
        $"Only your own agents’ results. Rows show “{NotEnoughData}” until {Count(minSamples)} samples build up.";

    /// <summary>
    /// What a row of the table of strength adds up, which says where it goes beyond the strength
    /// score of the specification (FR-EXP-4): a score is of one market and one timeframe, and a
    /// row with either left open is of all of them together.
    /// </summary>
    public static string Pooled(Market? market, Timeframe? timeframe)
    {
        const string beyond =
            "A strength score is of one market and one timeframe, so such a row goes beyond one: nothing is recommended from it, "
            + "and the scores themselves are under “By market and timeframe” below.";

        return (market, timeframe) switch
        {
            ({ } traded, { } length) =>
                $"Each row is the strength score of its model on {AgentPages.NameOf(traded)} on {length.Code()}, from every sample, however old.",
            ({ } traded, null) =>
                $"Each row adds up every timeframe on {AgentPages.NameOf(traded)}, and every sample, however old. {beyond}",
            (null, { } length) =>
                $"Each row adds up every market on {length.Code()}, and every sample, however old. {beyond}",
            _ => $"Each row adds up every market and every timeframe, and every sample, however old. {beyond}",
        };
    }

    /// <summary>The unit of the strength of a role, which the figure beside a bar leaves unsaid.</summary>
    public static string StrengthUnit(Role role) => IsAnalyst(role)
        ? "The strength of an analyst is in percentage points: how far its hit rate is above or below 50%, damped."
        : "The strength is in R, as its measure is.";

    /// <summary>What the last three columns of the table of strength count, which says why they are no measure of the role.</summary>
    public static string TeamsExplained =>
        "The last three columns are of the closed trades of every team that the model was on, in any role, of all time: "
        + "they say how the teams with a model did, and not what the model did alone.";

    /// <summary>The heading of the recommended team of an agent, on the experience screen (FR-TEAM-4).</summary>
    public static string RecommendedHeading => "Recommended team";

    /// <summary>The name of the choice of the agent whose recommended team the screen shows.</summary>
    public static string AgentLabel => "Agent";

    /// <summary>What that choice says while no agent is chosen.</summary>
    public static string ChooseAgent => "Choose an agent";

    /// <summary>What the screen says in the place of the recommended team while no agent is chosen.</summary>
    public static string ChooseAgentFirst => "Choose an agent to see its recommended team.";

    /// <summary>The link of what the screen says in that place to a user who has no agent: it leads to the form of a new one.</summary>
    public static string CreateAgent => "Create an agent";

    /// <summary>What follows that link.</summary>
    public static string ToSeeATeam => "to see a recommended team.";

    /// <summary>The button that gives each role of the chosen agent the model that it is recommended, in one action (FR-TEAM-4).</summary>
    public static string Apply => "Apply to this agent";

    /// <summary>What stands in the place of that button while no role is recommended another model than it has.</summary>
    public static string AlreadyMatches => "Team already matches";

    /// <summary>The box that a user ticks to apply the recommended team to an agent in Live: every action that affects Live trading asks once more (FR-UI-3).</summary>
    public static string ConfirmLive => "I understand this changes the team of an agent that trades in Live";

    /// <summary>What a role of the recommended team says in place of a model while it has none.</summary>
    public static string NoModel => "No model";

    /// <summary>
    /// The strength score that a model is gone by in a role, with its sample and which data it
    /// is of: a recommendation uses Live data where there is enough, otherwise Demo data, and
    /// says which was used (FR-EXP-9).
    /// </summary>
    public static string StrengthFrom(ScoredModel model)
    {
        ArgumentNullException.ThrowIfNull(model);

        return $"Strength {Score(model.Slice)} from {SampleCount(model.Slice.Measure.Samples)}, {AgentPages.NameOf(model.Basis)} data";
    }

    /// <summary>What a role says for which no model can be recommended: no model that its user can give it has enough samples (FR-EXP-4).</summary>
    public static string NotEnoughToRecommend => "Not enough data to recommend";

    /// <summary>What a role says of the model that it has, when another is recommended: its name, and its strength score or that it has none.</summary>
    /// <param name="modelName">The name of the model that the role has, or null when it has none.</param>
    /// <param name="current">That model with its score, or null when it has none.</param>
    public static string Now(string? modelName, ScoredModel? current) =>
        $"Now: {modelName ?? "none"}, {(current is null ? "not enough data" : Score(current.Slice))}";

    /// <summary>What a role says whose model stays: it has the strongest that it can be given, or nothing can be recommended for it.</summary>
    public static string AlreadyInPlace => "Already in place";

    /// <summary>What a role says whose model stays although another has a score: that one does not score above it, and a model with no score counts as 0.</summary>
    public static string NothingScoresAbove => "Kept: no model that you can select scores above it";

    /// <summary>What a role that has no model says when a model has a score and is not recommended: a role with no model counts as 0.</summary>
    public static string NothingAboveZero => "No model that you can select scores above 0";

    /// <summary>What a role that has no model says when none is recommended for it: its user chooses one.</summary>
    public static string GiveItAModel => "Give it a model in the settings of the agent";

    /// <summary>
    /// What the recommended team is of, under it: the market and the timeframe of the agent, the
    /// rule of the recommendation, and whose samples it goes by (FR-TEAM-4, FR-EXP-4, FR-EXP-9).
    /// </summary>
    public static string RecommendedFor(Market market, Timeframe timeframe, int minSamples, StrengthScope scope)
    {
        var by = scope == StrengthScope.Platform ? "the platform-wide results" : "your own agents’ results";

        return $"For {AgentPages.NameOf(market)} on {timeframe.Code()}, by {by}. Each role goes to the strongest model with at least "
            + $"{Count(minSamples)} samples, among the models that your own keys can use, when it scores above the model that the role has. "
            + "A score is of Live data where there is enough, and otherwise of Demo data.";
    }

    /// <summary>The name of the form that applies the recommended team.</summary>
    public const string ApplyForm = "apply-team";

    /// <summary>The name of the field that carries the team that the page recommended: the button stores that, and nothing that its user did not see.</summary>
    public const string ShownField = "shown";

    /// <summary>The name of the box that confirms the change for an agent in Live.</summary>
    public const string ConfirmedField = "confirmed-for-live";

    /// <summary>What a form sends for that box when it is ticked.</summary>
    public const string Ticked = "true";

    /// <summary>
    /// The recommended team of a page as its form carries it: each role that is recommended a
    /// model, with the id of that model, as <c>strategist=…</c>, in the order of the roles.
    /// </summary>
    public static string ShownAs(IReadOnlyDictionary<Role, ScoredModel> team)
    {
        ArgumentNullException.ThrowIfNull(team);

        return string.Join(',', AgentRoleRules.All.Where(team.ContainsKey).Select(role => $"{Token(role)}={Token(team[role].ModelId)}"));
    }

    /// <summary>
    /// The team that a form says its page recommended. It is empty for a form that says none,
    /// and for one that says something which no page wrote: such a form is held to a team of no
    /// role, so it stores nothing where a role is recommended a model.
    /// </summary>
    public static IReadOnlyDictionary<Role, Guid> ShownOf(string? carried)
    {
        var shown = new Dictionary<Role, Guid>();

        foreach (var part in (carried ?? string.Empty).Split(',', StringSplitOptions.RemoveEmptyEntries))
        {
            var said = part.Split('=');

            if (said.Length != 2
                || !Chosen(said[0], AgentRoleRules.All, Token, out var role)
                || role is not { } named
                || !Guid.TryParseExact(said[1], "D", out var model)
                || !shown.TryAdd(named, model))
            {
                return new Dictionary<Role, Guid>();
            }
        }

        return shown;
    }

    /// <summary>The notice of a team that was applied, in a few words, with the name that its user gave the agent.</summary>
    public static string TeamUpdated(string agentName) => $"Team updated for {agentName}";

    /// <summary>What that notice adds: how many roles were given another model, and from when the new team works (FR-AGT-8).</summary>
    public static string RolesReassigned(int count) =>
        $"{(count == 1 ? "1 role" : $"{Count(count)} roles")} reassigned by strength. The new team works from the next cycle.";

    /// <summary>The notice of an agent that is gone by the time its team is applied: it was deleted meanwhile.</summary>
    public static string AgentGone => "That agent is no longer there";

    /// <summary>What that notice adds.</summary>
    public static string NothingWasChanged => "Nothing was changed.";

    /// <summary>What the screen says when the button was pressed and no role is recommended another model than it has.</summary>
    public static string NothingToChange => "Nothing was changed: no role of this agent is recommended another model than it has.";

    /// <summary>What the screen says when the team of an agent in Live was to be changed and the box was not ticked (FR-UI-3).</summary>
    public static string NotConfirmed(string agentName) =>
        $"Nothing was changed. {agentName} trades in Live: tick the box to confirm the change of its team, and apply again.";

    /// <summary>
    /// What the screen says when the button was pressed and the recommended team is not the one
    /// that the page showed: nothing is stored, and the screen is back with what is recommended now.
    /// </summary>
    public static string RecommendationChanged =>
        "Nothing was changed. The recommended team is not the one that this page showed: the strength scores, the models of the roles, "
        + "or the market or the timeframe of the agent have changed since. Below is what is recommended now.";

    /// <summary>
    /// What the screen says when a role cannot be given the model that it is recommended: a team
    /// is applied whole or not at all, and each role that stands in the way says why.
    /// </summary>
    /// <param name="problems">What is wrong with the recommended model of a role, by role.</param>
    public static string NotApplied(IReadOnlyDictionary<Role, RoleProblem> problems)
    {
        ArgumentNullException.ThrowIfNull(problems);

        var reasons = AgentRoleRules.All
            .Where(problems.ContainsKey)
            .Select(role => $"The {NameOf(role)} cannot be given the model that it is recommended: {WhyNot(problems[role])}.");

        return $"Nothing was changed: a team is applied whole, or not at all. {string.Join(' ', reasons)}";
    }

    /// <summary>The heading of the strength scores of the experience screen, each of one market and one timeframe (FR-EXP-4).</summary>
    public static string SlicesHeading => "By market and timeframe";

    /// <summary>
    /// Whether a choice of an address is one that can be made: it is absent or empty, and so
    /// not made, or it names one of the choices as that one is written. A choice that is made
    /// twice names none.
    /// </summary>
    private static bool Chosen<TChoice>(StringValues said, IEnumerable<TChoice> choices, Func<TChoice, string> token, out TChoice? chosen)
        where TChoice : struct
    {
        chosen = null;

        if (said.Count > 1)
        {
            return false;
        }

        if (said.Count == 0 || string.IsNullOrEmpty(said[0]))
        {
            return true;
        }

        chosen = choices.Cast<TChoice?>().SingleOrDefault(choice => string.Equals(token(choice!.Value), said[0], StringComparison.Ordinal));

        return chosen is not null;
    }

    /// <summary>
    /// The choices of a filter as the address of the page of a model says them after its path,
    /// or nothing for a filter that chooses nothing. The page says every role, so the role of
    /// the filter is not among them.
    /// </summary>
    private static string QueryOf(TrackRecordFilter filter)
    {
        var choices = new (string Key, string? Value)[]
        {
            (MarketKey, filter.Market is { } market ? Token(market) : null),
            (TimeframeKey, filter.Timeframe?.Code()),
            (ModeKey, filter.Mode is { } mode ? Token(mode) : null),
            (PeriodKey, filter.Period == TrackPeriod.AllTime ? null : Token(filter.Period)),
        };

        var made = choices.Where(choice => choice.Value is not null).Select(choice => $"{choice.Key}={Uri.EscapeDataString(choice.Value!)}").ToList();

        return made.Count == 0 ? string.Empty : "?" + string.Join('&', made);
    }

    /// <summary>A measure or a score in the unit of its role.</summary>
    private static string InUnitOf(Role role, decimal? value) => IsAnalyst(role) ? InPoints(value) : InR(value);

    /// <summary>Whether a role is measured by its calls, in a share, and not by plans, in R.</summary>
    private static bool IsAnalyst(Role role) => role is Role.MarketAnalyst or Role.SentimentAnalyst;

    /// <summary>The sample size of a measure, and for a Risk Manager what it is made of.</summary>
    private static string Samples(RoleMeasure measure) => measure.Reviewed is { } reviewed
        ? $"{Count(measure.Samples)} ({Count(reviewed.Approved)} approved, {Count(reviewed.Vetoed)} vetoed)"
        : Count(measure.Samples);

    /// <summary>A number of samples, in words: <c>1 sample</c>, <c>356 samples</c>.</summary>
    private static string SampleCount(int samples) => samples == 1 ? "1 sample" : $"{Count(samples)} samples";

    /// <summary>Why a role cannot be given the model that it is recommended, as the end of a sentence.</summary>
    private static string WhyNot(RoleProblem problem) => problem switch
    {
        RoleProblem.NoKey => "you have no key for the provider of that model",
        RoleProblem.KeyNotValid => "your key for the provider of that model is not valid",
        RoleProblem.NotKnown => "it is not known yet which models your key for the provider of that model can use",
        RoleProblem.NotListed => "your key for the provider of that model cannot use it",
        RoleProblem.NotSelectable => "that model can no longer be selected, because its provider no longer offers it or it is not allowed for agents",
        _ => "that model cannot be given to the role",
    };

    private static decimal Rounded(decimal number, int places) => Math.Round(number, places, MidpointRounding.AwayFromZero);

    private static string Count(int count) => count.ToString(CultureInfo.InvariantCulture);

    private static string Unit(long count, string unit) =>
        $"{count.ToString(CultureInfo.InvariantCulture)} {unit}{(count == 1 ? string.Empty : "s")}";
}
