using System.Net;
using AngleSharp.Dom;
using Ecnanib.Agents;
using Ecnanib.Credentials;
using Ecnanib.Shared;
using Ecnanib.Tests.Accessibility;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Agents;
using Ecnanib.Tests.BackgroundWork;
using Microsoft.AspNetCore.Hosting;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.Experience;

/// <summary>
/// Role by strength: the system shows the strongest candidate for each role, and lets the user
/// apply the recommended team in one action (FR-TEAM-4). The experience screen shows the
/// recommended team of the agent that is chosen in its address, and its button applies it: for
/// an agent in Live only when its user was asked once more (FR-UI-3), and only the team that the
/// page showed. See "The screens" in docs/experience.md and "Applying the recommended team" in
/// docs/agents.md.
/// </summary>
/// <remarks>
/// The application of these tests damps by 4 and takes 4 samples as enough, so that a slice of
/// 4 samples has half of its measure as its score. Its board shows a score from 2 users and 4
/// samples on. The action itself is held by <c>ApplyTeamTests</c>: these tests press the button
/// of the screen, as a signed-in user does, and read what the screen says of each way that the
/// action ends.
/// </remarks>
public class RecommendedTeamPageTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private const string TeamModel = StoredAgentRows.TeamModel;
    private const string Stronger = "claude-b";

    private const string ApplyForm = "apply-team";
    private const string Shown = "shown";
    private const string Confirmed = "confirmed-for-live";

    private static readonly string[] Unchanged =
    [
        "MarketAnalyst: claude-test-model", "SentimentAnalyst: claude-test-model", "Strategist: claude-test-model", "RiskManager: claude-test-model",
    ];

    private static readonly string[] Recommended =
    [
        "MarketAnalyst: claude-b", "SentimentAnalyst: claude-test-model", "Strategist: claude-b", "RiskManager: claude-test-model",
    ];

    // Between two hours, so that the job that checks the stored keys is not due at the start.
    private static readonly DateTimeOffset Morning = new(2026, 11, 17, 9, 20, 0, TimeSpan.Zero);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task The_screen_shows_the_recommended_team_of_the_agent_that_is_chosen_and_one_press_applies_it()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var agent = await MeasuredAsync(application, user.Id);
        var stronger = await application.GiveModelAsync("claude", Stronger, Morning);
        var address = $"{ExperienceBrowser.Screen}?agent={agent}";

        // With no agent chosen, the screen says to choose one, in the place of the team, and
        // has no button to press.
        var before = ExperienceBrowser.Open(await client.PageAsync(ExperienceBrowser.Screen));

        Assert.Equal("Choose an agent to see its recommended team.", ExperienceBrowser.Said(before.QuerySelector("#x-team")));
        Assert.Equal(["Choose an agent", "Swing"], before.QuerySelectorAll("#x-agent option").Select(ExperienceBrowser.Said));
        Assert.Equal(("Apply to this agent", true), ButtonOf(before));
        Assert.Empty(before.QuerySelectorAll("main form[method='post']"));

        // The choice of the agent is a form that asks for the screen by an address.
        var choice = before.QuerySelector("#x-agent")!.Closest("form")!;

        Assert.Equal(("get", "/experience", true, "agent"), (choice.GetAttribute("method"), choice.GetAttribute("action"), choice.HasAttribute("data-auto"), before.QuerySelector("#x-agent")!.GetAttribute("name")));
        Assert.Equal("Agent", ExperienceBrowser.Said(before.QuerySelector("label[for='x-agent']")));

        var page = await client.PageAsync(address);
        var screen = ExperienceBrowser.Open(page);

        // Each role with the model that it is recommended, or the one that it keeps, the score
        // that the model is gone by, with its sample and which data it is of (FR-EXP-9), and how
        // that stands to what the role has. The other model was right 4 times of 4 as the
        // Market Analyst, and the one of the team 3 times of 4: half of 50 and of 25 points. As
        // the Strategist the other model made 1 R on each of 4 plans. Nothing is measured for
        // the Sentiment Analyst, and the Risk Manager has a sample and no measure.
        Assert.Equal("Recommended team", ExperienceBrowser.Said(screen.QuerySelector("#x-team")!.Closest("section")!.QuerySelector("h2")));
        Assert.Equal(
            [
                ["Market Analyst", Stronger, "Strength +25 percentage points from 4 samples, Demo data", "Now: claude-test-model, +12.5 percentage points"],
                ["Sentiment Analyst", TeamModel, "Not enough data to recommend", "Already in place"],
                ["Strategist", Stronger, "Strength +0.5 R from 4 samples, Demo data", "Now: claude-test-model, not enough data"],
                ["Risk Manager", TeamModel, "Not enough data to recommend", "Already in place"],
            ],
            ExperienceBrowser.TeamOn(screen));

        // What the team is of: the market and the timeframe of the agent, and the rule.
        Assert.Contains(
            "For Spot on 1H, by your own agents’ results. Each role goes to the strongest model with at least 4 samples, among the models that "
            + "your own keys can use, when it scores above the model that the role has. A score is of Live data where there is enough, and otherwise of Demo data.",
            AgentBrowser.Read(page));

        // The agent is in Demo, which its badge says beside its name, and is asked about nothing more.
        Assert.Equal("DEMO", ExperienceBrowser.Said(screen.QuerySelector("main .x-acts .mode")));
        Assert.Null(screen.QuerySelector($"main input[name='{Confirmed}']"));

        // The button carries the team that the page shows.
        Assert.Equal(("Apply to this agent", false), ButtonOf(screen));
        Assert.Equal($"market-analyst={stronger},strategist={stronger}", ShownOn(screen));
        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, agent));

        // One press gives each role its model. The screen answers with itself, by its own
        // address, so a reload sends no form again, and says what it did in a notice.
        using var applied = await PressAsync(client, address, page);
        var after = ExperienceBrowser.Open(await applied.Content.ReadAsStringAsync(Cancellation));

        Assert.Equal(HttpStatusCode.OK, applied.StatusCode);
        Assert.Equal(address, applied.RequestMessage!.RequestUri!.PathAndQuery);
        Assert.Equal(
            ("Team updated for Swing", "2 roles reassigned by strength. The new team works from the next cycle."),
            ExperienceBrowser.NoticeOn(after));
        Assert.Equal(Recommended, StoredAgentRole.Told(application.Database, agent));

        // Each role has its strongest candidate now, and there is nothing to press.
        Assert.Equal(
            [
                ["Market Analyst", Stronger, "Strength +25 percentage points from 4 samples, Demo data", "Already in place"],
                ["Sentiment Analyst", TeamModel, "Not enough data to recommend", "Already in place"],
                ["Strategist", Stronger, "Strength +0.5 R from 4 samples, Demo data", "Already in place"],
                ["Risk Manager", TeamModel, "Not enough data to recommend", "Already in place"],
            ],
            ExperienceBrowser.TeamOn(after));
        Assert.Equal(("Team already matches", true), ButtonOf(after));
        Assert.Empty(after.QuerySelectorAll("main form[method='post']"));
        Assert.Null(after.QuerySelector("main .form-error"));

        // The notice is said once.
        Assert.Null(ExperienceBrowser.NoticeOn(ExperienceBrowser.Open(await client.PageAsync(address))));
    }

    [Fact]
    public async Task The_team_is_of_the_market_and_the_timeframe_of_the_agent_whatever_the_screen_is_filtered_by()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var agent = await MeasuredAsync(application, user.Id);
        var daily = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2), name: "Daily", symbol: "SOLUSDT", timeframe: Timeframe.OneDay);

        // The screen is of Futures on 4 hours, in Live, and of the Risk Manager. The team of
        // the agent is recommended by the scores of Spot on the hour all the same.
        var filtered = await client.PageAsync($"{ExperienceBrowser.Screen}?role=risk-manager&mode=live&market=futures&tf=4H&agent={agent}");
        var screen = ExperienceBrowser.Open(filtered);

        Assert.Equal(
            [Stronger, TeamModel, Stronger, TeamModel],
            ExperienceBrowser.TeamOn(screen).Select(role => role[1]));
        Assert.Contains("For Spot on 1H, by your own agents’ results.", AgentBrowser.Read(filtered));

        // The form of the choice carries the other choices of the address along.
        Assert.Equal(
            ["role=risk-manager", "mode=live", "market=futures", "tf=4H"],
            screen.QuerySelector("#x-agent")!.Closest("form")!.QuerySelectorAll("input[type='hidden']")
                .Select(field => $"{field.GetAttribute("name")}={field.GetAttribute("value")}"));

        // Nothing is measured on the timeframe of the other agent: no role is recommended a
        // model, and its team already matches.
        var ofDaily = ExperienceBrowser.Open(await client.PageAsync($"{ExperienceBrowser.Screen}?agent={daily}"));

        Assert.All(
            ExperienceBrowser.TeamOn(ofDaily),
            role => Assert.Equal((TeamModel, "Not enough data to recommend", "Already in place"), (role[1], role[2], role[3])));
        Assert.Equal(("Team already matches", true), ButtonOf(ofDaily));
        Assert.Contains("For Spot on 1D, by your own agents’ results.", ExperienceBrowser.Said(ofDaily.QuerySelector("main")));
    }

    [Fact]
    public async Task For_an_agent_in_Live_the_button_asks_once_more_with_a_box_and_stores_nothing_until_it_is_ticked()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var agent = await MeasuredAsync(application, user.Id, mode: TradingMode.Live);
        var address = $"{ExperienceBrowser.Screen}?agent={agent}";

        var page = await client.PageAsync(address);
        var screen = ExperienceBrowser.Open(page);

        // The agent is in Live, which its badge says, whatever mode the screen is of. Its
        // scores are of Demo data, where everything was measured, and say so (FR-EXP-9).
        Assert.Equal("LIVE", ExperienceBrowser.Said(screen.QuerySelector("main .x-acts .mode.live")));
        Assert.Equal("Strength +0.5 R from 4 samples, Demo data", ExperienceBrowser.TeamOn(screen)[2][2]);

        // The form has a box to tick, with a label that says what it confirms.
        var box = screen.QuerySelector($"main form[method='post'] input[type='checkbox'][name='{Confirmed}']")!;

        Assert.Equal("true", box.GetAttribute("value"));
        Assert.False(box.HasAttribute("checked"));
        Assert.Equal(
            "I understand this changes the team of an agent that trades in Live",
            ExperienceBrowser.Said(screen.QuerySelector($"label[for='{box.Id}']")));

        // Pressed without it, nothing is stored, and the screen says why, with the form again.
        using (var unconfirmed = await PressAsync(client, address, page))
        {
            var answer = ExperienceBrowser.Open(await unconfirmed.Content.ReadAsStringAsync(Cancellation));

            Assert.Equal(HttpStatusCode.OK, unconfirmed.StatusCode);
            Assert.Equal(
                "Nothing was changed. Swing trades in Live: tick the box to confirm the change of its team, and apply again.",
                ExperienceBrowser.Said(Assert.Single(answer.QuerySelectorAll("main p.form-error[role='alert']"))));
            Assert.Null(ExperienceBrowser.NoticeOn(answer));
            Assert.NotNull(answer.QuerySelector($"main form[method='post'] input[name='{Confirmed}']"));
            Assert.Equal(("Apply to this agent", false), ButtonOf(answer));
        }

        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, agent));

        // With the box ticked, the team is stored, and the agent stays in Live as it was.
        using var confirmed = await PressAsync(client, address, page, (Confirmed, "true"));
        var after = ExperienceBrowser.Open(await confirmed.Content.ReadAsStringAsync(Cancellation));

        Assert.Equal(address, confirmed.RequestMessage!.RequestUri!.PathAndQuery);
        Assert.Equal(
            ("Team updated for Swing", "2 roles reassigned by strength. The new team works from the next cycle."),
            ExperienceBrowser.NoticeOn(after));
        Assert.Equal(Recommended, StoredAgentRole.Told(application.Database, agent));
        Assert.Equal(("Live", "Running"), (StoredAgent.Named(application.Database, "Swing").Mode, StoredAgent.Named(application.Database, "Swing").State));
    }

    [Fact]
    public async Task A_team_that_is_recommended_otherwise_by_the_time_the_button_is_pressed_is_not_stored_and_the_screen_shows_what_is_recommended_now()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var agent = await MeasuredAsync(application, user.Id);
        var third = await application.GiveModelAsync("claude", "claude-c", Morning);
        await application.LetKeyUseAsync(user.Id, "claude", "claude-c", Morning);

        var address = $"{ExperienceBrowser.Screen}?agent={agent}";
        var page = await client.PageAsync(address);

        Assert.Equal(Stronger, ExperienceBrowser.TeamOn(ExperienceBrowser.Open(page))[0][1]);

        // The scores change before the button is pressed: a third model is the strongest
        // Market Analyst now, right 12 times of 12.
        await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, third, Morning.AddHours(-3), matched: 12, missed: 0);

        const string changed =
            "Nothing was changed. The recommended team is not the one that this page showed: the strength scores, the models of the roles, "
            + "or the market or the timeframe of the agent have changed since. Below is what is recommended now.";

        string now;

        using (var stale = await PressAsync(client, address, page))
        {
            now = await stale.Content.ReadAsStringAsync(Cancellation);

            var answer = ExperienceBrowser.Open(now);

            // Nothing that its user did not see is stored. The screen says so, and shows the
            // team that is recommended now, with a button that carries that one.
            Assert.Equal(HttpStatusCode.OK, stale.StatusCode);
            Assert.Equal(changed, ExperienceBrowser.Said(Assert.Single(answer.QuerySelectorAll("main p.form-error[role='alert']"))));
            Assert.Equal(
                ["Market Analyst", "claude-c", "Strength +37.5 percentage points from 12 samples, Demo data", "Now: claude-test-model, +12.5 percentage points"],
                ExperienceBrowser.TeamOn(answer)[0]);
            Assert.StartsWith($"market-analyst={third},", ShownOn(answer));
        }

        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, agent));

        // So is it for a button that carries a team which no page wrote, and for one that carries none.
        foreach (var made in new[] { "strategist=1", string.Empty, $"strategist={third}" })
        {
            using var forged = await PressAsync(client, address, now, (Shown, made));

            Assert.Equal(changed, ExperienceBrowser.Said(ExperienceBrowser.Open(await forged.Content.ReadAsStringAsync(Cancellation)).QuerySelector("main p.form-error")));
        }

        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, agent));

        // The button of the screen as it is now stores what it shows.
        using var applied = await PressAsync(client, address, now);

        Assert.Equal(
            ("Team updated for Swing", "2 roles reassigned by strength. The new team works from the next cycle."),
            ExperienceBrowser.NoticeOn(ExperienceBrowser.Open(await applied.Content.ReadAsStringAsync(Cancellation))));
        Assert.Equal(
            ["MarketAnalyst: claude-c", "SentimentAnalyst: claude-test-model", "Strategist: claude-b", "RiskManager: claude-test-model"],
            StoredAgentRole.Told(application.Database, agent));
    }

    [Fact]
    public async Task A_role_that_cannot_be_given_its_model_keeps_every_role_as_it_is_and_the_screen_says_which_and_why()
    {
        var keyModels = new KeyModelsThatChange();

        using var application = Application(keyModels);
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var agent = await MeasuredAsync(application, user.Id);
        var third = await application.GiveModelAsync("claude", "claude-c", Morning);
        await application.LetKeyUseAsync(user.Id, "claude", "claude-c", Morning);

        // The third model scores highest as the Market Analyst, so it is what that role is
        // recommended, and the Strategist is recommended the second.
        await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, third, Morning.AddHours(-3), matched: 12, missed: 0);

        var address = $"{ExperienceBrowser.Screen}?agent={agent}";
        var page = await client.PageAsync(address);

        Assert.Equal(["claude-c", TeamModel, Stronger, TeamModel], ExperienceBrowser.TeamOn(ExperienceBrowser.Open(page)).Select(role => role[1]));

        // The provider stops listing the third model to her key as the button is pressed: after
        // the team was recommended, and before it is held to her key.
        var asked = 0;

        keyModels.AfterAnswer = async () =>
        {
            if (Interlocked.Increment(ref asked) == 1)
            {
                await using var context = await application.Contexts.CreateDbContextAsync(Cancellation);

                await context.Set<AiCredential>()
                    .Where(credential => credential.UserId == user.Id)
                    .ExecuteUpdateAsync(
                        row => row.SetProperty(credential => credential.AccessibleModels, new[] { TeamModel, Stronger }), Cancellation);
            }
        };

        using var refused = await PressAsync(client, address, page);
        var answer = ExperienceBrowser.Open(await refused.Content.ReadAsStringAsync(Cancellation));

        // All of the team is stored or nothing of it: the Strategist, whose model her key can
        // use, is not given it either. The screen says which role stands in the way, and why.
        Assert.Equal(HttpStatusCode.OK, refused.StatusCode);
        Assert.Equal(
            "Nothing was changed: a team is applied whole, or not at all. The Market Analyst cannot be given the model that it is recommended: "
            + "your key for the provider of that model cannot use it.",
            ExperienceBrowser.Said(Assert.Single(answer.QuerySelectorAll("main p.form-error[role='alert']"))));
        Assert.Null(ExperienceBrowser.NoticeOn(answer));
        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, agent));

        // The screen is back with what is recommended now: a model that her key cannot use is
        // no candidate, so the Market Analyst is recommended the strongest that it can be given.
        Assert.Equal([Stronger, TeamModel, Stronger, TeamModel], ExperienceBrowser.TeamOn(answer).Select(role => role[1]));
        Assert.Equal(("Apply to this agent", false), ButtonOf(answer));
    }

    [Fact]
    public async Task An_agent_that_is_gone_or_is_of_another_user_is_not_found_and_the_screen_says_that_nothing_was_changed()
    {
        using var application = Application();
        using var adasBrowser = application.CreateClient();
        using var gracesBrowser = application.CreateClient();
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        await adasBrowser.SignInAsync(Ada);
        await gracesBrowser.SignInAsync(Grace);

        var adas = await MeasuredAsync(application, ada.Id);

        // Grace has scores of her own that would recommend the same, and a key that can use the
        // model: nothing but the owner stands between her and the agent.
        var graces = await MeasuredAsync(application, grace.Id, name: "Hers");

        var gracesPage = await gracesBrowser.PageAsync($"{ExperienceBrowser.Screen}?agent={graces}");

        // The button of her own screen, sent for the agent of Ada: with the box ticked as well.
        using (var others = await PressAsync(gracesBrowser, $"{ExperienceBrowser.Screen}?agent={adas}", gracesPage, (Confirmed, "true")))
        {
            var answer = ExperienceBrowser.Open(await others.Content.ReadAsStringAsync(Cancellation));

            // Not found, like an agent that does not exist: the answer does not tell the two
            // apart. The screen is there with no agent chosen, and says that nothing was changed.
            Assert.Equal(ExperienceBrowser.Screen, others.RequestMessage!.RequestUri!.PathAndQuery);
            Assert.Equal(("That agent is no longer there", "Nothing was changed."), ExperienceBrowser.NoticeOn(answer));
            Assert.DoesNotContain("Swing", ExperienceBrowser.Said(answer.QuerySelector("main")));
        }

        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, adas));
        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, graces));

        // Ada deletes her agent on another browser, and presses the button of the page that
        // she had open.
        var address = $"{ExperienceBrowser.Screen}?role=market-analyst&agent={adas}";
        var adasPage = await adasBrowser.PageAsync(address);

        await application.DeleteAgentAsync(adas);

        using var gone = await PressAsync(adasBrowser, address, adasPage);
        var said = ExperienceBrowser.Open(await gone.Content.ReadAsStringAsync(Cancellation));

        // The screen as it was, without the agent that is gone.
        Assert.Equal(HttpStatusCode.OK, gone.StatusCode);
        Assert.Equal($"{ExperienceBrowser.Screen}?role=market-analyst", gone.RequestMessage!.RequestUri!.PathAndQuery);
        Assert.Equal(("That agent is no longer there", "Nothing was changed."), ExperienceBrowser.NoticeOn(said));
        Assert.Equal("Create an agent to see a recommended team.", ExperienceBrowser.Said(said.QuerySelector("#x-team")));
    }

    [Fact]
    public async Task A_button_that_is_pressed_where_nothing_is_recommended_changes_nothing_and_is_answered_all_the_same()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var agent = await MeasuredAsync(application, user.Id);
        var address = $"{ExperienceBrowser.Screen}?agent={agent}";
        var page = await client.PageAsync(address);

        // Pressed twice: the second press carries the team of a page that is no longer what is
        // recommended, and stores nothing. The form is on the page whenever one is posted, so
        // the press is answered, whatever the screen shows by then.
        using (var first = await PressAsync(client, address, page))
        {
            Assert.Equal(address, first.RequestMessage!.RequestUri!.PathAndQuery);
        }

        using (var second = await PressAsync(client, address, page))
        {
            var answer = ExperienceBrowser.Open(await second.Content.ReadAsStringAsync(Cancellation));

            Assert.Equal(HttpStatusCode.OK, second.StatusCode);
            Assert.StartsWith(
                "Nothing was changed. The recommended team is not the one that this page showed",
                ExperienceBrowser.Said(answer.QuerySelector("main p.form-error[role='alert']")));
            Assert.Equal(("Team already matches", true), ButtonOf(answer));
        }

        Assert.Equal(Recommended, StoredAgentRole.Told(application.Database, agent));

        // A button that carries a team of no role, for an agent that is recommended nothing:
        // there is nothing to change, and the screen says that.
        using (var nothing = await PressAsync(client, address, page, (Shown, string.Empty)))
        {
            Assert.Equal(
                "Nothing was changed: no role of this agent is recommended another model than it has.",
                ExperienceBrowser.Said(ExperienceBrowser.Open(await nothing.Content.ReadAsStringAsync(Cancellation)).QuerySelector("main p.form-error[role='alert']")));
        }

        // And the button of no agent leads to the screen, and changes nothing.
        using var ofNone = await PressAsync(client, ExperienceBrowser.Screen, page);
        var screen = ExperienceBrowser.Open(await ofNone.Content.ReadAsStringAsync(Cancellation));

        Assert.Equal(ExperienceBrowser.Screen, ofNone.RequestMessage!.RequestUri!.PathAndQuery);
        Assert.Equal("Choose an agent to see its recommended team.", ExperienceBrowser.Said(screen.QuerySelector("#x-team")));
        Assert.Null(ExperienceBrowser.NoticeOn(screen));
        Assert.Equal(Recommended, StoredAgentRole.Told(application.Database, agent));
    }

    [Fact]
    public async Task A_press_without_the_token_of_its_page_changes_nothing()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        var agent = await MeasuredAsync(application, user.Id);
        var address = $"{ExperienceBrowser.Screen}?agent={agent}";
        var shown = ShownOn(ExperienceBrowser.Open(await client.PageAsync(address)));

        // Something that is not the page sends the form, with a token that the page did not give.
        using var forged = await client.SendFormAsync(address, ApplyForm, "not-the-token", (Shown, shown));

        Assert.Equal(HttpStatusCode.BadRequest, forged.StatusCode);
        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, agent));
    }

    [Fact]
    public async Task In_the_scope_of_the_platform_the_team_is_recommended_from_the_board_and_given_only_what_the_users_own_key_can_use()
    {
        using var application = Application();
        using var client = application.CreateClient();

        await application.GiveModelAsync("claude", TeamModel, Morning);
        var stronger = await application.GiveModelAsync("claude", Stronger, Morning);
        var strongest = await application.GiveModelAsync("claude", "claude-c", Morning);

        // Ada has an agent, a key that can use two of the three models, and nothing measured
        // of her own.
        var ada = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);
        await client.ChoosesAsync(TradingMode.Demo);

        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-2), name: "Swing", state: AgentState.Running);
        await application.LetKeyUseAsync(ada.Id, "claude", Stronger, Morning);

        // On the board, two other users executed two plans each with the second model as the
        // Strategist, which made 1 R each, and two each with the third, which made 3 R each.
        var contributors = await application.GiveContributorsAsync(users: 2, tradesEach: 2, Morning.AddHours(-3), [(Role.Strategist, stronger)]);

        foreach (var (user, contributing) in contributors)
        {
            await application.GiveTradesAsync(user.Id, contributing, count: 2, Morning.AddHours(-6), [(Role.Strategist, strongest)], resultInR: 3m);
        }

        // By her own scores she is recommended nothing: nothing of what the agents of anyone
        // else did is in them (NFR-SEC-3).
        var own = ExperienceBrowser.Open(await client.PageAsync($"{ExperienceBrowser.Screen}?agent={agent}"));

        Assert.All(ExperienceBrowser.TeamOn(own), role => Assert.Equal((TeamModel, "Not enough data to recommend"), (role[1], role[2])));
        Assert.Equal(("Team already matches", true), ButtonOf(own));

        // By the board, both models have a score as the Strategist, the third the higher one.
        // Her key cannot use the third, so the role is recommended the second: 1 R, of which 4
        // samples leave half. The table of strength shows both, in the order of the models.
        var address = $"{ExperienceBrowser.Platform}&agent={agent}";
        var page = await client.PageAsync(address);
        var screen = ExperienceBrowser.Open(page);

        Assert.Equal(
            [
                [Stronger, "4", "+1.00R average", string.Empty, "+0.50", "4", "100%", "+1.00R"],
                ["claude-c", "4", "+3.00R average", string.Empty, "+1.50", "4", "100%", "+3.00R"],
            ],
            ExperienceBrowser.StrengthsOn(screen));
        Assert.Equal(
            [
                ["Market Analyst", TeamModel, "Not enough data to recommend", "Already in place"],
                ["Sentiment Analyst", TeamModel, "Not enough data to recommend", "Already in place"],
                ["Strategist", Stronger, "Strength +0.5 R from 4 samples, Demo data", "Now: claude-test-model, not enough data"],
                ["Risk Manager", TeamModel, "Not enough data to recommend", "Already in place"],
            ],
            ExperienceBrowser.TeamOn(screen));
        Assert.Contains("For Spot on 1H, by the platform-wide results.", AgentBrowser.Read(page));

        // The scope names her own agent, and nobody else: no user, and no agent of one.
        Assert.All(contributors, contributor =>
        {
            Assert.DoesNotContain(contributor.User.Email, page, StringComparison.OrdinalIgnoreCase);
            Assert.DoesNotContain(contributor.User.Id.ToString(), page, StringComparison.OrdinalIgnoreCase);
            Assert.DoesNotContain(contributor.AgentId.ToString(), page, StringComparison.OrdinalIgnoreCase);
        });

        // One press gives the role its model, and the screen stays in the scope of the platform.
        using var applied = await PressAsync(client, address, page);
        var after = ExperienceBrowser.Open(await applied.Content.ReadAsStringAsync(Cancellation));

        Assert.Equal(address, applied.RequestMessage!.RequestUri!.PathAndQuery);
        Assert.Equal(
            ("Team updated for Swing", "1 role reassigned by strength. The new team works from the next cycle."),
            ExperienceBrowser.NoticeOn(after));
        Assert.Equal(
            ["MarketAnalyst: claude-test-model", "SentimentAnalyst: claude-test-model", "Strategist: claude-b", "RiskManager: claude-test-model"],
            StoredAgentRole.Told(application.Database, agent));
        Assert.Equal(("Team already matches", true), ButtonOf(after));
    }

    [Fact]
    public async Task The_screen_keeps_to_the_rules_of_accessible_markup_in_each_of_its_states()
    {
        using var application = Application();
        using var client = application.CreateClient();
        var user = await application.RegisterVerifiedAsync(Ada);
        await client.SignInAsync(Ada);

        const string screen = ExperienceBrowser.Screen;

        // The frame that every page stands in is held by the tests of the layout and of the
        // accessibility of every screen. What is asked here is the content of this screen: that
        // it breaks no rule which a page of the same frame with other content does not break.
        var frame = AccessibleMarkup.Read(await client.PageAsync("/account"));

        void Holds(string address, string page)
        {
            var read = AccessibleMarkup.Read(page);
            var findings = AccessibilityRules.Markup
                .SelectMany(rule => AccessibleMarkup.FindingsOn(read, rule).Except(AccessibleMarkup.FindingsOn(frame, rule), StringComparer.Ordinal))
                .ToList();

            Assert.True(
                findings.Count == 0,
                $"The page at {address} {string.Join($"{Environment.NewLine}The page at {address} ", findings)}");

            // The mark of a model and the bar of a strength say in a title what a pointer that
            // rests on them is shown, as the reference design has it. Each says the same as its
            // name, which a screen reader reads and which the page writes beside it as text: a
            // title alone would be shown to no keyboard.
            Assert.All(
                read.QuerySelectorAll("main [title]"),
                titled => Assert.Equal(("img", titled.GetAttribute("title")), (titled.GetAttribute("role"), titled.GetAttribute("aria-label"))));
        }

        // With nothing to show, in either scope and in either mode.
        foreach (var address in new[] { screen, $"{screen}?mode=live", ExperienceBrowser.Platform, $"{ExperienceBrowser.Platform}&role=risk-manager&market=futures&tf=4H&period=30" })
        {
            Holds(address, await client.PageAsync(address));
        }

        // With figures in every table, for each role: a bar, a row with not enough data, and a
        // measure that cannot be said. With an agent in Demo and one in Live, whose form has a box.
        var demo = await MeasuredAsync(application, user.Id);
        var live = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2), name: "Real", symbol: "ETHUSDT", state: AgentState.Running, mode: TradingMode.Live);

        foreach (var address in new[]
                 {
                     screen,
                     $"{screen}?role=market-analyst",
                     $"{screen}?role=sentiment-analyst",
                     $"{screen}?role=risk-manager&market=spot&tf=1H",
                     $"{screen}?agent={demo}",
                     $"{screen}?agent={live}",
                     $"{ExperienceBrowser.Platform}&agent={demo}",
                 })
        {
            Holds(address, await client.PageAsync(address));
        }

        // And as the screen answers a press that stored nothing, with why.
        var pressed = $"{screen}?agent={live}";

        using var unconfirmed = await PressAsync(client, pressed, await client.PageAsync(pressed));
        var answer = await unconfirmed.Content.ReadAsStringAsync(Cancellation);

        Assert.Contains("tick the box to confirm the change of its team", answer);
        Holds(pressed, answer);
    }

    /// <summary>What the button of the recommended team says on a screen, and whether it cannot be pressed.</summary>
    private static (string Says, bool Disabled) ButtonOf(IDocument screen) =>
        (ExperienceBrowser.Said(screen.QuerySelector("main #x-apply")), screen.QuerySelector("main #x-apply")!.HasAttribute("disabled"));

    /// <summary>The team that the button of a screen carries, as its form writes it.</summary>
    private static string ShownOn(IDocument screen) =>
        screen.QuerySelector($"main form[method='post'] input[type='hidden'][name='{Shown}']")!.GetAttribute("value")!;

    /// <summary>
    /// Presses the button of the recommended team as a browser does: with the token of the page
    /// that it was read on and the team that the page carries, unless the test says another, and
    /// with what the test says besides. It follows where the answer leads.
    /// </summary>
    private static Task<HttpResponseMessage> PressAsync(HttpClient client, string address, string page, params (string Name, string Value)[] fields)
    {
        var carried = fields.Any(field => field.Name == Shown)
            ? fields
            : [(Shown, ExperienceBrowser.Open(page).QuerySelector($"main input[name='{Shown}']")?.GetAttribute("value") ?? string.Empty), .. fields];

        return client.SendFormAsync(address, ApplyForm, Browser.AntiforgeryTokenIn(page), carried);
    }

    /// <summary>
    /// Gives a user a running agent on Spot, on the hour, whose roles all have the model of the
    /// tests, and what its roles are measured by: as the Market Analyst, another model of Claude
    /// was right 4 times of 4 and the model of the tests 3 times of 4, and as the Strategist the
    /// other model made 1 R on each of 4 plans, which the model of the tests approved as the
    /// Risk Manager. The key of the user can use the other model.
    /// </summary>
    /// <returns>The id of the agent.</returns>
    private static async Task<Guid> MeasuredAsync(
        AccountsApplication application, Guid userId, TradingMode mode = TradingMode.Demo, string name = "Swing")
    {
        var agent = await application.GiveAgentAsync(userId, Morning.AddDays(-2), name: name, state: AgentState.Running, mode: mode);
        var team = await application.GiveModelAsync("claude", TeamModel, Morning);
        var stronger = await application.GiveModelAsync("claude", Stronger, Morning);

        await application.LetKeyUseAsync(userId, "claude", Stronger, Morning);

        await application.GiveCallsAsync(userId, agent, Role.MarketAnalyst, stronger, Morning.AddHours(-5), matched: 4, missed: 0, mode: TradingMode.Demo);
        await application.GiveCallsAsync(userId, agent, Role.MarketAnalyst, team, Morning.AddHours(-30), matched: 3, missed: 1, mode: TradingMode.Demo);

        foreach (var hour in Enumerable.Range(0, 4))
        {
            await application.GiveTradeAsync(
                userId,
                agent,
                Morning.AddHours(-10 + hour),
                resultInR: 1m,
                mode: TradingMode.Demo,
                roles: [(Role.Strategist, stronger), (Role.RiskManager, team)]);
        }

        return agent;
    }

    /// <summary>
    /// The application, with a minimum sample and a damping that a test reaches with a few rows,
    /// a board that shows a score from 2 users and 4 samples on, and, where a test has one,
    /// something that stands before what says which models a user's key can use.
    /// </summary>
    private static AccountsApplication Application(KeyModelsThatChange? keyModels = null) =>
        AgentsApplication.With(
            new StandInMarketData(),
            new TestClock(Morning),
            settings: file => file
                .With("Experience:MinSamples", 4)
                .With("Experience:Damping", 4)
                .With("Experience:Board:MinUsers", 2)
                .With("Experience:Board:MinTrades", 4),
            host: builder => builder.ConfigureServices(services =>
            {
                if (keyModels is null)
                {
                    return;
                }

                // What the application asks is the test's, which asks what the application registered.
                var registered = services.Last(service => service.ServiceType == typeof(IKeyModels));

                services.AddSingleton<IKeyModels>(provider =>
                {
                    keyModels.Real = (IKeyModels)registered.ImplementationFactory!(provider);

                    return keyModels;
                });
            }));

    /// <summary>
    /// Stands before what says which models a user can select: it answers as the application
    /// does, and lets a test change something once an answer is given, as a provider stops
    /// listing a model to a key between two questions.
    /// </summary>
    private sealed class KeyModelsThatChange : IKeyModels
    {
        /// <summary>What the application registered, which answers.</summary>
        public IKeyModels? Real { get; set; }

        /// <summary>What a test does after the models that a user can select were said.</summary>
        public Func<Task>? AfterAnswer { get; set; }

        public async Task<IReadOnlyList<ProviderModels>> SelectableAsync(Guid userId, CancellationToken cancellationToken)
        {
            var answer = await Real!.SelectableAsync(userId, cancellationToken);

            if (AfterAnswer is { } after)
            {
                await after();
            }

            return answer;
        }

        public Task<ModelBlock?> BlockForAsync(Guid userId, Guid modelId, CancellationToken cancellationToken) =>
            Real!.BlockForAsync(userId, modelId, cancellationToken);
    }
}
