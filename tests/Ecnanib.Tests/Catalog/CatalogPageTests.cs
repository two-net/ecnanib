using System.Net;
using System.Text.RegularExpressions;
using AngleSharp.Dom;
using AngleSharp.Html.Parser;
using Ecnanib.Accounts;
using Ecnanib.AiProviderGateway;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.Credentials;
using Ecnanib.Tests.Logging;
using Ecnanib.Tests.Settings;
using Ecnanib.WebUi;

namespace Ecnanib.Tests.Catalog;

/// <summary>
/// A catalog screen lists models by provider with status, metadata, last sync time, and a link
/// to each model's experience record (FR-CAT-10). Metadata that a provider does not expose is
/// shown as not reported, and is not guessed (FR-CAT-4). An operator has the catalog synced
/// from the screen (FR-CAT-2, FR-OPS-4), which says how a sync goes while one is under way, and
/// how the latest syncs ended for each provider (FR-CAT-7).
/// </summary>
/// <remarks>
/// The file of the tests syncs every 12 hours and lets a model miss 3 syncs. It allows the
/// models of Claude that <c>claude-*</c> names, but for those that <c>*-preview</c> names, and no
/// model of another provider, and says of the models of Grok that they can search live. It holds
/// no catalog key: a test that syncs with the service's key adds one. The syncs that a test asks
/// for are within the hour after the start: the schedule adds none of its own before 12 hours
/// have passed, and the session of the user who reads the screen ends after 45 idle minutes.
/// </remarks>
public class CatalogPageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";
    private const string Olive = "olive@example.com";

    private const string CatalogPage = WebUiModule.CatalogPath;
    private const string SyncForm = "start-catalog-sync";
    private const string GeminiKey = "gemini-catalog-key";
    private const string GrokKey = "grok-catalog-key";

    private const string NotSynced = "Not synced yet.";
    private const string NothingMore = "Output limit, release date, deprecation date, and retirement date not reported";
    private const string FirstSeen = "First seen 15 November 2026";

    // What the screen says of when the catalog is synced, where the file holds a key of the service for some providers.
    private const string ScheduledForSome =
        "Sync also runs on a schedule, every 12 hours, for each provider that the service holds a key for. " +
        "The list of any other provider is read again when a user’s key for it is checked.";

    // Between two hours, so that the job that checks the stored keys is not due at the start.
    private static readonly DateTimeOffset Morning = new(2026, 11, 15, 9, 20, 0, TimeSpan.Zero);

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
        deprecatedAt: new DateTimeOffset(2026, 8, 1, 12, 30, 0, TimeSpan.Zero),
        retiresAt: new DateTimeOffset(2027, 2, 1, 0, 0, 0, TimeSpan.Zero));

    [Fact]
    public async Task The_screen_lists_the_models_by_provider_with_status_metadata_and_last_sync_time()
    {
        using var application = new AccountsApplication(
            clock: new TestClock(Morning),
            settings: file => file.WithCatalogKey().With("AiProviders:Gemini:CatalogKey", GeminiKey));
        application.ModelLists.Answer = (provider, _) => provider == "claude"
            ? StandInModelLists.Listed(Opus, Haiku)
            : StandInModelLists.Listed(StandInModelLists.Model("gemini-3-pro", "Gemini 3 Pro", contextTokens: 2_097_152));
        using var client = await SignedInAsync(application);

        var page = CatalogBrowser.Open(await client.PageAsync(CatalogPage));

        // The one heading of the page, with where the list comes from under it.
        Assert.Equal("Model catalog", CatalogBrowser.Said(Assert.Single(page.QuerySelectorAll("h1"))));
        Assert.Equal(
            "This list comes from each provider’s own model-listing interface and is never hard-coded. " +
            "What a provider does not say about a model is shown as not reported, and is never guessed.",
            CatalogBrowser.Said(page.QuerySelector("main .vh .sub")));

        // When the catalog was last synced, and when it is synced without anyone asking: the
        // file holds a key of the service for two of the four providers.
        Assert.Equal($"Last sync 15 Nov 09:20. {ScheduledForSome}", CatalogBrowser.Said(page.QuerySelector("main > p.fine")));

        // Every provider has its place, in the order of the codes, whether it has models or
        // not, each with its mark, which says nothing by itself.
        Assert.Equal(["Claude", "Gemini", "GPT", "Grok"], CatalogBrowser.ProvidersOn(page));
        Assert.Equal(
            [("claude", "Cl"), ("gemini", "Ge"), ("gpt", "Gp"), ("grok", "Gk")],
            page.QuerySelectorAll("main section[data-prov] .panel-h .pc[aria-hidden='true']")
                .Select(mark => (mark.GetAttribute("data-p")!, CatalogBrowser.Said(mark))));

        // The models of a provider are under its name, by identifier, with when they were synced.
        var claude = CatalogBrowser.SectionOf(page, "Claude");

        Assert.Equal("Last synced 15 November 2026, 09:20 UTC.", CatalogBrowser.SyncedOf(claude));
        Assert.Equal(
            [
                [
                    "Claude Haiku 4.5 New", "claude-haiku-4-5", "Context 200K, No live search, For agents", "Active", FirstSeen,
                    "Output 64K · Released 15 October 2025 · Deprecated 1 August 2026 · Retires 1 February 2027",
                ],
                [
                    "Claude Opus 5.5 New", "claude-opus-5-5", "Context 1M, No live search, For agents", "Active", FirstSeen,
                    "Output 64K · Released 21 September 2026 · Deprecation date and retirement date not reported",
                ],
            ],
            CatalogBrowser.ModelsOf(claude));

        // A status is said in words, with a mark whose look is the stylesheet's (FR-THM-5): the
        // mark of a model that is active stands still.
        Assert.All(claude.QuerySelectorAll(".mrow .pill"), status =>
        {
            Assert.Equal("pill s-running", status.ClassName);
            Assert.Equal("still", status.QuerySelector("i")?.ClassName);
        });

        // A number of tokens is cut short only where that loses nothing.
        var gemini = CatalogBrowser.SectionOf(page, "Gemini");

        Assert.Equal("Last synced 15 November 2026, 09:20 UTC.", CatalogBrowser.SyncedOf(gemini));
        Assert.Equal(
            [
                [
                    "Gemini 3 Pro New", "gemini-3-pro", "Context 2,097,152, No live search, Not for agents", "Active",
                    FirstSeen, NothingMore,
                ],
            ],
            CatalogBrowser.ModelsOf(gemini));

        // A model is on the screen once, under its own provider.
        Assert.DoesNotContain("gemini-3-pro", claude.TextContent);
        Assert.DoesNotContain("claude-", gemini.TextContent);

        // The syncs, one row for the providers that were synced together, with a cell for each
        // provider: the two that the file holds a key for were synced as the application started.
        Assert.Equal("Sync runs", CatalogBrowser.Said(page.QuerySelector("#catalog-runs")));
        Assert.Equal(
            "A failed sync for one provider never changes the others",
            CatalogBrowser.Said(page.QuerySelector("#catalog-runs + .fine")));
        Assert.Equal(["Run", "Claude", "Gemini", "GPT", "Grok"], CatalogBrowser.RunColumnsOf(page));
        Assert.Equal(
            [["15 Nov 09:20 On the schedule", "2 models added", "1 model added", "Not in this run", "Not in this run"]],
            CatalogBrowser.RunsOf(page));

        // The table scrolls by itself where it is wider than its screen, also by keyboard.
        var scrolls = page.QuerySelector("main .tblw")!;

        Assert.Equal(("region", "catalog-runs", "0"), (scrolls.GetAttribute("role"), scrolls.GetAttribute("aria-labelledby"), scrolls.GetAttribute("tabindex")));

        // Under them, when a model is marked unavailable and when one can be given to an agent.
        Assert.Equal(
            "A model is marked unavailable only after 3 syncs in a row lacked it. An agent that runs with it then waits for you, " +
            "and nothing is put in its place. A model that says \"For agents\" can be given to an agent when your own key for " +
            "its provider can use it. A model that its provider no longer lists stays here as unavailable.",
            CatalogBrowser.Said(page.QuerySelectorAll("main > p.fine").Last()));

        // A user who is no operator has no button that syncs, and the screen follows nothing.
        Assert.Null(page.QuerySelector("main form"));
        Assert.Null(page.QuerySelector("main button"));
        Assert.Null(page.QuerySelector("main .live-parts"));
    }

    [Fact]
    public async Task What_a_provider_does_not_say_about_a_model_is_shown_as_not_reported()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning), settings: file => file.WithCatalogKey());

        // The provider names the model, and says nothing more about it.
        application.ModelLists.Answer = (_, _) => StandInModelLists.Listed(StandInModelLists.Model("claude-next"));
        using var client = await SignedInAsync(application);

        var page = CatalogBrowser.Open(await client.PageAsync(CatalogPage));
        var models = CatalogBrowser.ModelsOf(CatalogBrowser.SectionOf(page, "Claude"));

        // It is called by its identifier, and its name and everything else that the provider
        // could have said is not reported. What the catalog knows by itself is there: the
        // identifier, the status, when it was first seen, and what the file says.
        Assert.Equal(
            [
                [
                    "claude-next New", "claude-next", "Context not reported, No live search, For agents", "Active",
                    FirstSeen, "Name, output limit, release date, deprecation date, and retirement date not reported",
                ],
            ],
            models);

        // Nothing is left blank: a blank would read as "none".
        Assert.All(models.SelectMany(model => model), cell => Assert.NotEqual(string.Empty, cell));
    }

    [Fact]
    public async Task A_provider_that_was_never_synced_says_so_and_lists_no_model()
    {
        // No key of the service, and no key of a user yet: nobody was asked.
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        using var client = await SignedInAsync(application);

        var empty = CatalogBrowser.Open(await client.PageAsync(CatalogPage));

        Assert.Equal(["Claude", "Gemini", "GPT", "Grok"], CatalogBrowser.ProvidersOn(empty));
        Assert.All(CatalogBrowser.ProvidersOn(empty), provider =>
        {
            var section = CatalogBrowser.SectionOf(empty, provider);

            Assert.Equal(NotSynced, CatalogBrowser.SyncedOf(section));
            Assert.Equal($"No model of {provider} is listed yet.", CatalogBrowser.Said(section.QuerySelector(".empty")));
            Assert.Empty(section.QuerySelectorAll(".mrow"));
        });

        // No sync is recorded, and none runs on a schedule: the screen says both, and has no table.
        Assert.Equal(
            "No sync has run yet. No sync runs on a schedule: the list of a provider is read again when a user’s key for it is checked.",
            CatalogBrowser.Said(empty.QuerySelector("main > p.fine")));
        Assert.Equal("No sync has run yet.", CatalogBrowser.Said(empty.QuerySelector("#catalog-runs")!.Closest("section")!.QuerySelector(".empty")));
        Assert.Null(empty.QuerySelector("main table"));

        // The user's own key for Claude is taken, and the catalog of Claude is filled with what
        // Claude lists to it (FR-CAT-3). The other providers are as they were.
        await client.ConfirmIdentityAsync();
        Assert.Equal(KeyBrowser.KeysPage, (await client.StoreAiKeyAsync("claude", Keys.Claude)).Path);

        var markup = await client.PageAsync(CatalogPage);
        var filled = CatalogBrowser.Open(markup);
        var claude = CatalogBrowser.SectionOf(filled, "Claude");

        Assert.Equal("Last synced 15 November 2026, 09:20 UTC.", CatalogBrowser.SyncedOf(claude));
        Assert.Null(claude.QuerySelector(".empty"));
        Assert.Equal(
            ["claude-test-model", "claude-test-model-mini"], CatalogBrowser.ModelsOf(claude).Select(model => model[1]));
        Assert.All(
            new[] { "Gemini", "GPT", "Grok" }, provider => Assert.Equal(NotSynced, CatalogBrowser.SyncedOf(CatalogBrowser.SectionOf(filled, provider))));

        // The sync is listed with why it was made, and whose key it was made with is not said.
        Assert.Equal(
            [["15 Nov 09:20 With a user’s key", "2 models added", "Not in this run", "Not in this run", "Not in this run"]],
            CatalogBrowser.RunsOf(filled));

        // The key itself is nowhere on the screen, nor its end: the catalog names no key.
        Assert.DoesNotContain(Keys.Claude, markup);
        Assert.DoesNotContain(Keys.Claude[^4..], markup);
        Assert.DoesNotContain(Ada, CatalogBrowser.Said(filled.QuerySelector("main")));
    }

    [Fact]
    public async Task A_model_that_its_provider_no_longer_lists_is_missing_and_then_stays_on_the_screen_as_unavailable()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock, settings: file => file.WithCatalogKey());
        application.ModelLists.Answer = (_, _) => StandInModelLists.Listed(Opus, Haiku);
        using var client = await SignedInAsync(application);

        // The provider stops listing one of its models, and a sync lacks it: the model is
        // still active, and the screen says how many syncs have lacked it, of how many mark it.
        application.ModelLists.Answer = (_, _) => StandInModelLists.Listed(Opus);
        clock.Set(Morning.AddMinutes(10));
        await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);

        var missing = CatalogBrowser.SectionOf(CatalogBrowser.Open(await client.PageAsync(CatalogPage)), "Claude");

        Assert.Equal(
            ["Missing, 1 of 3 syncs", "Active"], missing.QuerySelectorAll(".mrow .pill").Select(CatalogBrowser.Said));
        Assert.Equal(["pill s-paused", "pill s-running"], missing.QuerySelectorAll(".mrow .pill").Select(status => status.ClassName));
        Assert.Equal("Context 200K, No live search, For agents", CatalogBrowser.ModelsOf(missing)[0][2]);

        // Three syncs in a row lack it.
        foreach (var minutes in new[] { 20, 30 })
        {
            clock.Set(Morning.AddMinutes(minutes));
            await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);
        }

        var claude = CatalogBrowser.SectionOf(CatalogBrowser.Open(await client.PageAsync(CatalogPage)), "Claude");

        // The model is still there, with what was known about it and when it was last listed.
        // It cannot be given to an agent any more. The other model is as it was.
        Assert.Equal("Last synced 15 November 2026, 09:50 UTC.", CatalogBrowser.SyncedOf(claude));
        Assert.Equal(
            [
                [
                    "Claude Haiku 4.5 New", "claude-haiku-4-5", "Context 200K, No live search, Not for agents", "Unavailable",
                    $"{FirstSeen}; Last listed on 15 November 2026",
                    "Output 64K · Released 15 October 2025 · Deprecated 1 August 2026 · Retires 1 February 2027",
                ],
                [
                    "Claude Opus 5.5 New", "claude-opus-5-5", "Context 1M, No live search, For agents", "Active", FirstSeen,
                    "Output 64K · Released 21 September 2026 · Deprecation date and retirement date not reported",
                ],
            ],
            CatalogBrowser.ModelsOf(claude));
        Assert.Equal(["pill s-halted", "pill s-running"], claude.QuerySelectorAll(".mrow .pill").Select(status => status.ClassName));

        // And so is the page that its link leads to: what is recorded about a model still finds it.
        var haiku = StoredAiModel.Of(application.Database, "claude", "claude-haiku-4-5");
        var record = KeyBrowser.Read(await client.PageAsync(WebUiModule.ModelExperiencePath(haiku.Id)));

        Assert.Contains("<h1>Experience of Claude Haiku 4.5</h1>", record);
        Assert.Contains("Status in the catalog: Unavailable. Last listed on 15 November 2026.", record);
    }

    [Fact]
    public async Task A_sync_that_failed_is_said_and_the_time_of_the_last_one_that_succeeded_stays()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(
            clock: clock, settings: file => Operators(file).WithCatalogKey().With("AiProviders:Gemini:CatalogKey", GeminiKey));

        // As the application starts, one provider lists its models, and the other gives no list.
        application.ModelLists.Answer = (provider, _) => provider == "claude"
            ? StandInModelLists.Listed(Opus)
            : StandInModelLists.Ended(AiModelListOutcome.Failed);
        using var client = await SignedInAsync(application);

        var atStart = CatalogBrowser.Open(await client.PageAsync(CatalogPage));
        var models = CatalogBrowser.ModelsOf(CatalogBrowser.SectionOf(atStart, "Claude"));

        Assert.Equal("Last synced 15 November 2026, 09:20 UTC.", CatalogBrowser.SyncedOf(CatalogBrowser.SectionOf(atStart, "Claude")));
        Assert.DoesNotContain("failed", CatalogBrowser.SectionOf(atStart, "Claude").TextContent);

        // A provider that has only ever failed was never synced, and the screen says both,
        // beside its name too.
        var gemini = CatalogBrowser.SectionOf(atStart, "Gemini");

        Assert.Equal(
            $"{NotSynced} A sync on 15 November 2026, 09:20 UTC failed, so the catalog of Gemini is still empty.", CatalogBrowser.SyncedOf(gemini));
        Assert.Equal("No model of Gemini is listed yet.", CatalogBrowser.Said(gemini.QuerySelector(".empty")));
        Assert.Equal("Sync failed", CatalogBrowser.Said(gemini.QuerySelector(".panel-h .chip.bad")));

        // The row of the syncs says how it ended for each, and marks the one that failed as
        // well as saying so (FR-THM-5): the others were not changed by it (FR-CAT-7). A user
        // reads that a sync failed, and not why: that says how the key of the service stands,
        // and is for an operator.
        Assert.Equal(
            [
                [
                    "15 Nov 09:20 On the schedule", "1 model added",
                    "Sync failed. The existing catalog was kept.", "Not in this run", "Not in this run",
                ],
            ],
            CatalogBrowser.RunsOf(atStart));
        Assert.Equal(
            "Sync failed. The existing catalog was kept.",
            CatalogBrowser.Said(Assert.Single(atStart.QuerySelectorAll("main table td.dn"))));

        using var anOperator = application.CreateClient();
        await application.RegisterVerifiedAsync(Olive);
        await anOperator.SignInAsync(Olive);

        Assert.Equal(
            "Sync failed: the provider gave no list of its models. The existing catalog was kept.",
            CatalogBrowser.Said(Assert.Single(CatalogBrowser.Open(await anOperator.PageAsync(CatalogPage)).QuerySelectorAll("main table td.dn"))));

        // Ten minutes on, the first gives no list either. Its catalog is as it was (FR-CAT-7),
        // so the screen keeps the time that the list is of, and says that a later sync failed.
        application.ModelLists.Answer = (_, _) => StandInModelLists.Ended(AiModelListOutcome.TimedOut);
        clock.Set(Morning.AddMinutes(10));
        await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);

        var later = CatalogBrowser.Open(await client.PageAsync(CatalogPage));
        var failed = CatalogBrowser.SectionOf(later, "Claude");

        Assert.Equal(
            "Last synced 15 November 2026, 09:20 UTC. A later sync, on 15 November 2026, 09:30 UTC, failed. The list is as it was before.",
            CatalogBrowser.SyncedOf(failed));
        Assert.Equal("A later sync, on 15 November 2026, 09:30 UTC, failed. The list is as it was before.", CatalogBrowser.Said(failed.QuerySelector("[role='note']")));
        Assert.Equal("Sync failed", CatalogBrowser.Said(failed.QuerySelector(".panel-h .chip.bad")));
        Assert.Equal(models, CatalogBrowser.ModelsOf(failed));

        // The newest sync is the first row. To a user it says that the sync failed. To an
        // operator it says why, in a word of the application's own, and never as the provider
        // or the code said it.
        Assert.Equal(
            [
                "15 Nov 09:30 On demand", "Sync failed. The existing catalog was kept.",
                "Sync failed. The existing catalog was kept.", "Not in this run", "Not in this run",
            ],
            CatalogBrowser.RunsOf(later)[0]);
        Assert.Equal(2, CatalogBrowser.RunsOf(later).Count);
        Assert.DoesNotContain("did not respond", later.QuerySelector("main")!.TextContent);

        var asOperator = CatalogBrowser.Open(await anOperator.PageAsync(CatalogPage));

        Assert.Equal(
            [
                "15 Nov 09:30 On demand", "Sync failed: the provider did not respond. The existing catalog was kept.",
                "Sync failed: the provider did not respond. The existing catalog was kept.", "Not in this run", "Not in this run",
            ],
            CatalogBrowser.RunsOf(asOperator)[0]);
        Assert.DoesNotContain("TimedOut", asOperator.QuerySelector("main")!.TextContent);

        // Ten minutes more, both list their models, and nothing is said of a failure any more.
        application.ModelLists.Answer = (_, _) => StandInModelLists.Listed(Opus);
        clock.Set(Morning.AddMinutes(20));
        await application.Catalog.SyncAsync(TestContext.Current.CancellationToken);

        var again = CatalogBrowser.Open(await client.PageAsync(CatalogPage));

        Assert.All(new[] { "Claude", "Gemini" }, provider =>
        {
            var section = CatalogBrowser.SectionOf(again, provider);

            Assert.Equal("Last synced 15 November 2026, 09:40 UTC.", CatalogBrowser.SyncedOf(section));
            Assert.DoesNotContain("failed", section.TextContent);
            Assert.Null(section.QuerySelector(".panel-h .chip"));
        });
    }

    [Fact]
    public async Task The_screen_says_which_models_can_be_given_to_an_agent_and_which_can_search_live()
    {
        // The file of this test says of some models of Claude that they can search live. It
        // says so of every model of Grok, and allows none of them.
        using var application = new AccountsApplication(
            clock: new TestClock(Morning),
            settings: file => file
                .WithCatalogKey()
                .With("AiProviders:Grok:CatalogKey", GrokKey)
                .WithJson("AiProviders:Claude:LiveSearch", """[ "claude-opus-*" ]"""));
        application.ModelLists.Answer = (provider, _) => provider == "claude"
            ? StandInModelLists.Listed(Opus, Haiku, StandInModelLists.Model("claude-next-preview"))
            : StandInModelLists.Listed(StandInModelLists.Model("grok-5"));
        using var client = await SignedInAsync(application);

        var page = CatalogBrowser.Open(await client.PageAsync(CatalogPage));
        var claude = CatalogBrowser.SectionOf(page, "Claude");

        // By identifier: whether it can search live, and whether it is for agents.
        Assert.Equal(
            [
                ("claude-haiku-4-5", "No live search", "For agents"),
                ("claude-next-preview", "No live search", "Not for agents"),
                ("claude-opus-5-5", "Live search", "For agents"),
            ],
            claude.QuerySelectorAll(".mrow").Select(model =>
                (CatalogBrowser.Said(model.QuerySelector("code")), CatalogBrowser.Said(model.QuerySelectorAll(".caps .chip")[1]),
                    CatalogBrowser.Said(model.QuerySelectorAll(".caps .chip")[2]))));

        // What a model can do is marked as well as said, and what it cannot is not.
        Assert.Equal(
            ["chip", "chip good", "chip good"],
            claude.QuerySelectorAll(".mrow")[2].QuerySelectorAll(".caps .chip").Select(label => label.ClassName));
        Assert.Equal(
            ["chip", "chip", "chip"],
            claude.QuerySelectorAll(".mrow")[1].QuerySelectorAll(".caps .chip").Select(label => label.ClassName));

        // What the file says of a model that it does not allow is shown all the same.
        Assert.Equal(
            "Context not reported, Live search, Not for agents",
            Assert.Single(CatalogBrowser.ModelsOf(CatalogBrowser.SectionOf(page, "Grok")))[2]);
    }

    [Fact]
    public async Task A_model_is_marked_as_new_for_a_day_after_it_was_first_seen()
    {
        // No sync: the catalog holds what the test puts into it, each with when it was first seen.
        using var application = new AccountsApplication(clock: new TestClock(Morning));
        await application.GiveModelAsync("claude", "claude-of-yesterday", Morning.AddHours(-24));
        await application.GiveModelAsync("claude", "claude-of-this-day", Morning.AddHours(-24).AddMinutes(1));
        using var client = await SignedInAsync(application);

        var claude = CatalogBrowser.SectionOf(CatalogBrowser.Open(await client.PageAsync(CatalogPage)), "Claude");

        Assert.Equal(
            [("claude-of-this-day New", "First seen 14 November 2026"), ("claude-of-yesterday", "First seen 14 November 2026")],
            CatalogBrowser.ModelsOf(claude).Select(model => (model[0], model[4])));
        Assert.Equal("New", CatalogBrowser.Said(Assert.Single(claude.QuerySelectorAll(".nm .chip.acc"))));
    }

    [Fact]
    public async Task A_model_says_how_many_agents_of_its_reader_use_it_and_those_of_nobody_else()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning), settings: file => file.WithCatalogKey());
        using var client = await SignedInAsync(application);
        var ada = StoredUser.Of(application.Database, Ada)!;

        // Two agents whose roles all have one model, but for one role of the second, which has another.
        await application.GiveAgentAsync(ada.Id, Morning, name: "First");
        var second = await application.GiveAgentAsync(ada.Id, Morning, name: "Second");
        await application.GiveRoleAsync(ada.Id, second, Role.Strategist, Morning, "claude", "claude-test-model-mini");

        var hers = CatalogBrowser.ModelsOf(CatalogBrowser.SectionOf(CatalogBrowser.Open(await client.PageAsync(CatalogPage)), "Claude"));

        // An agent counts once, however many of its roles have the model.
        Assert.Equal(
            [("claude-test-model", "Used by 2 agents"), ("claude-test-model-mini", "Used by 1 agent")],
            hers.Select(model => (model[1], model[4])));

        // Another user has no agent, so the same models say when they were first seen: the
        // agents of one user are counted for nobody else (NFR-SEC-3).
        await application.RegisterVerifiedAsync(Grace);
        using var graces = application.CreateClient();
        await graces.SignInAsync(Grace);

        var others = CatalogBrowser.ModelsOf(CatalogBrowser.SectionOf(CatalogBrowser.Open(await graces.PageAsync(CatalogPage)), "Claude"));

        Assert.Equal(
            [("claude-test-model", FirstSeen), ("claude-test-model-mini", FirstSeen)], others.Select(model => (model[1], model[4])));
    }

    [Fact]
    public async Task Each_model_links_to_its_experience_record()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning), settings: file => file.WithCatalogKey());
        application.ModelLists.Answer = (_, _) => StandInModelLists.Listed(Opus, StandInModelLists.Model("claude-next"));
        using var client = await SignedInAsync(application);

        var catalog = CatalogBrowser.Open(await client.PageAsync(CatalogPage));

        var opus = StoredAiModel.Of(application.Database, "claude", "claude-opus-5-5");
        var next = StoredAiModel.Of(application.Database, "claude", "claude-next");

        // The name of each model is a link to the page of that model alone. A model that its
        // provider gives no name is called by its identifier.
        Assert.Equal(
            [("claude-next", $"/experience/models/{next.Id}"), ("Claude Opus 5.5", $"/experience/models/{opus.Id}")],
            catalog.QuerySelectorAll("main a[href^='/experience/models/']").Select(link => (CatalogBrowser.Said(link), link.GetAttribute("href")!)));
        Assert.All(catalog.QuerySelectorAll("main a[href^='/experience/models/']"), link => Assert.NotNull(link.Closest(".mrow .nm")));

        // The page there names the model, says that no trade of the user counts for it yet, and
        // leads back. Its track record is in the tests of the experience screens.
        var record = KeyBrowser.Read(await client.PageAsync(WebUiModule.ModelExperiencePath(opus.Id)));

        Assert.Contains("<h1>Experience of Claude Opus 5.5</h1>", record);
        Assert.Contains("A model of Claude, which names it <code>claude-opus-5-5</code>.", record);
        Assert.Contains("Status in the catalog: Active", record);
        Assert.Contains("Nothing is recorded here about how this model has traded for you in Demo.", record);
        Assert.Matches("<a [^>]*href=\"/catalog\"[^>]*>Back to the model catalog</a>", record);
        Assert.DoesNotContain("claude-next", record);

        // A model that its provider gives no name is called by its identifier.
        Assert.Contains(
            "<h1>Experience of claude-next</h1>",
            KeyBrowser.Read(await client.PageAsync(WebUiModule.ModelExperiencePath(next.Id))));
    }

    [Fact]
    public async Task An_operator_has_the_button_that_syncs_now_and_the_form_of_another_user_is_the_form_of_no_page()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning), settings: file => Operators(file).WithCatalogKey());
        using var user = await SignedInAsync(application);
        using var anOperator = application.CreateClient();
        await application.RegisterVerifiedAsync(Olive);
        await anOperator.SignInAsync(Olive);

        // An operator has the one form of the screen, with the button that says what it does.
        var hers = CatalogBrowser.Open(await anOperator.PageAsync(CatalogPage));
        var form = Assert.Single(hers.QuerySelectorAll("main form"));
        var button = Assert.Single(form.QuerySelectorAll("button"));

        Assert.NotNull(form.Closest(".vh .acts"));
        Assert.Equal(("post", SyncForm), (form.GetAttribute("method"), form.QuerySelector("input[name='_handler']")?.GetAttribute("value")));
        Assert.Equal(("submit", "Sync now", false), (button.GetAttribute("type"), CatalogBrowser.Said(button), button.HasAttribute("disabled")));
        Assert.NotNull(button.QuerySelector("svg[aria-hidden='true']"));

        // A user who is no operator is shown no button, and the head of their page holds nothing in its place.
        var theirs = await user.PageAsync(CatalogPage);

        Assert.Null(CatalogBrowser.Open(theirs).QuerySelector("main form"));
        Assert.Null(CatalogBrowser.Open(theirs).QuerySelector("main .vh .acts"));
        Assert.DoesNotContain("Sync now", theirs);

        // The form that they post all the same is the form of no page: nothing is started, no
        // provider is asked, and nothing is recorded (NFR-SEC-3).
        using (var posted = await user.SendFormAsync(CatalogPage, SyncForm, Browser.AntiforgeryTokenIn(await user.PageAsync("/account"))))
        {
            Assert.Equal(HttpStatusCode.BadRequest, posted.StatusCode);
        }

        Assert.Null(application.Catalog.UnderWay());
        Assert.Single(application.ModelLists.Asked);
        Assert.DoesNotContain(StoredAuditEvent.All(application.Database), audited => audited.Action == "CatalogSyncRequested");

        // And neither is a form of an operator that does not carry the token of its page (NFR-SEC-5).
        using (var forged = await anOperator.SendFormAsync(CatalogPage, SyncForm, "not-the-token"))
        {
            Assert.Equal(HttpStatusCode.BadRequest, forged.StatusCode);
        }

        Assert.Single(application.ModelLists.Asked);
        Assert.DoesNotContain(StoredAuditEvent.All(application.Database), audited => audited.Action == "CatalogSyncRequested");
    }

    [Fact]
    public async Task An_operator_starts_a_sync_from_the_screen_which_says_how_it_goes_and_then_how_it_ended()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(clock: clock, settings: file => Operators(file).WithCatalogKey());
        using var user = await SignedInAsync(application);
        using var anOperator = application.CreateClient();
        var olive = await application.RegisterVerifiedAsync(Olive);
        await anOperator.SignInAsync(Olive);

        // The provider lists a model more by now, and answers when the test lets it.
        var answer = new TaskCompletionSource<AiModelList>(TaskCreationOptions.RunContinuationsAsynchronously);
        application.ModelLists.AnswerInTime = (_, _, givenUp) => answer.Task.WaitAsync(givenUp);
        clock.Set(Morning.AddMinutes(5));

        // She is back on the screen at once, by a request that starts nothing again, and is
        // told that the sync started. The button starts nothing while the sync is under way.
        var (path, afterwards) = await anOperator.SubmitAsync(CatalogPage, SyncForm);
        var started = CatalogBrowser.Open(afterwards);

        Assert.Equal(CatalogPage, path);
        Assert.Equal(
            [(string.Empty, "Catalog sync started", "Each provider is asked for the list of its models. This page shows how it goes.")],
            CatalogBrowser.NoticesOn(started));
        Assert.Equal(("Syncing", true), ButtonOf(started));
        Assert.False(answer.Task.IsCompleted);

        // That she asked is in the audit trail by then, before a provider said anything (FR-OPS-5).
        var recorded = Assert.Single(StoredAuditEvent.All(application.Database), audited => audited.Action == "CatalogSyncRequested");

        Assert.Equal((olive.Id, Morning.AddMinutes(5)), (recorded.UserId, recorded.OccurredAt));

        // While the provider is asked, the screen says where each provider stands: the one that
        // the file holds a key for is being synced, and its models are dimmed. The others are
        // not of this sync. And the screen asks for itself again by itself.
        await Wait.UntilAsync(() => application.ModelLists.Asked.Count == 2, "the provider being asked for its models");

        foreach (var browser in new[] { anOperator, user })
        {
            var underWay = CatalogBrowser.Open(await browser.PageAsync(CatalogPage));
            var claude = CatalogBrowser.SectionOf(underWay, "Claude");

            Assert.Equal("Syncing", CatalogBrowser.StateOf(claude));
            Assert.NotNull(claude.QuerySelector(".panel-h .spin[aria-hidden='true']"));
            Assert.Equal(2, claude.QuerySelectorAll(".syncing .mrow").Length);

            Assert.All(new[] { "Gemini", "GPT", "Grok" }, provider =>
            {
                var section = CatalogBrowser.SectionOf(underWay, provider);

                Assert.Equal("Not in this sync", CatalogBrowser.StateOf(section));
                Assert.Null(section.QuerySelector(".syncing"));
            });

            Assert.NotNull(underWay.QuerySelector("main .live-parts"));

            // The sync is not among the latest ones before a provider of it has ended.
            Assert.Equal(["15 Nov 09:20 On the schedule"], CatalogBrowser.RunsOf(underWay).Select(run => run[0]));
        }

        // A user who is no operator follows the sync too, and still has no button.
        Assert.Null(CatalogBrowser.Open(await user.PageAsync(CatalogPage)).QuerySelector("main form"));

        // A form that is sent while it is under way starts nothing, and says so. No provider is
        // asked again, and nothing more is recorded: what was asked for is being done.
        var (_, refused) = await anOperator.SubmitAsync(CatalogPage, SyncForm);

        Assert.Equal(
            [("warn", "A sync is under way already", "Nothing was started. Sync again when this one is over.")],
            CatalogBrowser.NoticesOn(CatalogBrowser.Open(refused)));
        Assert.Equal(2, application.ModelLists.Asked.Count);
        Assert.Single(StoredAuditEvent.All(application.Database), audited => audited.Action == "CatalogSyncRequested");

        // The provider answers, and the sync is over: the screen follows nothing any more, the
        // button syncs again, and the sync is the first of the latest ones, with what it came to.
        answer.SetResult(StandInModelLists.Listed(
            StandInModelLists.Model("claude-test-model"),
            StandInModelLists.Model("claude-test-model-mini"),
            StandInModelLists.Model("claude-test-model-new")));
        await Wait.UntilAsync(() => application.Catalog.UnderWay() is null, "the sync that was started ending");

        var over = CatalogBrowser.Open(await anOperator.PageAsync(CatalogPage));
        var synced = CatalogBrowser.SectionOf(over, "Claude");

        Assert.Equal(("Sync now", false), ButtonOf(over));
        Assert.Null(over.QuerySelector("main .live-parts"));
        Assert.Empty(CatalogBrowser.NoticesOn(over));
        Assert.Null(CatalogBrowser.StateOf(synced));
        Assert.Null(synced.QuerySelector(".syncing"));
        Assert.Equal(
            ["claude-test-model", "claude-test-model-mini", "claude-test-model-new"], CatalogBrowser.ModelsOf(synced).Select(model => model[1]));
        Assert.Equal("Last synced 15 November 2026, 09:25 UTC.", CatalogBrowser.SyncedOf(synced));
        Assert.Equal($"Last sync 15 Nov 09:25. {ScheduledForSome}", CatalogBrowser.Said(over.QuerySelector("main > p.fine")));
        Assert.Equal(
            [
                ["15 Nov 09:25 On demand", "1 model added", "Not in this run", "Not in this run", "Not in this run"],
                ["15 Nov 09:20 On the schedule", "2 models added", "Not in this run", "Not in this run", "Not in this run"],
            ],
            CatalogBrowser.RunsOf(over));

        // The key that the sync was made with is nowhere on the screen, and neither is who asked.
        Assert.DoesNotContain(SettingsJson.CatalogKey, over.Source.Text);
        Assert.DoesNotContain(olive.Id.ToString(), over.Source.Text);
    }

    [Fact]
    public async Task While_a_sync_is_under_way_a_provider_whose_sync_is_over_says_how_it_ended_and_the_others_where_they_stand()
    {
        var clock = new TestClock(Morning);
        using var application = new AccountsApplication(
            clock: clock,
            settings: file => Operators(file)
                .WithCatalogKey()
                .With("AiProviders:Gemini:CatalogKey", GeminiKey)
                .With("AiProviders:Grok:CatalogKey", GrokKey));
        using var user = await SignedInAsync(application);
        using var anOperator = application.CreateClient();
        await application.RegisterVerifiedAsync(Olive);
        await anOperator.SignInAsync(Olive);

        // Three providers are synced. One lists what it listed before, one gives no list, and
        // one answers when the test lets it.
        var answer = new TaskCompletionSource<AiModelList>(TaskCreationOptions.RunContinuationsAsynchronously);
        application.ModelLists.AnswerInTime = (provider, _, givenUp) => provider switch
        {
            "claude" => answer.Task.WaitAsync(givenUp),
            "gemini" => Task.FromResult(StandInModelLists.Listed(
                StandInModelLists.Model("gemini-test-model"), StandInModelLists.Model("gemini-test-model-mini"))),
            _ => Task.FromResult(StandInModelLists.Ended(AiModelListOutcome.Failed)),
        };
        clock.Set(Morning.AddMinutes(5));

        await anOperator.SubmitAsync(CatalogPage, SyncForm);
        await Wait.UntilAsync(() => application.ModelLists.Asked.Count(asked => asked.Provider == "claude") == 2, "the provider that waits being asked");
        await Wait.UntilAsync(() => StoredCatalogSync.All(application.Database).Count == 5, "the syncs of the two providers that answer being recorded");

        // Beside its name, each provider says where its sync stands: the one that still waits
        // for its provider, the one that is over, the one that failed, and the one that the
        // sync is not of. Only the models of the one that is being synced are dimmed.
        var underWay = CatalogBrowser.Open(await user.PageAsync(CatalogPage));

        Assert.Equal(
            [("Claude", (string?)"Syncing"), ("Gemini", "Synced"), ("GPT", "Not in this sync"), ("Grok", "Sync failed")],
            CatalogBrowser.ProvidersOn(underWay).Select(provider => (provider, CatalogBrowser.StateOf(CatalogBrowser.SectionOf(underWay, provider)))));
        Assert.NotNull(CatalogBrowser.SectionOf(underWay, "Gemini").QuerySelector(".panel-h .chip.good svg[aria-hidden='true']"));
        Assert.NotNull(CatalogBrowser.SectionOf(underWay, "Grok").QuerySelector(".panel-h .chip.bad"));
        Assert.Equal(
            ["Claude"],
            underWay.QuerySelectorAll("main section[data-prov]").Where(section => section.QuerySelector(".syncing") is not null)
                .Select(section => CatalogBrowser.Said(section.QuerySelector("h2"))));
        Assert.NotNull(underWay.QuerySelector("main .live-parts"));

        // The sync is the first of the latest ones as soon as a provider of it has ended, with
        // what came of each that has, and where the one stands that has not.
        Assert.Equal(
            [
                "15 Nov 09:25 On demand", "Syncing", "No changes", "Not in this run",
                "Sync failed. The existing catalog was kept.",
            ],
            CatalogBrowser.RunsOf(underWay)[0]);

        // The last provider answers, and the row says what came of it too.
        answer.SetResult(StandInModelLists.Listed(StandInModelLists.Model("claude-test-model")));
        await Wait.UntilAsync(() => application.Catalog.UnderWay() is null, "the sync that was started ending");

        var over = CatalogBrowser.Open(await user.PageAsync(CatalogPage));

        Assert.Equal(
            [
                "15 Nov 09:25 On demand", "No changes", "No changes", "Not in this run",
                "Sync failed. The existing catalog was kept.",
            ],
            CatalogBrowser.RunsOf(over)[0]);

        // Once it is over, only the provider whose latest sync failed says so beside its name,
        // and the model that one sync lacked says that it is missing.
        Assert.Equal(
            [("Claude", (string?)null), ("Gemini", null), ("GPT", null), ("Grok", "Sync failed")],
            CatalogBrowser.ProvidersOn(over).Select(provider => (provider, CatalogBrowser.StateOf(CatalogBrowser.SectionOf(over, provider)))));
        Assert.Equal(
            [("claude-test-model", "Active"), ("claude-test-model-mini", "Missing, 1 of 3 syncs")],
            CatalogBrowser.ModelsOf(CatalogBrowser.SectionOf(over, "Claude")).Select(model => (model[1], model[3])));
        Assert.Null(over.QuerySelector("main .live-parts"));
    }

    [Fact]
    public async Task Where_the_file_holds_a_catalog_key_for_no_provider_the_button_starts_nothing_and_says_so()
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning), settings: Operators);
        using var anOperator = application.CreateClient();
        await application.RegisterVerifiedAsync(Olive);
        await anOperator.SignInAsync(Olive);

        var (path, afterwards) = await anOperator.SubmitAsync(CatalogPage, SyncForm);
        var page = CatalogBrowser.Open(afterwards);

        // There is nothing to sync on demand, and the screen says why, and when the catalog is
        // synced instead. Nobody was asked, and nothing was done, so nothing is recorded.
        Assert.Equal(CatalogPage, path);
        Assert.Equal(
            [
                (
                    "warn", "Nothing to sync on demand",
                    "The configuration file holds a catalog key for no provider. The list of a provider is read again when a user’s " +
                    "key for it is checked."),
            ],
            CatalogBrowser.NoticesOn(page));
        Assert.Equal(("Sync now", false), ButtonOf(page));
        Assert.Null(page.QuerySelector("main .live-parts"));

        Assert.Null(application.Catalog.UnderWay());
        Assert.Empty(application.ModelLists.Asked);
        Assert.Empty(StoredCatalogSync.All(application.Database));
        Assert.DoesNotContain(StoredAuditEvent.All(application.Database), audited => audited.Action == "CatalogSyncRequested");
    }

    [Theory]
    [InlineData("/experience/models/0192f3a0-7b1c-7c44-9f0e-2a6d5b8c1e37")]
    [InlineData("/experience/models/claude-opus-5-5")]
    [InlineData("/experience/models/")]
    [InlineData("/experience/models")]
    public async Task A_path_that_names_no_model_of_the_catalog_is_not_found(string page)
    {
        using var application = new AccountsApplication(clock: new TestClock(Morning), settings: file => file.WithCatalogKey());
        application.ModelLists.Answer = (_, _) => StandInModelLists.Listed(Opus);
        using var client = await SignedInAsync(application);

        using var answer = await client.GetAsync(page, TestContext.Current.CancellationToken);

        Assert.Equal(HttpStatusCode.NotFound, answer.StatusCode);
        Assert.DoesNotContain("Experience of", await answer.Content.ReadAsStringAsync(TestContext.Current.CancellationToken));
    }

    [Theory]
    [InlineData("/catalog")]
    [InlineData("/experience/models/0192f3a0-7b1c-7c44-9f0e-2a6d5b8c1e37")]
    public async Task A_visitor_who_opens_its_pages_is_sent_to_sign_in(string page)
    {
        using var application = new AccountsApplication();
        using var client = application.CreateClient();

        var (address, shown) = await client.OpenAsync(page);

        Assert.Equal($"{SessionAuthentication.SignInPath}?returnUrl={Uri.EscapeDataString(page)}", address);
        Assert.Equal("Sign in", CatalogBrowser.Said(CatalogBrowser.Open(shown).QuerySelector("main h1")));
    }

    [Fact]
    public async Task The_bar_at_the_top_leads_a_signed_in_user_to_the_catalog()
    {
        // The layout marks its elements for its own styles, so the link carries more than its address.
        const string link = "<a href=\"/catalog\"[^>]*>Model catalog</a>";

        using var application = new AccountsApplication();
        using var client = application.CreateClient();

        // A visitor could not open it, and is not shown the way.
        Assert.DoesNotMatch(link, await client.PageAsync("/"));

        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        Assert.Matches(link, await client.PageAsync("/"));
        Assert.Matches(link, await client.PageAsync("/account"));
    }

    [Fact]
    public async Task What_a_provider_wrote_is_shown_as_text_and_never_as_markup()
    {
        const string name = "<img/src=x/onerror=alert(1)>";
        const string identifier = "claude-<b>bold</b>";

        using var application = new AccountsApplication(clock: new TestClock(Morning), settings: file => file.WithCatalogKey());
        application.ModelLists.Answer = (_, _) => StandInModelLists.Listed(StandInModelLists.Model(identifier, name));
        using var client = await SignedInAsync(application);

        var model = StoredAiModel.Of(application.Database, "claude", identifier);

        // The screen, and the page that the link of the model leads to, as the browser gets them.
        string[] pages =
        [
            await client.PageAsync(CatalogPage),
            await client.PageAsync(WebUiModule.ModelExperiencePath(model.Id)),
        ];

        Assert.All(pages, page =>
        {
            Assert.DoesNotContain("<img/src", page);
            Assert.DoesNotContain("<b>bold", page);
            Assert.Contains("&lt;img/src=x/onerror=alert(1)&gt;", page);
            Assert.Contains("claude-&lt;b&gt;bold&lt;/b&gt;", page);
        });
    }

    /// <summary>
    /// A browser of a user who is signed in, once the application has started and the job that
    /// syncs the catalog has had its first run, which is due as the background work starts on a
    /// new database. With a catalog key in the file, the catalog then holds what the providers
    /// list. So the syncs that a test asks for afterwards are the only ones.
    /// </summary>
    private static async Task<HttpClient> SignedInAsync(AccountsApplication application)
    {
        var client = application.CreateClient();

        await Wait.UntilAsync(
            () => StoredJob.Of(application.Database, CatalogApplication.Job)?.Outcome is not null,
            "the first run of the job that syncs the catalog");

        await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        return client;
    }

    /// <summary>The file with one operator, beside whatever else a test writes into it.</summary>
    private static SettingsJson Operators(SettingsJson file) => file.WithJson("Application:Operators", $"[ \"{Olive}\" ]");

    /// <summary>The button of the screen that has the catalog synced, which must be there: what it says, and whether it is disabled.</summary>
    private static (string Says, bool Disabled) ButtonOf(IDocument page)
    {
        var button = Assert.Single(page.QuerySelectorAll("main form button[type='submit']"));

        return (CatalogBrowser.Said(button), button.HasAttribute("disabled"));
    }
}

