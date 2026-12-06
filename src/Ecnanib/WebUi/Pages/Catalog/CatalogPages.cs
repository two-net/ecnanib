using System.Globalization;
using Ecnanib.Catalog;
using Ecnanib.Shared;

namespace Ecnanib.WebUi.Pages.Catalog;

/// <summary>
/// The texts of the pages about the catalog of models, in one place (NFR-USA-4): the screen of
/// the catalog, how a model is named, how what its provider says about it is written, and what
/// is written for what the provider does not say, which is that it is not reported (FR-CAT-4,
/// FR-CAT-10). With them how a sync is said: where one that is under way stands for each
/// provider, when the catalog is synced, and how the latest syncs ended (FR-CAT-2, FR-CAT-7).
/// The page is named by its screen: see <c>Screens.Catalog</c>. A table of any page names its
/// column of providers and its column of models with the headings here.
/// </summary>
public static class CatalogPages
{
    /// <summary>The name of the form that has the catalog synced now, which the screen has for an operator.</summary>
    public const string SyncForm = "start-catalog-sync";

    /// <summary>The id of the heading of the latest syncs, which names their table where it scrolls.</summary>
    public const string RunsId = "catalog-runs";

    /// <summary>How many of the latest syncs the screen lists.</summary>
    public const int Runs = 6;

    // What stands between two things that one line says of a model.
    private const string Between = " · ";

    /// <summary>
    /// What the screen of the catalog says under its heading: where the list comes from, and
    /// what stands for what a provider does not say (FR-CAT-1, FR-CAT-4).
    /// </summary>
    public static string Explained =>
        "This list comes from each provider’s own model-listing interface and is never hard-coded. " +
        "What a provider does not say about a model is shown as not reported, and is never guessed.";

    /// <summary>
    /// When a model can be given to an agent, by the label that says so, and what becomes of a
    /// model that its provider no longer lists (FR-CAT-5, FR-CAT-6).
    /// </summary>
    public static string SelectableExplained =>
        $"A model that says \"{ForAgents(true)}\" can be given to an agent when your own key for its provider can use it. " +
        "A model that its provider no longer lists stays here as unavailable.";

    /// <summary>
    /// When a model is marked unavailable, and what follows for an agent that runs with it
    /// (FR-CAT-5, FR-CAT-8). It says what is true of every provider: one that is synced with
    /// the keys of users waits longer than the syncs alone say.
    /// </summary>
    /// <param name="missedSyncs">How many syncs in a row may lack a model before it is marked unavailable.</param>
    public static string UnavailableExplained(int missedSyncs)
    {
        var lacked = missedSyncs == 1 ? "a sync lacked it" : $"{Whole(missedSyncs)} syncs in a row lacked it";

        return $"A model is marked unavailable only after {lacked}. An agent that runs with it then waits for you, and nothing " +
            "is put in its place.";
    }

    /// <summary>The text of the button that has the catalog synced now, which an operator has (FR-CAT-2).</summary>
    public static string SyncNow => "Sync now";

    /// <summary>What that button says while a sync is under way, when it starts nothing, and what the provider that is being synced says.</summary>
    public static string Syncing => "Syncing";

    /// <summary>What the screen tells an operator who had a sync started, in a few words.</summary>
    public static string SyncStarted => "Catalog sync started";

    /// <summary>What it adds to that: what the sync does, and where it is followed.</summary>
    public static string SyncStartedSays => "Each provider is asked for the list of its models. This page shows how it goes.";

    /// <summary>What the screen tells an operator who asked for a sync while one was under way, in a few words.</summary>
    public static string SyncUnderWay => "A sync is under way already";

    /// <summary>What it adds to that: nothing was started.</summary>
    public static string SyncUnderWaySays => "Nothing was started. Sync again when this one is over.";

