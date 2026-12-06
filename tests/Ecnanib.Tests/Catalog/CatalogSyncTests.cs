using Ecnanib.AiProviderGateway;
using Ecnanib.Catalog;
using Ecnanib.Shared;
using Ecnanib.Tests.AiProviderGateway;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.Logging;
using Ecnanib.Tests.Settings;

namespace Ecnanib.Tests.Catalog;

/// <summary>
/// The catalog of models is filled only by syncing from each provider's own list: no model is
/// hard-coded (FR-CAT-1). Each model is stored once for its provider and identifier, with what
/// the provider says about it, and with when it was first and last seen. What the provider does
/// not say is unknown (FR-CAT-4). A model that the list lacks for long enough is marked
/// unavailable, is never deleted, and is active again when it reappears (FR-CAT-5). A sync that
/// fails for one provider leaves that provider's catalog as it was and the others alone, and
/// every sync records its time, its result, and its counts (FR-CAT-7). The providers that are
/// synced together are a batch, which the history of the syncs reads them by, and a sync that
/// is under way says where each provider stands (FR-CAT-2).
/// </summary>
/// <remarks>
/// The file of the tests syncs every 12 hours and lets a model miss 3 syncs. With the service's
/// key, a model is marked unavailable by the third sync in a row that lacks it. With the keys of
/// users it must also have gone unseen for three and a half days: a key is checked daily, and
/// one key may see fewer models than another.
/// </remarks>
public class CatalogSyncTests
{
    private const string ClaudeKey = SettingsJson.CatalogKey;
    private const string GeminiKey = "gemini-catalog-key";

    private const string StoppedTemplate =
        "The sync of the model catalog that was started on demand, batch {BatchId}, was stopped with the application. " +
        "The catalog of a provider that it had not synced by then stays as it is";

    // Between two hours, so that the job that checks the stored keys is not due at the start.
    private static readonly DateTimeOffset Start = new(2026, 11, 13, 9, 20, 0, TimeSpan.Zero);

    private static readonly TimeSpan Interval = TimeSpan.FromHours(12);

    private static readonly AiProviderCode Claude = new("claude");

    private static readonly ListedAiModel Opus = StandInModelLists.Model(
        "claude-opus-5-5",
        "Claude Opus 5.5",
        contextTokens: 1_000_000,
        outputTokens: 64_000,
        releasedAt: new DateTimeOffset(2026, 9, 21, 0, 0, 0, TimeSpan.Zero));

    private static readonly ListedAiModel Haiku = StandInModelLists.Model(
        "claude-haiku-4-5",
        "Claude Haiku 4.5",
        contextTokens: 200_000,
        outputTokens: 64_000,
        releasedAt: new DateTimeOffset(2025, 10, 15, 0, 0, 0, TimeSpan.Zero),
        deprecatedAt: new DateTimeOffset(2026, 8, 1, 12, 30, 0, 123, TimeSpan.Zero),
        retiresAt: new DateTimeOffset(2027, 2, 1, 0, 0, 0, TimeSpan.Zero));

    [Fact]
    public async Task The_catalog_holds_no_model_until_a_provider_lists_it()
    {
        // No key of the service, and no key of a user: nobody is asked, so nothing is known.
        using var application = await new CatalogApplication().StartedAsync();

        Assert.Empty(application.Providers.Asked);
        Assert.Empty(StoredAiModel.All(application.Database));
        Assert.Empty(StoredCatalogSync.All(application.Database));
    }

    [Fact]
    public async Task A_model_is_stored_with_what_its_provider_says_about_it_and_when_it_was_seen()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists
        {
            // One that the provider says everything about, and one that it only names.
            Answer = (_, _) => StandInModelLists.Listed(Haiku, StandInModelLists.Model("claude-next")),
        };
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();

        var models = StoredAiModel.All(application.Database);

        Assert.Equal(["claude-haiku-4-5", "claude-next"], models.Select(model => model.Identifier));
        Assert.All(models, model => Assert.Equal(("claude", "Active", 0, Start, Start), Seen(model)));

        // The name, the limits, and the dates, as the provider said them.
        Assert.Equal(Haiku, Said(models[0]));

        // What the provider did not say is unknown: empty, and not a guess.
        var next = models[1];
        Assert.Null(next.DisplayName);
        Assert.Null(next.ContextTokens);
        Assert.Null(next.OutputTokens);
        Assert.Null(next.ReleasedAt);
        Assert.Null(next.DeprecatedAt);
        Assert.Null(next.RetiresAt);