/// <summary>What a reader finds on the catalog screen: the providers, the models of each, and the latest syncs.</summary>
internal static partial class CatalogBrowser
{
    /// <summary>A page as a browser reads it.</summary>
    public static IDocument Open(string markup) => new HtmlParser().ParseDocument(markup);

    /// <summary>What an element says, as it is read: its text, with every run of white space as one space.</summary>
    public static string Said(IElement? element) =>
        element is null ? string.Empty : Space().Replace(element.TextContent, " ").Trim();

    /// <summary>The names of the providers on the screen, in its order.</summary>
    public static IReadOnlyList<string> ProvidersOn(IDocument page) =>
        [.. page.QuerySelectorAll("main section[data-prov] h2").Select(Said)];

    /// <summary>The part of the screen that is about a provider, which must be there once.</summary>
    public static IElement SectionOf(IDocument page, string provider)
    {
        var sections = page.QuerySelectorAll("main section[data-prov]").Where(section => Said(section.QuerySelector("h2")) == provider).ToList();

        Assert.True(sections.Count == 1, $"The screen has {sections.Count} parts about {provider}:{Environment.NewLine}{page.Source.Text}");

        return sections[0];
    }

    /// <summary>What stands beside the name of a provider: where its sync stands, or that its latest one failed. Null when nothing does.</summary>
    public static string? StateOf(IElement section) =>
        section.QuerySelector(".panel-h")!.Children.Skip(1).Select(Said).SingleOrDefault();