    /// <summary>
    /// What the screen tells an operator who asked for a sync where the configuration file
    /// holds a catalog key for no provider, in a few words (FR-CAT-3).
    /// </summary>
    public static string NothingToSync => "Nothing to sync on demand";

    /// <summary>What it adds to that: why, and when the catalog is synced instead.</summary>
    public static string NothingToSyncSays =>
        "The configuration file holds a catalog key for no provider. The list of a provider is read again when a user’s key " +
        "for it is checked.";

    /// <summary>
    /// When the latest sync started, whichever providers it was of and however it ended, or that
    /// there was none. The time is short, in the time zone that the strip of the page names.
    /// </summary>
    public static string LastSync(DateTimeOffset? startedAt, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        return startedAt is { } at ? $"Last sync {RunAt(at, times)}." : "No sync has run yet.";
    }

    /// <summary>
    /// When the catalog is synced without anyone asking (FR-CAT-2, FR-CAT-3): on the schedule
    /// for a provider that the service holds a key of its own for, and for any other when the
    /// key of a user for it is checked.
    /// </summary>
    /// <param name="intervalHours">The hours between two syncs of the schedule, as the configuration file says.</param>
    /// <param name="scheduled">How many providers the service holds a catalog key for.</param>
    /// <param name="providers">How many providers there are.</param>
    public static string Scheduled(int intervalHours, int scheduled, int providers)
    {
        var every = intervalHours == 1 ? "every hour" : $"every {Whole(intervalHours)} hours";

        return scheduled switch
        {
            <= 0 => "No sync runs on a schedule: the list of a provider is read again when a user’s key for it is checked.",
            _ when scheduled >= providers => $"Sync also runs on a schedule, {every}.",
            _ => $"Sync also runs on a schedule, {every}, for each provider that the service holds a key for. " +
                "The list of any other provider is read again when a user’s key for it is checked.",
        };
    }

    /// <summary>
    /// The heading of a column that names a provider, in a table of any page: the experience
    /// screens, the board, and the page of the AI usage have such tables.
    /// </summary>
    public static string ProviderHeading => "Provider";

    /// <summary>The heading of a column that names a model as <see cref="NameOf"/> does, in a table of any page.</summary>
    public static string ModelHeading => "Model";

    /// <summary>The id of the heading of a provider on the screen of the catalog, which names the list of its models.</summary>
    public static string HeadingId(AiProviderCode provider) => $"catalog-{provider.Value}";

    /// <summary>
    /// Where the sync of a provider stands in a sync that is under way, beside the name of the
    /// provider. One that the sync leaves out says so: it is synced with the keys of users.
    /// </summary>
    public static string StateOf(ProviderSyncState state) => state switch
    {
        ProviderSyncState.Waiting => "Waiting",
        ProviderSyncState.Syncing => Syncing,
        ProviderSyncState.Succeeded => "Synced",
        ProviderSyncState.Failed => SyncFailedMark,
        ProviderSyncState.NotSynced => "Not in this sync",
        _ => throw new ArgumentOutOfRangeException(nameof(state), state, "The state of a sync has no text."),
    };

    /// <summary>What stands beside the name of a provider whose latest sync failed, in two words. The page says when under its models.</summary>
    public static string SyncFailedMark => "Sync failed";

    /// <summary>
    /// The names that the stylesheet knows the models of a provider by: <c>models</c>, with
    /// <c>syncing</c> while the provider is being synced, when they are dimmed.
    /// </summary>
    public static string RowsClassOf(ProviderSyncState? state) => state == ProviderSyncState.Syncing ? "models syncing" : "models";

    /// <summary>What the page says of a provider that it lists no model of.</summary>
    public static string NoModels(string providerName) => $"No model of {providerName} is listed yet.";

    /// <summary>What a model is called on a page: by the name its provider gives it, or by its identifier when the provider gives none.</summary>
    public static string NameOf(CatalogModel model)
    {
        ArgumentNullException.ThrowIfNull(model);

        return model.DisplayName ?? model.Identifier;
    }