        // The provider that the service has a key for was asked, once, with that key.
        Assert.Equal([new AskedList("claude", ClaudeKey)], application.Providers.Asked);
    }

    [Fact]
    public async Task A_model_is_stored_once_and_changed_when_its_provider_says_something_else()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists { Answer = (_, _) => StandInModelLists.Listed(Opus, Haiku) };
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();
        var first = StoredAiModel.All(application.Database);

        // An hour on, the provider lists the same two. One has another name and a larger
        // context, and is now to be retired. A third is new.
        var retires = new DateTimeOffset(2027, 6, 1, 0, 0, 0, TimeSpan.Zero);
        var legacy = Opus with { DisplayName = "Claude Opus 5.5 (legacy)", ContextTokens = 2_000_000, RetiresAt = retires };
        providers.Answer = (_, _) => StandInModelLists.Listed(
            legacy,
            Haiku,
            StandInModelLists.Model("claude-sonnet-5-5", "Claude Sonnet 5.5"));
        clock.Set(Start.AddHours(1));

        var run = Assert.Single(await application.Catalog.SyncAsync(TestContext.Current.CancellationToken));

        Assert.Equal((1, 1, 0), (run.Added, run.Changed, run.Unavailable));

        var models = StoredAiModel.All(application.Database);
        Assert.Equal(["claude-haiku-4-5", "claude-opus-5-5", "claude-sonnet-5-5"], models.Select(model => model.Identifier));

        // The row of a model that was there is the same row, with what is said now, and it was
        // first seen when it was.
        var (haiku, opus, sonnet) = (models[0], models[1], models[2]);
        Assert.Equal(first.Single(model => model.Identifier == "claude-opus-5-5").Id, opus.Id);
        Assert.Equal(legacy, Said(opus));
        Assert.Equal((Start, Start.AddHours(1)), (opus.FirstSeenAt, opus.LastSeenAt));

        // One that the provider says the same about was seen again, and nothing else.
        Assert.Equal(first.Single(model => model.Identifier == "claude-haiku-4-5") with { LastSeenAt = Start.AddHours(1) }, haiku);
        Assert.Equal((Start.AddHours(1), Start.AddHours(1)), (sonnet.FirstSeenAt, sonnet.LastSeenAt));

        // A sync that finds what is there changes nothing, and counts nothing.
        run = Assert.Single(await application.Catalog.SyncAsync(TestContext.Current.CancellationToken));

        Assert.Equal((0, 0, 0), (run.Added, run.Changed, run.Unavailable));
        Assert.Equal(models, StoredAiModel.All(application.Database));
    }

    [Fact]
    public async Task A_model_that_the_list_lacks_is_marked_unavailable_after_the_syncs_it_may_miss_and_is_never_deleted()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists { Answer = (_, _) => StandInModelLists.Listed(Opus, Haiku) };
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();

        // From now on the provider lists one of the two. The job syncs every 12 hours.
        providers.Answer = (_, _) => StandInModelLists.Listed(Opus);

        for (var missed = 1; missed <= 2; missed++)
        {
            await NextScheduledSyncAsync(application, clock, sync: missed + 1);

            // Missed, and still active: it may miss 3.
            var missing = StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5");
            Assert.Equal(("claude", "Active", missed, Start, Start), Seen(missing));
            Assert.Equal(0, StoredCatalogSync.Of(application.Database, "claude")[^1].Unavailable);
        }

        // The third sync that lacks it marks it, and counts it.
        await NextScheduledSyncAsync(application, clock, sync: 4);

        var gone = StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5");
        Assert.Equal(("claude", "Unavailable", 3, Start, Start), Seen(gone));
        Assert.Equal((0, 0, 1), Counts(StoredCatalogSync.Of(application.Database, "claude")[^1]));

        // The model that is listed is untouched by all of it.
        var listed = StoredAiModel.Of(application.Database, "claude", "claude-opus-5-5");
        Assert.Equal(("claude", "Active", 0, Start, Start + (3 * Interval)), Seen(listed));

        // The log names the model that is gone.
        var said = Assert.Single(application.CatalogEvents(), written => written.Text("Model") == "claude-haiku-4-5");
        Assert.Equal(("Information", "claude"), (said.Level, said.Text("Provider")));

        // It stays in the catalog as it is, with what was known about it, however many syncs
        // follow, and is counted once: when it was marked.
        await NextScheduledSyncAsync(application, clock, sync: 5);

        Assert.Equal(gone with { MissedSyncs = 4 }, StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5"));
        Assert.Equal((0, 0, 0), Counts(StoredCatalogSync.Of(application.Database, "claude")[^1]));
        Assert.Equal(2, StoredAiModel.All(application.Database).Count);
    }

    [Fact]
    public async Task With_the_services_key_the_syncs_alone_count_however_closely_they_follow_each_other()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists { Answer = (_, _) => StandInModelLists.Listed(Opus, Haiku) };
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();

        // The provider stops listing a model, and a sync is asked for three times within the hour.
        providers.Answer = (_, _) => StandInModelLists.Listed(Opus);

        foreach (var (minutes, status, unavailable) in new[] { (10, "Active", 0), (20, "Active", 0), (30, "Unavailable", 1) })
        {
            clock.Set(Start.AddMinutes(minutes));
            var run = Assert.Single(await application.Catalog.SyncAsync(TestContext.Current.CancellationToken));

            // Every list is the view of the same key, so the third that lacks the model marks it.
            Assert.Equal(unavailable, run.Unavailable);
            Assert.Equal(status, StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5").Status);
        }
    }

    [Fact]
    public async Task With_the_keys_of_users_a_model_is_not_marked_before_no_key_has_listed_it_for_long_enough()
    {
        // No key of the service: the catalog of Claude is refreshed with the keys of users, as
        // often as they are validated. One user's key sees both models, another's sees one.
        const string wide = "the-key-of-a-user-who-sees-both";
        const string narrow = "the-key-of-a-user-who-sees-one";

        var clock = new TestClock(Start);
        var providers = new StandInModelLists
        {
            Answer = (_, key) => key == wide ? StandInModelLists.Listed(Opus, Haiku) : StandInModelLists.Listed(Opus),
        };
        using var application = await new CatalogApplication(clock, providers: providers).StartedAsync();

        await application.Catalog.KeyValidatedAsync(Claude, wide, TestContext.Current.CancellationToken);

        // The narrow key is validated five times within an hour: more syncs than a model may miss.
        for (var minutes = 10; minutes <= 50; minutes += 10)
        {
            clock.Set(Start.AddMinutes(minutes));
            await application.Catalog.KeyValidatedAsync(Claude, narrow, TestContext.Current.CancellationToken);
        }

        Assert.Equal(("claude", "Active", 5, Start, Start), Seen(StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5")));

        // The wide key is checked daily, an hour later each day. Its check of the first day and
        // of the second give no list. The narrow key goes on being validated, and the model stays.
        foreach (var hours in new[] { 25, 50, 74 })
        {
            clock.Set(Start.AddHours(hours));
            await application.Catalog.KeyValidatedAsync(Claude, narrow, TestContext.Current.CancellationToken);
        }

        Assert.Equal(("claude", "Active", 8, Start, Start), Seen(StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5")));

        // On the third day the wide key lists it again. The model was seen, and was never gone.
        clock.Set(Start.AddHours(75));
        await application.Catalog.KeyValidatedAsync(Claude, wide, TestContext.Current.CancellationToken);

        Assert.Equal(
            ("claude", "Active", 0, Start, Start.AddHours(75)),
            Seen(StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5")));

        // From then on only the narrow key is left. Just short of three and a half days without
        // the model, it is still active.
        foreach (var hours in new[] { 100, 125, 150, 158.9 })
        {
            clock.Set(Start.AddHours(hours));
            await application.Catalog.KeyValidatedAsync(Claude, narrow, TestContext.Current.CancellationToken);
        }

        Assert.Equal(
            ("claude", "Active", 4, Start, Start.AddHours(75)),
            Seen(StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5")));

        // At three and a half days it is marked: no key has listed it through three daily checks.
        clock.Set(Start.AddHours(75 + 84));
        await application.Catalog.KeyValidatedAsync(Claude, narrow, TestContext.Current.CancellationToken);

        Assert.Equal(
            ("claude", "Unavailable", 5, Start, Start.AddHours(75)),
            Seen(StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5")));
        Assert.Equal((0, 0, 1), Counts(StoredCatalogSync.Of(application.Database, "claude")[^1]));
    }

    [Fact]
    public async Task A_sync_stores_after_another_sync_of_its_provider_and_gives_up_when_its_time_runs_out()
    {
        // A clock that shows which limit the sync was given, and lets it run out at once.
        var clock = new TimerClock();
        var providers = new StandInModelLists { Answer = (_, _) => StandInModelLists.Listed(Opus) };
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();
        var before = StoredAiModel.All(application.Database);

        // Another sync of the provider, as far as the database can tell: a transaction that holds
        // the lock on the provider's row, which a sync takes before it stores.
        using var other = application.Database.Open();
        var storing = other.BeginTransaction();
        Lock(other, storing);

        // The provider lists a model more. The sync has the list, and waits to store it.
        providers.Answer = (_, _) => StandInModelLists.Listed(Opus, Haiku);
        var waiting = application.Catalog.SyncAsync(TestContext.Current.CancellationToken);
        await Wait.UntilAsync(() => WaitingForALock(application) == 1, "the sync waiting for the other one");

        Assert.False(waiting.IsCompleted);
        Assert.Equal(before, StoredAiModel.All(application.Database));

        // The other one ends, and the sync stores what it listed.
        storing.Commit();
        var stored = Assert.Single(await waiting);

        Assert.Equal((Ecnanib.Catalog.CatalogSyncResult.Succeeded, 1), (stored.Result, stored.Added));
        Assert.Equal(2, StoredAiModel.All(application.Database).Count);

        // The next sync waits behind one that does not end. It has 55 seconds in all, so that it
        // finishes within a minute (NFR-PRF-4).
        storing = other.BeginTransaction();
        Lock(other, storing);
        providers.Answer = (_, _) => StandInModelLists.Listed(Opus, Haiku, StandInModelLists.Model("claude-next"));

        waiting = application.Catalog.SyncAsync(TestContext.Current.CancellationToken);
        await Wait.UntilAsync(() => WaitingForALock(application) == 1, "the sync waiting for the one that does not end");
        Assert.Contains(TimeSpan.FromSeconds(55), clock.Timers);

        // When they run out, it gives up: nothing of the list is stored, and the sync says why.
        clock.RunOut(TimeSpan.FromSeconds(55));
        var givenUp = Assert.Single(await waiting);

        Assert.Equal(Ecnanib.Catalog.CatalogSyncResult.Failed, givenUp.Result);
        Assert.Equal(Ecnanib.Catalog.CatalogSyncFailure.TimedOut, givenUp.Failure);

        storing.Rollback();
        Assert.Equal(2, StoredAiModel.All(application.Database).Count);
        Assert.Equal(("Failed", "TimedOut"), (StoredCatalogSync.All(application.Database)[^1].Result, StoredCatalogSync.All(application.Database)[^1].Failure));

        static void Lock(Npgsql.NpgsqlConnection connection, Npgsql.NpgsqlTransaction transaction)
        {
            using var command = new Npgsql.NpgsqlCommand(
                "SELECT code FROM ai_providers WHERE code = 'claude' FOR NO KEY UPDATE", connection, transaction);
            command.ExecuteScalar();
        }

        static long WaitingForALock(CatalogApplication application) =>
            application.Database.Scalar<long>(
                "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'");
    }

    [Fact]
    public async Task A_model_that_reappears_is_active_again()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists { Answer = (_, _) => StandInModelLists.Listed(Opus, Haiku) };
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();

        providers.Answer = (_, _) => StandInModelLists.Listed(Opus);
        for (var sync = 2; sync <= 4; sync++)
        {
            await NextScheduledSyncAsync(application, clock, sync);
        }

        var gone = StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5");
        Assert.Equal("Unavailable", gone.Status);

        // The provider lists it again.
        providers.Answer = (_, _) => StandInModelLists.Listed(Opus, Haiku);
        await NextScheduledSyncAsync(application, clock, sync: 5);

        // The same row, active, seen now, and counted as changed: nothing about it was lost.
        var back = StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5");
        Assert.Equal(gone with { Status = "Active", MissedSyncs = 0, LastSeenAt = Start + (4 * Interval) }, back);
        Assert.Equal((0, 1, 0), Counts(StoredCatalogSync.Of(application.Database, "claude")[^1]));
    }

    [Theory]
    [InlineData(AiModelListOutcome.AuthenticationFailed, "KeyRefused")]
    [InlineData(AiModelListOutcome.TimedOut, "TimedOut")]
    [InlineData(AiModelListOutcome.Failed, "NoList")]
    public async Task A_sync_that_fails_for_one_provider_leaves_its_catalog_as_it_was_and_the_others_alone(
        AiModelListOutcome outcome, string failure)
    {
        // The service has a key for two providers, and both list their models at the start.
        var clock = new TestClock(Start);
        var providers = new StandInModelLists();
        using var application = await new CatalogApplication(
            clock, providers: providers, settings: file => file.WithCatalogKey().With("AiProviders:Gemini:CatalogKey", GeminiKey))
            .StartedAsync();
        var before = StoredAiModel.Of(application.Database, "claude");

        // An hour on, one of them gives no list. The other lists a model more.
        providers.Answer = (provider, _) => provider == "claude"
            ? StandInModelLists.Ended(outcome)
            : StandInModelLists.Listed(
                StandInModelLists.Model("gemini-test-model"),
                StandInModelLists.Model("gemini-test-model-mini"),
                StandInModelLists.Model("gemini-test-model-new"));
        clock.Set(Start.AddHours(1));

        var runs = await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);

        // What was asked for comes back for both, and neither failed the other.
        var failed = Assert.Single(runs, run => run.Provider == Claude);
        Assert.Equal((CatalogSyncResult.Failed, failure), (failed.Result, failed.Failure?.ToString()));
        var synced = Assert.Single(runs, run => run.Provider == new AiProviderCode("gemini"));
        Assert.Equal((CatalogSyncResult.Succeeded, 1), (synced.Result, synced.Added));
        Assert.Null(synced.Failure);

        // The catalog of the one that failed is as it was: no model changed, and none was missed.
        Assert.Equal(before, StoredAiModel.Of(application.Database, "claude"));
        Assert.Equal(3, StoredAiModel.Of(application.Database, "gemini").Count);
        Assert.All(StoredAiModel.Of(application.Database, "gemini"), model => Assert.Equal(Start.AddHours(1), model.LastSeenAt));

        // The failure is recorded, with why, in a word of the application's own.
        Assert.Equal(
            new StoredCatalogSync("claude", "OnDemand", Start.AddHours(1), Start.AddHours(1), "Failed", failure, 0, 0, 0),
            StoredCatalogSync.Of(application.Database, "claude")[^1]);

        // And it is in the log once, as a warning that names the provider.
        var warning = Assert.Single(application.CatalogEvents(), written => written.Level is "Warning" or "Error");
        Assert.Equal(("Warning", "claude", failure), (warning.Level, warning.Text("Provider"), warning.Text("Failure")));
    }

    [Fact]
    public async Task A_list_that_cannot_be_stored_leaves_nothing_of_itself_behind_but_the_failed_sync()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists { Answer = (_, _) => StandInModelLists.Listed(Opus) };
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();
        var before = StoredAiModel.All(application.Database);

        // A list that names one model twice, which the gateway never hands on: the second cannot
        // be stored, because a model is stored once.
        providers.Answer = (_, _) => StandInModelLists.Listed(
            Opus with { DisplayName = "Another name" },
            StandInModelLists.Model("claude-twice"),
            StandInModelLists.Model("claude-twice"));
        clock.Set(Start.AddHours(1));

        var run = Assert.Single(await application.Catalog.SyncAsync(TestContext.Current.CancellationToken));

        // Asking did not fail. The sync did, and nothing of the list is in the catalog: not the
        // model that could have been stored, and not the new name.
        Assert.Equal(CatalogSyncResult.Failed, run.Result);
        Assert.Equal(CatalogSyncFailure.Error, run.Failure);
        Assert.Equal(before, StoredAiModel.All(application.Database));
        Assert.Equal(
            new StoredCatalogSync("claude", "OnDemand", Start.AddHours(1), Start.AddHours(1), "Failed", "Error", 0, 0, 0),
            StoredCatalogSync.Of(application.Database, "claude")[^1]);

        // Why is in the log, and not in the row.
        var error = Assert.Single(application.CatalogEvents(), written => written.Level == "Error");
        Assert.Equal("claude", error.Text("Provider"));
        Assert.NotNull(error.Exception);
    }

    [Fact]
    public async Task Every_sync_records_its_time_its_result_and_its_counts()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists { Answer = (_, _) => StandInModelLists.Listed(Opus, Haiku) };
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();

        providers.Answer = (_, _) => StandInModelLists.Listed(Haiku with { DisplayName = "Claude Haiku" }, StandInModelLists.Model("claude-next"));
        clock.Set(Start.AddMinutes(30));
        await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);

        providers.Answer = (_, _) => StandInModelLists.Ended(AiModelListOutcome.Failed);
        clock.Set(Start.AddMinutes(40));
        await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);

        Assert.Equal(
            [
                new StoredCatalogSync("claude", "Scheduled", Start, Start, "Succeeded", null, Added: 2, Changed: 0, Unavailable: 0),
                new StoredCatalogSync(
                    "claude", "OnDemand", Start.AddMinutes(30), Start.AddMinutes(30), "Succeeded", null, Added: 1, Changed: 1, Unavailable: 0),
                new StoredCatalogSync(
                    "claude", "OnDemand", Start.AddMinutes(40), Start.AddMinutes(40), "Failed", "NoList", Added: 0, Changed: 0, Unavailable: 0),
            ],
            StoredCatalogSync.All(application.Database));

        // A sync that worked says so in the log, with what it counted.
        var synced = application.CatalogEvents().Where(written => written.Level == "Information" && written.Has("Added")).ToList();
        Assert.Equal(
            ["claude 2 2 0 0", "claude 2 1 1 0"],
            synced.Select(written =>
                $"{written.Text("Provider")} {written["ModelCount"].GetInt32()} {written["Added"].GetInt32()} " +
                $"{written["Changed"].GetInt32()} {written["Unavailable"].GetInt32()}"));
    }

    [Fact]
    public async Task The_status_says_the_latest_sync_of_every_provider_and_the_latest_one_that_succeeded()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists { Answer = (_, _) => StandInModelLists.Listed(Opus, Haiku) };
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();

        // What an operator status screen shows (FR-OPS-2): every provider of the application, by
        // its code, also the ones that were never synced.
        var status = await application.Catalog.StatusAsync(TestContext.Current.CancellationToken);

        Assert.Equal(
            [("claude", "Claude", true), ("gemini", "Gemini", false), ("gpt", "GPT", false), ("grok", "Grok", false)],
            status.Select(provider => (provider.Provider.Value, provider.ProviderName, provider.HasCatalogKey)));

        // The sync of the start succeeded, so it is both the latest and what the catalog holds.
        var claude = status[0];
        Assert.NotNull(claude.Latest);
        Assert.Same(claude.Latest, claude.LatestSucceeded);
        Assert.Equal(
            (CatalogSyncCause.Scheduled, CatalogSyncResult.Succeeded, Start, Start, 2, 0, 0),
            (claude.Latest.Cause, claude.Latest.Result, claude.Latest.StartedAt, claude.Latest.FinishedAt, claude.Latest.Added,
                claude.Latest.Changed, claude.Latest.Unavailable));
        Assert.Null(claude.Latest.Failure);

        // A provider that the file holds no key for is synced when it takes the key of a user,
        // and none has: it has no sync.
        Assert.All(status.Skip(1), provider => Assert.Equal((null, null), (provider.Latest, provider.LatestSucceeded)));

        // Half an hour on, a sync fails. It is the latest, and the one before it is what the
        // catalog still holds.
        providers.Answer = (_, _) => StandInModelLists.Ended(AiModelListOutcome.TimedOut);
        clock.Set(Start.AddMinutes(30));
        await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);

        claude = (await application.Catalog.StatusAsync(TestContext.Current.CancellationToken))[0];

        Assert.Equal(
            (CatalogSyncCause.OnDemand, CatalogSyncResult.Failed, CatalogSyncFailure.TimedOut, Start.AddMinutes(30)),
            (claude.Latest!.Cause, claude.Latest.Result, claude.Latest.Failure, claude.Latest.StartedAt));
        Assert.Equal(
            (CatalogSyncCause.Scheduled, CatalogSyncResult.Succeeded, Start),
            (claude.LatestSucceeded!.Cause, claude.LatestSucceeded.Result, claude.LatestSucceeded.StartedAt));

        // It read the syncs that are recorded, and asked no provider: the two syncs did.
        Assert.Equal(2, providers.Asked.Count);
    }

    [Fact]
    public async Task The_status_says_a_key_for_a_provider_whose_models_the_application_cannot_list_as_none()
    {
        // The file holds a key for Claude, and the application has no way to list its models:
        // nothing is synced with it, so the status does not say that something is.
        var providers = new StandInModelLists { Providers = [new AiProviderCode("gemini")] };
        using var application = await WithAKeyForClaude(new TestClock(Start), providers).StartedAsync();

        var status = await application.Catalog.StatusAsync(TestContext.Current.CancellationToken);

        Assert.All(status, provider => Assert.False(provider.HasCatalogKey, $"{provider.Provider} is said to be synced with a key of the service."));
        Assert.Empty(providers.Asked);
    }

    [Fact]
    public async Task The_catalog_says_of_each_model_when_it_was_first_seen_and_how_many_syncs_it_has_missed()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists { Answer = (_, _) => StandInModelLists.Listed(Opus, Haiku) };
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();

        // An hour on, the provider lists one of the two, and one that is new.
        providers.Answer = (_, _) => StandInModelLists.Listed(Opus, StandInModelLists.Model("claude-next"));
        clock.Set(Start.AddHours(1));
        await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);

        // The catalog as a screen lists it says both of each model, as its row holds them
        // (FR-CAT-4, FR-CAT-5): the one that the list lacks has missed a sync, and is active
        // still, because it may miss 3.
        var claude = (await application.Models.ListAsync(TestContext.Current.CancellationToken)).Single(catalog => catalog.Provider == Claude);

        Assert.Equal(
            [
                ("claude-haiku-4-5", AiModelStatus.Active, Start, Start, 1),
                ("claude-next", AiModelStatus.Active, Start.AddHours(1), Start.AddHours(1), 0),
                ("claude-opus-5-5", AiModelStatus.Active, Start, Start.AddHours(1), 0),
            ],
            claude.Models.Select(model => (model.Identifier, model.Status, model.FirstSeenAt, model.LastSeenAt, model.MissedSyncs)));

        // A model that is asked for by its id says the same.
        foreach (var model in claude.Models)
        {
            Assert.Equal(model, await application.Models.FindAsync(model.Id, TestContext.Current.CancellationToken));
        }
    }

    [Fact]
    public async Task The_providers_that_are_synced_together_are_one_batch_and_a_sync_with_the_key_of_a_user_is_a_batch_of_its_own()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists();
        using var application = await WithKeysForClaudeAndGemini(clock, providers).StartedAsync();

        // The sync of the start, on the schedule: both providers, under one id.
        var scheduled = StoredCatalogSync.Batches(application.Database);

        Assert.Equal([("claude", "Scheduled"), ("gemini", "Scheduled")], scheduled.Select(sync => (sync.Provider, sync.Cause)));
        Assert.NotNull(scheduled[0].BatchId);
        Assert.Equal(scheduled[0].BatchId, scheduled[1].BatchId);

        // A sync on demand is another batch. One of its providers fails, and the row of the
        // sync that failed carries the batch as the other does. What the sync answers with
        // says it too.
        providers.Answer = (provider, _) => provider == "claude"
            ? StandInModelLists.Ended(AiModelListOutcome.Failed)
            : StandInModelLists.Listed(StandInModelLists.Model("gemini-test-model"));
        clock.Set(Start.AddMinutes(10));

        var runs = await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);

        Assert.Equal(
            [("claude", CatalogSyncResult.Failed), ("gemini", CatalogSyncResult.Succeeded)],
            runs.OrderBy(run => run.Provider.Value).Select(run => (run.Provider.Value, run.Result)));

        var onDemand = Assert.Single(runs.Select(run => run.BatchId).Distinct());

        Assert.NotNull(onDemand);
        Assert.NotEqual(scheduled[0].BatchId, onDemand);
        Assert.Equal(
            [("claude", "OnDemand", onDemand), ("gemini", "OnDemand", onDemand)], StoredCatalogSync.Batches(application.Database).Skip(2));

        // A provider that the file holds no key for is synced when it takes the key of a user.
        // Each such sync is of that provider alone, and is a batch of its own.
        var gpt = new AiProviderCode("gpt");
        providers.Answer = (provider, _) => StandInModelLists.Listed(StandInModelLists.Model($"{provider}-test-model"));

        clock.Set(Start.AddMinutes(20));
        await application.Catalog.KeyValidatedAsync(gpt, "the-key-of-a-user", TestContext.Current.CancellationToken);
        clock.Set(Start.AddMinutes(30));
        await application.Catalog.KeyValidatedAsync(gpt, "the-key-of-another-user", TestContext.Current.CancellationToken);

        var all = StoredCatalogSync.Batches(application.Database);

        Assert.Equal([("gpt", "KeyValidated"), ("gpt", "KeyValidated")], all.Skip(4).Select(sync => (sync.Provider, sync.Cause)));
        Assert.All(all, sync => Assert.NotNull(sync.BatchId));
        Assert.Equal(4, all.Select(sync => sync.BatchId).Distinct().Count());
    }

    [Fact]
    public async Task The_history_says_the_newest_batches_first_each_with_the_sync_of_every_provider_that_it_synced()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists();
        using var application = await WithKeysForClaudeAndGemini(clock, providers).StartedAsync();

        // Two syncs from before the syncs said their batch, a day ago and a minute apart: rows
        // that say none.
        var day = Start.AddDays(-1);
        var oldClaude = Guid.CreateVersion7();
        var oldGemini = Guid.CreateVersion7();
        Record(application, oldClaude, "claude", "Scheduled", day, batchId: null);
        Record(application, oldGemini, "gemini", "Scheduled", day.AddMinutes(1), batchId: null);

        // Ten minutes after the start a sync on demand, in which one provider fails. And after
        // twenty a sync with the key of a user, of a provider that the file holds no key for.
        providers.Answer = (provider, _) => provider == "claude"
            ? StandInModelLists.Ended(AiModelListOutcome.TimedOut)
            : StandInModelLists.Listed(StandInModelLists.Model($"{provider}-test-model"));
        clock.Set(Start.AddMinutes(10));
        await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);
        clock.Set(Start.AddMinutes(20));
        await application.Catalog.KeyValidatedAsync(new AiProviderCode("gpt"), "the-key-of-a-user", TestContext.Current.CancellationToken);

        var asked = providers.Asked.Count;

        var history = await application.Catalog.HistoryAsync(10, TestContext.Current.CancellationToken);

        // The batch that started last is first, and each has the sync of every provider that it
        // synced, by the provider's code. A sync that says no batch is a batch of its own.
        Assert.Equal(
            [
                "KeyValidated: gpt Succeeded",
                "OnDemand: claude Failed TimedOut, gemini Succeeded",
                "Scheduled: claude Succeeded, gemini Succeeded",
                "Scheduled: gemini Succeeded",
                "Scheduled: claude Succeeded",
            ],
            history.Select(Said));
        Assert.Equal(
            [Start.AddMinutes(20), Start.AddMinutes(10), Start, day.AddMinutes(1), day], history.Select(batch => batch.StartedAt));

        // A batch is named by the id that its syncs carry, and a sync from before by its own.
        var stored = StoredCatalogSync.Batches(application.Database);

        Assert.Equal(stored[^1].BatchId, history[0].Id);
        Assert.Equal(stored[^2].BatchId, history[1].Id);
        Assert.All(history[1].Runs, run => Assert.Equal(history[1].Id, run.BatchId));
        Assert.Equal((oldGemini, oldClaude), (history[3].Id, history[4].Id));
        Assert.Null(Assert.Single(history[4].Runs).BatchId);

        // The newest alone, as many as are asked for, each still with all of its syncs.
        var newest = await application.Catalog.HistoryAsync(2, TestContext.Current.CancellationToken);

        Assert.Equal(history.Take(2).Select(batch => batch.Id), newest.Select(batch => batch.Id));
        Assert.Equal(history.Take(2).Select(Said), newest.Select(Said));

        // It read the syncs that are recorded, and asked no provider.
        Assert.Equal(asked, providers.Asked.Count);

        await Assert.ThrowsAsync<ArgumentOutOfRangeException>(() => application.Catalog.HistoryAsync(0, TestContext.Current.CancellationToken));
    }

    [Fact]
    public async Task A_batch_of_the_history_has_all_of_its_syncs_also_where_another_batch_ran_at_the_same_time()
    {
        // No key of the service, so the application records no sync of its own.
        using var application = await new CatalogApplication(new TestClock(Start)).StartedAsync();

        // Two batches that ran at once, as a sync on demand runs beside the one of the schedule:
        // the one that started first asked its second provider last.
        var first = Guid.CreateVersion7();
        var second = Guid.CreateVersion7();
        Record(application, Guid.CreateVersion7(), "claude", "Scheduled", Start, first);
        Record(application, Guid.CreateVersion7(), "claude", "OnDemand", Start.AddSeconds(1), second);
        Record(application, Guid.CreateVersion7(), "gemini", "Scheduled", Start.AddSeconds(2), first);

        // The newest batch is the one whose sync started last. Its other sync is not the newest
        // of its provider, and is with it all the same.
        var newest = Assert.Single(await application.Catalog.HistoryAsync(1, TestContext.Current.CancellationToken));

        Assert.Equal((first, CatalogSyncCause.Scheduled, Start), (newest.Id, newest.Cause, newest.StartedAt));
        Assert.Equal("Scheduled: claude Succeeded, gemini Succeeded", Said(newest));

        Assert.Equal(
            ["Scheduled: claude Succeeded, gemini Succeeded", "OnDemand: claude Succeeded"],
            (await application.Catalog.HistoryAsync(5, TestContext.Current.CancellationToken)).Select(Said));
    }

    [Fact]
    public async Task A_sync_that_is_started_says_where_each_provider_stands_as_it_starts_and_as_it_ends()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists();
        using var application = await WithKeysForClaudeAndGemini(clock, providers).StartedAsync();

        // Nothing is under way once the sync of the start is over.
        Assert.Null(application.Catalog.UnderWay());

        // From now on each provider answers when the test lets it.
        var claude = new TaskCompletionSource<AiModelList>(TaskCreationOptions.RunContinuationsAsynchronously);
        var gemini = new TaskCompletionSource<AiModelList>(TaskCreationOptions.RunContinuationsAsynchronously);
        providers.AnswerInTime = (provider, _, givenUp) => (provider == "claude" ? claude : gemini).Task.WaitAsync(givenUp);
        var asked = providers.Asked.Count;
        clock.Set(Start.AddMinutes(10));

        // Starting answers at once, with the batch, while no provider has answered.
        var batch = await application.Catalog.StartAsync(TestContext.Current.CancellationToken);

        Assert.NotNull(batch);

        // Every provider of the application is in what is under way, by its code. The ones that
        // the file holds a key for wait for their sync or are in it, and the others are not
        // synced with this batch.
        var began = application.Catalog.UnderWay();

        Assert.NotNull(began);
        Assert.Equal((batch, Start.AddMinutes(10)), (began.BatchId, began.StartedAt));
        Assert.Equal(["claude", "gemini", "gpt", "grok"], began.Providers.Select(provider => provider.Provider.Value));
        Assert.All(
            began.Providers.Take(2), provider => Assert.Contains(provider.State, new[] { ProviderSyncState.Waiting, ProviderSyncState.Syncing }));
        Assert.All(began.Providers.Skip(2), provider => Assert.Equal(ProviderSyncState.NotSynced, provider.State));

        // Both are asked at the same time, and each is in its sync while it is.
        await Wait.UntilAsync(() => providers.Asked.Count == asked + 2, "both providers being asked for their models");

        var asking = application.Catalog.UnderWay();

        Assert.Equal("claude Syncing, gemini Syncing, gpt NotSynced, grok NotSynced", Stands(asking));

        // One provider lists its models. Its sync is over, and the other's is not.
        claude.SetResult(StandInModelLists.Listed(Opus));
        await Wait.UntilAsync(
            () => Stands(application.Catalog.UnderWay()) == "claude Succeeded, gemini Syncing, gpt NotSynced, grok NotSynced",
            "the sync of the first provider ending");

        // What was read before is as it was read: a copy, which no later change reaches.
        Assert.Equal("claude Syncing, gemini Syncing, gpt NotSynced, grok NotSynced", Stands(asking));

        // The history has the batch already, with the sync that is over.
        var underWay = Assert.Single(await application.Catalog.HistoryAsync(1, TestContext.Current.CancellationToken));

        Assert.Equal((batch.Value, "OnDemand: claude Succeeded"), (underWay.Id, Said(underWay)));

        // The other gives no list. Its sync failed, and with it the batch is over: nothing is
        // under way, and the history says how each ended.
        gemini.SetResult(StandInModelLists.Ended(AiModelListOutcome.Failed));
        await Wait.UntilAsync(() => application.Catalog.UnderWay() is null, "the batch ending");

        var over = Assert.Single(await application.Catalog.HistoryAsync(1, TestContext.Current.CancellationToken));

        Assert.Equal((batch.Value, "OnDemand: claude Succeeded, gemini Failed NoList"), (over.Id, Said(over)));
        Assert.Equal(Start.AddMinutes(10), over.StartedAt);
    }

    [Fact]
    public async Task One_sync_is_started_at_a_time_and_none_beside_a_sync_that_something_waits_for()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists();
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();

        var answer = new TaskCompletionSource<AiModelList>(TaskCreationOptions.RunContinuationsAsynchronously);
        providers.AnswerInTime = (_, _, givenUp) => answer.Task.WaitAsync(givenUp);

        // A sync is started. While it is under way, nothing more is started: whoever asks is
        // answered with nothing, and no provider is asked a second time.
        var first = await application.Catalog.StartAsync(TestContext.Current.CancellationToken);

        Assert.NotNull(first);
        await Wait.UntilAsync(() => providers.Asked.Count == 2, "the provider being asked for its models");

        Assert.Null(await application.Catalog.StartAsync(TestContext.Current.CancellationToken));
        Assert.Null(await application.Catalog.StartAsync(TestContext.Current.CancellationToken));
        Assert.Equal(first, application.Catalog.UnderWay()?.BatchId);
        Assert.Equal(2, providers.Asked.Count);

        // Once it is over, another can be started, which is another batch.
        answer.SetResult(StandInModelLists.Listed(Opus));
        await Wait.UntilAsync(() => application.Catalog.UnderWay() is null, "the first sync ending");

        answer = new TaskCompletionSource<AiModelList>(TaskCreationOptions.RunContinuationsAsynchronously);

        var second = await application.Catalog.StartAsync(TestContext.Current.CancellationToken);

        Assert.NotNull(second);
        Assert.NotEqual(first, second);

        answer.SetResult(StandInModelLists.Listed(Opus));
        await Wait.UntilAsync(() => application.Catalog.UnderWay() is null, "the second sync ending");

        // A sync that something waits for, as the job waits for the one of the schedule, is
        // under way as well while it runs, and nothing is started beside it.
        answer = new TaskCompletionSource<AiModelList>(TaskCreationOptions.RunContinuationsAsynchronously);

        var waitedFor = application.Catalog.SyncAsync(TestContext.Current.CancellationToken);
        await Wait.UntilAsync(() => providers.Asked.Count == 4, "the provider being asked for its models once more");

        Assert.Equal("claude Syncing, gemini NotSynced, gpt NotSynced, grok NotSynced", Stands(application.Catalog.UnderWay()));
        Assert.Null(await application.Catalog.StartAsync(TestContext.Current.CancellationToken));

        answer.SetResult(StandInModelLists.Listed(Opus));
        var run = Assert.Single(await waitedFor);

        Assert.Equal(CatalogSyncResult.Succeeded, run.Result);
        Assert.Null(application.Catalog.UnderWay());

        // Three batches on demand, after the one of the start, and each sync is in its own.
        Assert.Equal(
            [null, first, second, run.BatchId],
            StoredCatalogSync.Batches(application.Database).Select(sync => sync.Cause == "OnDemand" ? sync.BatchId : null));
    }

    [Fact]
    public async Task A_sync_that_was_started_ends_with_the_application_and_the_log_says_so()
    {
        var clock = new TestClock(Start);
        var providers = new StandInModelLists();
        using var application = await WithAKeyForClaude(clock, providers).StartedAsync();
        var before = StoredAiModel.All(application.Database);

        // The provider does not answer, until whoever asks gives up.
        var givenUp = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        providers.AnswerInTime = async (_, _, cancelled) =>
        {
            try
            {
                await Task.Delay(Timeout.InfiniteTimeSpan, cancelled);
            }
            catch (OperationCanceledException)
            {
                givenUp.TrySetResult();

                throw;
            }

            return StandInModelLists.Listed(Opus);
        };

        // Nothing waits for the sync: it was started, and is under way. What syncs is asked of
        // the application once, here: an application that has stopped hands out nothing more.
        var catalog = application.Catalog;
        var batch = await catalog.StartAsync(TestContext.Current.CancellationToken);

        Assert.NotNull(batch);
        await Wait.UntilAsync(() => providers.Asked.Count == 2, "the provider being asked for its models");

        // The application begins to stop. The sync is given up with it, and is under way no more.
        application.BeginStopping();

        await givenUp.Task.WaitAsync(TimeSpan.FromSeconds(30), TestContext.Current.CancellationToken);
        await Wait.UntilAsync(() => catalog.UnderWay() is null, "the sync ending with the application");
        await Wait.UntilAsync(
            () => application.CatalogEvents().Any(written => written.Template == StoppedTemplate), "the log saying that the sync was stopped");

        // What awaited it says so, once, and as no failure: the batch, and nothing of a key.
        var said = Assert.Single(application.CatalogEvents(), written => written.Template == StoppedTemplate);

        Assert.Equal(("Information", batch.ToString()), (said.Level, said.Text("BatchId")));
        Assert.DoesNotContain(application.CatalogEvents(), written => written.Level is "Warning" or "Error");
        Assert.DoesNotContain(ClaudeKey, application.LogText());

        // The catalog is as it was, and no sync is recorded for a provider that was not synced.
        Assert.Equal(before, StoredAiModel.All(application.Database));
        Assert.Single(StoredCatalogSync.All(application.Database));
    }

    [Fact]
    public async Task Without_a_key_of_the_service_nothing_is_started_and_nothing_is_under_way()
    {
        using var application = await new CatalogApplication(new TestClock(Start)).StartedAsync();

        // There is nothing to sync on demand: nothing is started, and nobody is asked.
        Assert.Null(await application.Catalog.StartAsync(TestContext.Current.CancellationToken));
        Assert.Null(application.Catalog.UnderWay());
        Assert.Empty(await application.Catalog.HistoryAsync(5, TestContext.Current.CancellationToken));
        Assert.Empty(application.Providers.Asked);
    }

    /// <summary>The application with a key of the service for the models of Claude, and of no other provider.</summary>
    private static CatalogApplication WithAKeyForClaude(TimeProvider clock, StandInModelLists providers) =>
        new(clock, providers: providers, settings: file => file.WithCatalogKey());

    /// <summary>The application with a key of the service for the models of Claude and of Gemini, and of no other provider.</summary>
    private static CatalogApplication WithKeysForClaudeAndGemini(TimeProvider clock, StandInModelLists providers) =>
        new(clock, providers: providers, settings: file => file.WithCatalogKey().With("AiProviders:Gemini:CatalogKey", GeminiKey));

    /// <summary>
    /// Writes the row of a sync that succeeded, as a sync that was recorded at another time
    /// left it: with a batch, or with none, as a sync from before the syncs said their batch.
    /// </summary>
    private static void Record(
        CatalogApplication application, Guid id, string provider, string cause, DateTimeOffset startedAt, Guid? batchId) =>
        application.Database.Execute(
            $"""
            INSERT INTO catalog_sync_runs
                (id, provider, cause, started_at, finished_at, result, failure, added, changed, unavailable, batch_id)
            VALUES
                ('{id}', '{provider}', '{cause}', '{startedAt:O}', '{startedAt:O}', 'Succeeded', NULL, 0, 0, 0,
                 {(batchId is { } batch ? $"'{batch}'" : "NULL")})
            """);

    /// <summary>What a batch of the history says: its cause, and how the sync of each of its providers ended, in its order.</summary>
    private static string Said(CatalogSyncBatch batch) =>
        $"{batch.Cause}: " + string.Join(
            ", ",
            batch.Runs.Select(run => run.Failure is { } failure ? $"{run.Provider} {run.Result} {failure}" : $"{run.Provider} {run.Result}"));

    /// <summary>Where the sync of every provider stands, in a sync that is under way, or that none is.</summary>
    private static string Stands(CatalogSyncProgress? progress) =>
        progress is null ? "Nothing is under way" : string.Join(", ", progress.Providers.Select(provider => $"{provider.Provider} {provider.State}"));

    /// <summary>
    /// Lets the next interval pass, and waits for the sync that the job then runs: the sync of
    /// this number, of the provider's syncs since the application first started.
    /// </summary>
    private static async Task NextScheduledSyncAsync(CatalogApplication application, TestClock clock, int sync)
    {
        clock.Set(Start + ((sync - 1) * Interval));

        await Wait.UntilAsync(
            () => StoredCatalogSync.Of(application.Database, "claude").Count == sync, $"sync {sync} of the catalog, on the schedule");

        Assert.Equal(
            ("Scheduled", Start + ((sync - 1) * Interval)),
            (StoredCatalogSync.Of(application.Database, "claude")[^1].Cause, StoredCatalogSync.Of(application.Database, "claude")[^1].StartedAt));
    }

    private static (string Provider, string Status, int MissedSyncs, DateTimeOffset FirstSeenAt, DateTimeOffset LastSeenAt) Seen(
        StoredAiModel model) =>
        (model.Provider, model.Status, model.MissedSyncs, model.FirstSeenAt, model.LastSeenAt);

    /// <summary>What a row of the catalog holds of what a provider says about a model.</summary>
    private static ListedAiModel Said(StoredAiModel model) =>
        new(
            model.Identifier,
            model.DisplayName,
            model.ContextTokens,
            model.OutputTokens,
            model.ReleasedAt,
            model.DeprecatedAt,
            model.RetiresAt);

    private static (int Added, int Changed, int Unavailable) Counts(StoredCatalogSync sync) =>
        (sync.Added, sync.Changed, sync.Unavailable);
}