    /// <summary>What the part of a provider says under its models: when its catalog was last synced, and that a later sync failed.</summary>
    public static string SyncedOf(IElement section) => Said(Assert.Single(section.QuerySelectorAll("p.fine.pf")));

    /// <summary>
    /// The models of a provider, in the order of the screen, each as what its row says: its
    /// name, with the mark of a new one, its identifier, its labels, its status, what stands
    /// under the status, and what else its provider says of it.
    /// </summary>
    public static IReadOnlyList<IReadOnlyList<string>> ModelsOf(IElement section) =>
    [
        .. section.QuerySelectorAll("[role='list'] > .mrow[role='listitem']").Select(model => (IReadOnlyList<string>)
        [
            Said(model.QuerySelector(".nm")),
            Said(model.QuerySelector("code")),
            string.Join(", ", model.QuerySelectorAll(".caps .chip").Select(Said)),
            Said(model.QuerySelector(".pill")),
            string.Join("; ", model.QuerySelectorAll(".ta-r > .fine").Select(Said)),
            Said(model.QuerySelector(".fine.span-all")),
        ]),
    ];

    /// <summary>The headings of the columns of the table of the latest syncs, each of which says what it heads.</summary>
    public static IReadOnlyList<string> RunColumnsOf(IDocument page) =>
        [.. page.QuerySelectorAll("main table thead th[scope='col']").Select(Said)];

    /// <summary>The latest syncs, the newest first, each as the texts of its cells: when and why, and then a cell for each provider.</summary>
    public static IReadOnlyList<IReadOnlyList<string>> RunsOf(IDocument page) =>
    [
        .. page.QuerySelectorAll("main table tbody tr").Select(run => (IReadOnlyList<string>)
            [Said(run.QuerySelector("th[scope='row']")), .. run.QuerySelectorAll("td").Select(Said)]),
    ];

    /// <summary>
    /// What a form left for the page, which pops up at its foot: how each notice is to be
    /// taken, by the name that the stylesheet knows the tone by, what it says, and what it adds.
    /// What the service tells its user while a page is open is no notice of a form.
    /// </summary>
    public static IReadOnlyList<(string Tone, string Title, string? Body)> NoticesOn(IDocument page) =>
    [
        .. page.QuerySelectorAll("[data-toasts] .toast:not([data-at])").Select(notice => (
            string.Join(' ', notice.ClassList.Where(name => name != "toast")),
            Said(notice.QuerySelector("b")),
            notice.QuerySelector(":scope > span") is { } body ? Said(body) : null)),
    ];

    [GeneratedRegex(@"\s+")]
    private static partial Regex Space();
}