    /// <summary>What marks a model that the catalog has known for less than a day.</summary>
    public static string New => "New";

    /// <summary>Whether a model is marked as new: a sync first found it in the list of its provider within the last 24 hours.</summary>
    /// <param name="model">The model.</param>
    /// <param name="now">The time that the page is written at.</param>
    public static bool IsNew(CatalogModel model, DateTimeOffset now)
    {
        ArgumentNullException.ThrowIfNull(model);

        return now - model.FirstSeenAt < TimeSpan.FromHours(24);
    }

    /// <summary>How many tokens a model takes in, as a label of its row, or that its provider does not report it.</summary>
    public static string Context(int? tokens) => tokens is { } count ? $"Context {Tokens(count)}" : "Context not reported";

    /// <summary>
    /// A number of tokens, cut short only where that loses nothing: whole millions as
    /// <c>1M</c>, tenths of a million as <c>1.5M</c>, whole thousands as <c>200K</c>, and any
    /// other number as it is, with its thousands apart.
    /// </summary>
    public static string Tokens(int tokens) => tokens switch
    {
        >= 1_000_000 when tokens % 100_000 == 0 => (tokens / 1_000_000m).ToString("0.#", CultureInfo.InvariantCulture) + "M",
        >= 1_000 when tokens % 1_000 == 0 => Whole(tokens / 1_000) + "K",
        _ => Whole(tokens),
    };

    /// <summary>Whether a model can search live, as a label of its row (FR-CYC-3).</summary>
    public static string LiveSearch(bool searches) => searches ? "Live search" : "No live search";

    /// <summary>Whether a model can be given to an agent, as a label of its row (FR-CAT-6).</summary>
    public static string ForAgents(bool selectable) => selectable ? "For agents" : "Not for agents";

    /// <summary>
    /// The names that the stylesheet knows a label of a model by: <c>chip</c>, with <c>good</c>
    /// for something that the model can do. The label says it in words as well (FR-THM-5).
    /// </summary>
    public static string CapClassOf(bool can) => can ? "chip good" : "chip";

    /// <summary>
    /// Whether the provider still offers a model, in a word or a few, as the label of its row
    /// says it (FR-CAT-5). A model that the latest syncs lacked and that is not marked yet says
    /// how many lacked it.
    /// </summary>
    /// <param name="model">The model.</param>
    /// <param name="missedSyncs">How many syncs in a row may lack a model before it is marked unavailable.</param>
    public static string StatusName(CatalogModel model, int missedSyncs)
    {
        ArgumentNullException.ThrowIfNull(model);

        return model switch
        {
            { Status: AiModelStatus.Unavailable } => Unavailable,
            { Status: AiModelStatus.Active, MissedSyncs: > 0 } => Missing(model.MissedSyncs, missedSyncs),
            { Status: AiModelStatus.Active } => Active,
            _ => throw new ArgumentOutOfRangeException(nameof(model), model.Status, "The status has no text."),
        };
    }

    /// <summary>
    /// The names that the stylesheet knows the label of a status by: <c>pill</c>, with the name
    /// of how it stands. Each has a mark of its own shape, and says the status in words (FR-THM-5).
    /// </summary>
    public static string PillClassOf(CatalogModel model)
    {
        ArgumentNullException.ThrowIfNull(model);

        return model switch
        {
            { Status: AiModelStatus.Unavailable } => "pill s-halted",
            { MissedSyncs: > 0 } => "pill s-paused",
            _ => "pill s-running",
        };
    }

    /// <summary>
    /// The name that the stylesheet knows the mark of a status by when it stands still:
    /// <c>still</c>, for a model that is active. Nothing of a model is live, so its mark does
    /// not move as the mark of an agent that runs does (FR-ANI-5).
    /// </summary>
    public static string? MarkClassOf(CatalogModel model)
    {
        ArgumentNullException.ThrowIfNull(model);

        return model is { Status: AiModelStatus.Active, MissedSyncs: 0 } ? "still" : null;
    }

    /// <summary>
    /// Whether the provider still offers a model (FR-CAT-5), as a sentence says it. Of one that
    /// it does not, also when it last listed it: the model stays in the catalog, with what was
    /// known about it.
    /// </summary>
    public static string Status(CatalogModel model, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(model);

        return model.Status switch
        {
            AiModelStatus.Active => Active,
            AiModelStatus.Unavailable => $"{Unavailable}. {LastListed(model, times)}.",
            _ => throw new ArgumentOutOfRangeException(nameof(model), model.Status, "The status has no text."),
        };
    }

    /// <summary>The day that the provider of a model last listed it, under the status of a model that is unavailable.</summary>
    public static string LastListed(CatalogModel model, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(model);
        ArgumentNullException.ThrowIfNull(times);

        return $"Last listed on {times.Day(model.LastSeenAt)}";
    }

    /// <summary>How many agents of the user who reads the screen give a role to a model, under its status.</summary>
    /// <param name="agents">How many agents do: one or more.</param>
    public static string UsedBy(int agents) => agents == 1 ? "Used by 1 agent" : $"Used by {Whole(agents)} agents";

    /// <summary>The day that a sync first found a model in the list of its provider, under its status (FR-CAT-4).</summary>
    public static string FirstSeen(CatalogModel model, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(model);
        ArgumentNullException.ThrowIfNull(times);

        return $"First seen {times.Day(model.FirstSeenAt)}";
    }

    /// <summary>
    /// What else a provider says of a model, in one line under it: how many tokens it writes in
    /// one answer, when it was released, when it was deprecated, and when it retires. What the
    /// provider does not say of these, and a name that it does not give, the line names as not
    /// reported: nothing is guessed, and nothing is left out (FR-CAT-4). The days are UTC days.
    /// </summary>
    public static string Reported(CatalogModel model)
    {
        ArgumentNullException.ThrowIfNull(model);

        var said = new List<string>();
        var missing = new List<string>();

        if (model.DisplayName is null)
        {
            missing.Add("name");
        }

        if (model.OutputTokens is { } tokens)
        {
            said.Add($"Output {Tokens(tokens)}");
        }
        else
        {
            missing.Add("output limit");
        }

        Day("Released", "release date", model.ReleasedAt);
        Day("Deprecated", "deprecation date", model.DeprecatedAt);
        Day("Retires", "retirement date", model.RetiresAt);

        if (NotReported(missing) is { } notReported)
        {
            said.Add(notReported);
        }

        return string.Join(Between, said);

        void Day(string known, string unknown, DateTimeOffset? day)
        {
            if (day is { } at)
            {
                said.Add($"{known} {PageTimes.UtcDay(at)}");
            }
            else
            {
                missing.Add(unknown);
            }
        }
    }

    /// <summary>When the catalog of a provider was last synced, or that it never was.</summary>
    public static string Synced(ProviderCatalog catalog, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(catalog);

        return catalog.LastSyncedAt is { } at ? $"Last synced {times.At(at)}." : "Not synced yet.";
    }

    /// <summary>
    /// What is said when the latest sync of a provider failed, or null when it did not: the list
    /// is then as the last sync that succeeded left it (FR-CAT-7).
    /// </summary>
    public static string? SyncFailed(ProviderCatalog catalog, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(catalog);

        if (catalog.LastSyncFailedAt is not { } at)
        {
            return null;
        }

        return catalog.LastSyncedAt is null
            ? $"A sync on {times.At(at)} failed, so the catalog of {catalog.ProviderName} is still empty."
            : $"A later sync, on {times.At(at)}, failed. The list is as it was before.";
    }

    /// <summary>
    /// What the latest syncs say of a sync that failed to a user who is no operator: that it
    /// failed, and that the catalog is as it was (FR-CAT-7). Why it failed says how the key of
    /// the service stands, and is for an operator to read.
    /// </summary>
    public static string RunFailed => "Sync failed. The existing catalog was kept.";

    /// <summary>The heading of the latest syncs.</summary>
    public static string RunsHeading => "Sync runs";

    /// <summary>What stands beside that heading: that the providers are synced each on its own (FR-CAT-7).</summary>
    public static string RunsExplained => "A failed sync for one provider never changes the others";

    /// <summary>The name of the table of the latest syncs.</summary>
    public static string RunsCaption => "The latest sync runs, with how each ended for each provider";

    /// <summary>The heading of the column that says when a sync started, and why.</summary>
    public static string RunHeading => "Run";

    /// <summary>What the screen says in place of the table while no sync is recorded.</summary>
    public static string NoRuns => "No sync has run yet.";

    /// <summary>
    /// When a sync started, as short as a row of a table says it: the day without its year, and
    /// the time of day, in the time zone that the strip of the page names (NFR-USA-3).
    /// </summary>
    public static string RunAt(DateTimeOffset at, PageTimes times)
    {
        ArgumentNullException.ThrowIfNull(times);

        return $"{times.ShortDay(at)} {times.Clock(at)}";
    }

    /// <summary>Why the catalog was synced, under when it was (FR-CAT-2, FR-CAT-3).</summary>
    public static string CauseOf(CatalogSyncCause cause) => cause switch
    {
        CatalogSyncCause.Scheduled => "On the schedule",
        CatalogSyncCause.OnDemand => "On demand",
        CatalogSyncCause.KeyValidated => "With a user’s key",
        _ => throw new ArgumentOutOfRangeException(nameof(cause), cause, "The cause of a sync has no text."),
    };

    /// <summary>What the cell of a provider says in a sync that was not of that provider.</summary>
    public static string NotInRun => "Not in this run";

    /// <summary>
    /// The names that the stylesheet knows the cell of how a sync ended by: one that wraps and is
    /// no narrower than its words need, with <c>dn</c> for a sync that failed. The cell says in
    /// words that it failed (FR-THM-5).
    /// </summary>
    public static string RunClassOf(CatalogSyncRun? run) =>
        run is null || run.Result == CatalogSyncResult.Succeeded ? "wrap minw-150" : "wrap minw-150 dn";

    /// <summary>What a model is that its provider lists.</summary>
    private static string Active => "Active";

    /// <summary>What a model is that its provider no longer lists (FR-CAT-5).</summary>
    private static string Unavailable => "Unavailable";

    /// <summary>
    /// That the latest syncs lacked a model which is not marked unavailable yet, with how many
    /// did. Held against how many mark it while that says something: with the keys of users a
    /// model is marked later than the syncs alone say, and the count goes on.
    /// </summary>
    private static string Missing(int missed, int before) => (missed, before) switch
    {
        _ when missed < before => $"Missing, {Whole(missed)} of {Whole(before)} syncs",
        (1, _) => "Missing, 1 sync",
        _ => $"Missing, {Whole(missed)} syncs",
    };

    /// <summary>That a provider does not say some things of a model, each by what it is called, or null when it says them all.</summary>
    private static string? NotReported(IReadOnlyList<string> things) => things switch
    {
        [] => null,
        [var one] => $"{Capital(one)} not reported",
        [var first, var second] => $"{Capital(first)} and {second} not reported",
        _ => $"{Capital(things[0])}, {string.Join(", ", things.Skip(1).SkipLast(1))}, and {things[^1]} not reported",
    };

    private static string Capital(string word) => char.ToUpperInvariant(word[0]) + word[1..];

    /// <summary>A whole number, with its thousands apart.</summary>
    private static string Whole(int number) => number.ToString("N0", CultureInfo.InvariantCulture);
}
