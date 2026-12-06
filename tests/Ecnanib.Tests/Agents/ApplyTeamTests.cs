using System.Security.Claims;
using Ecnanib.Accounts;
using Ecnanib.Agents;
using Ecnanib.Credentials;
using Ecnanib.Experience;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.BackgroundWork;
using Ecnanib.Tests.Experience;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Http;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.Agents;

/// <summary>
/// Role by strength: the system shows the strongest candidate for each role, and lets the user
/// apply the recommended team in one action or override any role (FR-TEAM-4). Team changes apply
/// from the next cycle (FR-AGT-8). See "Role by strength" in docs/agents.md.
/// </summary>
/// <remarks>
/// The application of these tests damps by 4 and takes 4 samples as enough, so that a slice of
/// 4 samples has half of its measure as its score. Its board shows a score from 2 users and 4
/// samples on. The action is asked of the service itself, with a request that is signed in, as
/// a page asks it.
/// </remarks>
public class ApplyTeamTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private const string TeamModel = StoredAgentRows.TeamModel;
    private const string Stronger = "claude-b";

    private const string AppliedTemplate =
        "User {UserId} gave {RoleCount} roles of agent {AgentId} the models that they are recommended, by the strength scores of {StrengthScope}";

    private const string RefusedTemplate =
        "The role {Role} of agent {AgentId} of user {UserId} was not given the model that it is recommended: {RoleProblem}";

    private static readonly string[] Unchanged =
    [
        "MarketAnalyst: claude-test-model", "SentimentAnalyst: claude-test-model", "Strategist: claude-test-model", "RiskManager: claude-test-model",
    ];

    private static readonly string[] Recommended =
    [
        "MarketAnalyst: claude-b", "SentimentAnalyst: claude-test-model", "Strategist: claude-b", "RiskManager: claude-test-model",
    ];

    private static readonly DateTimeOffset Morning = new(2026, 11, 17, 9, 20, 0, TimeSpan.Zero);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task One_action_gives_each_role_its_recommended_model_and_changes_nothing_else_of_the_agent()
    {
        var exposure = new StandInExposure();
        using var application = Application(exposure: exposure);
        var user = await application.RegisterVerifiedAsync(Ada);
        var agent = await MeasuredAsync(application, user.Id);

        // The agent runs, and holds a position: a team change of its user waits for neither,
        // and applies from the next cycle (FR-AGT-8).
        exposure.Holds(agent);

        var before = StoredAgent.Named(application.Database, "Swing");

        var result = await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: false);

        // The Market Analyst and the Strategist are given the model that scores above the one
        // they had. Nothing is measured for the Sentiment Analyst, and the Risk Manager has a
        // sample and no measure: both keep what they have (FR-EXP-4).
        Assert.Equal(ApplyTeamOutcome.Applied, result.Outcome);
        Assert.Equal([Role.MarketAnalyst, Role.Strategist], result.Changed);
        Assert.Empty(result.Problems);
        Assert.Equal(Recommended, StoredAgentRole.Told(application.Database, agent));

        // Nothing else of the agent is written: its settings, its state, and when the service
        // last reassigned a role of it are as they were, and its state has no new change.
        Assert.Equal(before, StoredAgent.Named(application.Database, "Swing"));
        Assert.Equal(("Running", null), (before.State, before.RolesReassignedAt));
        Assert.Single(StoredAgentStateChange.Of(application.Database, agent));

        // It is what the form of the agent recommends, and what its button would save.
        var recommendations = await application.StoredAgents.RoleRecommendationsAsync(RequestOf(user.Id), Market.Spot, Timeframe.OneHour);
        var view = await application.StoredAgents.FindAsync(RequestOf(user.Id), agent);

        Assert.Empty(recommendations.RecommendedTeam(view!.Roles));
        Assert.Equal(Stronger, recommendations.StrongestFor(Role.Strategist)!.Slice.Model.Identifier);
    }

    [Fact]
    public async Task An_agent_that_is_recommended_nothing_keeps_its_team_and_the_action_says_so()
    {
        using var application = Application();
        var user = await application.RegisterVerifiedAsync(Ada);
        var agent = await MeasuredAsync(application, user.Id);
        var unmeasured = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2), name: "Daily", symbol: "SOLUSDT", timeframe: Timeframe.OneDay);

        // Nothing is measured on the timeframe of the second agent: a recommendation is of one
        // market and one timeframe (FR-EXP-4).
        var nothing = await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), unmeasured, StrengthScope.Own, confirmedForLive: false);

        Assert.Equal((ApplyTeamOutcome.NothingToChange, 0, 0), (nothing.Outcome, nothing.Changed.Count, nothing.Problems.Count));
        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, unmeasured));

        // And a team that was applied is recommended nothing more: the button pressed twice
        // changes nothing the second time.
        Assert.Equal(
            ApplyTeamOutcome.Applied,
            (await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: false)).Outcome);

        var again = await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: false);

        Assert.Equal(ApplyTeamOutcome.NothingToChange, again.Outcome);
        Assert.Empty(again.Changed);
        Assert.Equal(Recommended, StoredAgentRole.Told(application.Database, agent));
        Assert.Single(application.Events(), written => written.Template == AppliedTemplate);
    }

    [Fact]
    public async Task The_agent_of_another_user_is_not_found_and_keeps_its_team()
    {
        using var application = Application();
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        var adas = await MeasuredAsync(application, ada.Id);

        // Grace has scores of her own that would recommend the same, and a key that can use the
        // model: nothing but the owner stands between her and the agent.
        var graces = await MeasuredAsync(application, grace.Id, name: "Hers");

        foreach (var scope in Enum.GetValues<StrengthScope>())
        {
            var result = await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(grace.Id), adas, scope, confirmedForLive: true);

            // Not found, like an agent that does not exist: the answer does not tell the two apart.
            Assert.Equal(ApplyTeamOutcome.NotFound, result.Outcome);
            Assert.Equal(
                ApplyTeamOutcome.NotFound,
                (await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(grace.Id), Guid.CreateVersion7(), scope, confirmedForLive: true)).Outcome);
        }

        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, adas));
        Assert.DoesNotContain(application.Events(), written => written.Template == AppliedTemplate);

        // Her own agent is hers to change, and Ada's stays as it is.
        Assert.Equal(
            ApplyTeamOutcome.Applied,
            (await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(grace.Id), graces, StrengthScope.Own, confirmedForLive: false)).Outcome);
        Assert.Equal(Recommended, StoredAgentRole.Told(application.Database, graces));
        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, adas));

        // A request that is not signed in asks nothing.
        await Assert.ThrowsAsync<InvalidOperationException>(() =>
            application.StoredAgents.ApplyRecommendedTeamAsync(new DefaultHttpContext(), adas, StrengthScope.Own, confirmedForLive: true));
    }

    [Theory]
    [InlineData(1)]
    [InlineData(2)]
    public async Task A_model_that_the_users_key_can_no_longer_use_is_refused_and_no_role_is_given_one(int afterAnswer)
    {
        var keyModels = new KeyModelsThatChange();
        using var application = Application(keyModels: keyModels);
        var user = await application.RegisterVerifiedAsync(Ada);
        var agent = await MeasuredAsync(application, user.Id);
        var third = await application.GiveModelAsync("claude", "claude-c", Morning);
        await application.LetKeyUseAsync(user.Id, "claude", "claude-c", Morning);

        // The third model scores highest as the Market Analyst, so it is what that role is
        // recommended, and the Strategist is recommended the second.
        await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, third, Morning.AddHours(-3), matched: 12, missed: 0);

        // The provider stops listing the third model to her key after the models that her key
        // can use were said. The first time is for the recommendation: the scores are worked
        // out, and the team is held to her key before the transaction. The second time is in
        // that check, which passes: so what refuses the model then is the check under the lock
        // of the account.
        keyModels.AfterAnswer = async asked =>
        {
            if (asked == afterAnswer)
            {
                await using var context = await application.Contexts.CreateDbContextAsync(Cancellation);

                await context.Set<AiCredential>()
                    .Where(credential => credential.UserId == user.Id)
                    .ExecuteUpdateAsync(
                        row => row.SetProperty(credential => credential.AccessibleModels, new[] { TeamModel, Stronger }), Cancellation);
            }
        };

        var result = await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: false);

        // The role is held to what its user can select now, as the form of an agent holds it
        // (FR-CAT-9), and says what is wrong. All of the team is stored or nothing of it: the
        // Strategist, whose model her key can use, is not given it either.
        Assert.Equal(ApplyTeamOutcome.Invalid, result.Outcome);
        Assert.Equal(KeyValuePair.Create(Role.MarketAnalyst, RoleProblem.NotListed), Assert.Single(result.Problems));
        Assert.Empty(result.Changed);
        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, agent));

        var refused = Assert.Single(application.Events(), written => written.Template == RefusedTemplate);

        Assert.Equal(
            ("MarketAnalyst", agent.ToString(), user.Id.ToString(), "NotListed"),
            (refused.Text("Role"), refused.Text("AgentId"), refused.Text("UserId"), refused.Text("RoleProblem")));
        Assert.DoesNotContain(application.Events(), written => written.Template == AppliedTemplate);

        // Asked again, the model that her key cannot use is no candidate: the Market Analyst is
        // recommended the strongest that it can, and both roles are given theirs.
        var again = await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: false);

        Assert.Equal((ApplyTeamOutcome.Applied, 2), (again.Outcome, again.Changed.Count));
        Assert.Equal(Recommended, StoredAgentRole.Told(application.Database, agent));
    }

    [Fact]
    public async Task An_agent_in_Live_is_given_its_recommended_team_only_when_its_user_was_asked_once_more()
    {
        using var application = Application();
        var user = await application.RegisterVerifiedAsync(Ada);
        var agent = await MeasuredAsync(application, user.Id, mode: TradingMode.Live);

        // The model of a role of an agent in Live is a change to what it does with real money
        // (FR-UI-3): without the confirmation nothing is stored, and the answer says why.
        var unconfirmed = await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: false);

        Assert.Equal(ApplyTeamOutcome.NotConfirmedForLive, unconfirmed.Outcome);
        Assert.Empty(unconfirmed.Changed);
        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, agent));

        // The form of the agent answers the same change in the same way.
        var entry = await EntryOfAsync(application, user.Id, agent, Recommended);

        Assert.Equal(
            SaveAgentOutcome.NotConfirmedForLive,
            (await application.StoredAgents.SaveAsync(RequestOf(user.Id), agent, entry, confirmedForLive: false)).Outcome);

        // Confirmed, it is stored, and the agent stays in Live, in the state that it was in.
        var confirmed = await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: true);

        Assert.Equal(ApplyTeamOutcome.Applied, confirmed.Outcome);
        Assert.Equal(Recommended, StoredAgentRole.Told(application.Database, agent));
        Assert.Equal(("Live", "Running"), (StoredAgent.Named(application.Database, "Swing").Mode, StoredAgent.Named(application.Database, "Swing").State));

        // An agent in Demo that is recommended nothing is asked about nothing, confirmed or not.
        var demo = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2), name: "Daily", symbol: "SOLUSDT", timeframe: Timeframe.OneDay);

        Assert.Equal(
            ApplyTeamOutcome.NothingToChange,
            (await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), demo, StrengthScope.Own, confirmedForLive: false)).Outcome);
    }

    [Fact]
    public async Task The_action_is_recorded_as_saving_the_form_with_the_same_models_is()
    {
        using var application = Application();
        var user = await application.RegisterVerifiedAsync(Ada);
        var applied = await MeasuredAsync(application, user.Id);
        var saved = await application.GiveAgentAsync(user.Id, Morning.AddDays(-2), name: "Saved", symbol: "SOLUSDT", state: AgentState.Running);

        Assert.Equal(
            ApplyTeamOutcome.Applied,
            (await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), applied, StrengthScope.Own, confirmedForLive: false)).Outcome);

        // The same models, given to the roles of another agent of hers by saving its form.
        var entry = await EntryOfAsync(application, user.Id, saved, Recommended);

        Assert.Equal(SaveAgentOutcome.Saved, (await application.StoredAgents.SaveAsync(RequestOf(user.Id), saved, entry, confirmedForLive: false)).Outcome);
        Assert.Equal(Recommended, StoredAgentRole.Told(application.Database, saved));

        // The audit trail has what the form leaves in it for the model of a role, which is no
        // event: NFR-LOG-7 names risk setting changes, and no team change. Neither way of
        // giving a role its model records one.
        Assert.DoesNotContain(
            StoredAuditEvent.All(application.Database),
            recorded => recorded.Action.StartsWith("Agent", StringComparison.Ordinal));

        // The log has the action, by ids: who, which agent, how many roles, and by which scores.
        var logged = Assert.Single(application.Events(), written => written.Template == AppliedTemplate);

        Assert.Equal(
            (user.Id.ToString(), applied.ToString(), 2, "Own", "Information"),
            (logged.Text("UserId"), logged.Text("AgentId"), logged["RoleCount"].GetInt32(), logged.Text("StrengthScope"), logged.Level));

        // And no event of it says a name: neither that of the agent, nor that of a model.
        Assert.DoesNotContain("Swing", logged.ToString());
        Assert.DoesNotContain(Stronger, logged.ToString());
    }

    [Fact]
    public async Task The_team_that_the_page_showed_is_stored_and_one_that_is_recommended_otherwise_meanwhile_is_not()
    {
        using var application = Application();
        var user = await application.RegisterVerifiedAsync(Ada);
        var agent = await MeasuredAsync(application, user.Id);
        var third = await application.GiveModelAsync("claude", "claude-c", Morning);
        await application.LetKeyUseAsync(user.Id, "claude", "claude-c", Morning);

        // What a page shows of the recommended team, as its button carries it: each role that
        // is recommended another model, with that model.
        async Task<Dictionary<Role, Guid>> ShownAsync()
        {
            var recommendations = await application.StoredAgents.RoleRecommendationsAsync(RequestOf(user.Id), Market.Spot, Timeframe.OneHour);
            var view = await application.StoredAgents.FindAsync(RequestOf(user.Id), agent);

            return recommendations.RecommendedTeam(view!.Roles).ToDictionary(role => role.Key, role => role.Value.ModelId);
        }

        var shown = await ShownAsync();

        Assert.Equal([Role.MarketAnalyst, Role.Strategist], shown.Keys);

        // The scores change before the button is pressed: a third model is the strongest
        // Market Analyst now.
        await application.GiveCallsAsync(user.Id, agent, Role.MarketAnalyst, third, Morning.AddHours(-3), matched: 12, missed: 0);

        var stale = await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: false, shown);

        // Nothing that its user did not see is stored.
        Assert.Equal(ApplyTeamOutcome.RecommendationChanged, stale.Outcome);
        Assert.Empty(stale.Changed);
        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, agent));

        // So is it for a page that recommended nothing, and for one that recommended a role less.
        Assert.Equal(
            ApplyTeamOutcome.RecommendationChanged,
            (await application.StoredAgents.ApplyRecommendedTeamAsync(
                RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: false, new Dictionary<Role, Guid>())).Outcome);
        Assert.Equal(
            ApplyTeamOutcome.RecommendationChanged,
            (await application.StoredAgents.ApplyRecommendedTeamAsync(
                RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: false, shown.Where(role => role.Key == Role.Strategist).ToDictionary())).Outcome);
        Assert.Equal(Unchanged, StoredAgentRole.Told(application.Database, agent));

        // The page is shown again, and what it shows now is stored.
        var fresh = await ShownAsync();
        var result = await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: false, fresh);

        Assert.Equal(ApplyTeamOutcome.Applied, result.Outcome);
        Assert.Equal(
            ["MarketAnalyst: claude-c", "SentimentAnalyst: claude-test-model", "Strategist: claude-b", "RiskManager: claude-test-model"],
            StoredAgentRole.Told(application.Database, agent));

        // A page that showed that nothing is recommended, and is right, changes nothing.
        Assert.Equal(
            ApplyTeamOutcome.NothingToChange,
            (await application.StoredAgents.ApplyRecommendedTeamAsync(
                RequestOf(user.Id), agent, StrengthScope.Own, confirmedForLive: false, new Dictionary<Role, Guid>())).Outcome);
    }

    [Fact]
    public async Task The_team_of_the_platform_is_recommended_from_the_board_and_given_only_what_the_users_own_key_can_use()
    {
        using var application = Application();
        var team = await application.GiveModelAsync("claude", TeamModel, Morning);
        var stronger = await application.GiveModelAsync("claude", Stronger, Morning);
        var strongest = await application.GiveModelAsync("claude", "claude-c", Morning);

        // Ada has an agent, a key that can use two of the three models, and nothing measured
        // of her own.
        var ada = await application.RegisterVerifiedAsync(Ada);
        var agent = await application.GiveAgentAsync(ada.Id, Morning.AddDays(-2), name: "Swing", state: AgentState.Running);
        await application.LetKeyUseAsync(ada.Id, "claude", Stronger, Morning);

        // On the board, two other users executed two plans each with the second model as the
        // Strategist, which made 1 R each, and two each with the third, which made 3 R each.
        // And one user alone has calls of the second model as the Market Analyst, all right.
        var contributors = await application.GiveContributorsAsync(users: 2, tradesEach: 2, Morning.AddHours(-3), [(Role.Strategist, stronger)]);

        foreach (var (user, contributing) in contributors)
        {
            await application.GiveTradesAsync(user.Id, contributing, count: 2, Morning.AddHours(-6), [(Role.Strategist, strongest)], resultInR: 3m);
        }

        await application.GiveCallsAsync(contributors[0].User.Id, contributors[0].AgentId, Role.MarketAnalyst, stronger, Morning.AddHours(-5), matched: 12);

        // By her own scores she is recommended nothing: nothing of what the agents of anyone
        // else did is in them (NFR-SEC-3).
        var own = await application.StoredAgents.RoleRecommendationsAsync(RequestOf(ada.Id), Market.Spot, Timeframe.OneHour);

        Assert.Empty(own.Scored);
        Assert.Equal(
            ApplyTeamOutcome.NothingToChange,
            (await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(ada.Id), agent, StrengthScope.Own, confirmedForLive: false)).Outcome);

        // By the board, both models have a score as the Strategist, the third the higher one:
        // 3 R and 1 R, each of 4 samples, which is half of it. The calls of one user are in no
        // row: too few contribute to it (FR-EXP-10).
        var platform = await application.StoredAgents.RoleRecommendationsAsync(RequestOf(ada.Id), Market.Spot, Timeframe.OneHour, StrengthScope.Platform);

        Assert.Equal([Role.Strategist], platform.Scored.Keys);
        Assert.Equal(
            [("claude-c", 1.5m, false, TradingMode.Demo), (Stronger, 0.5m, true, TradingMode.Demo)],
            platform.Scored[Role.Strategist].Select(scored => (scored.Slice.Model.Identifier, scored.Score, scored.Candidate, scored.Basis)));

        // The strongest candidate is the strongest that her own key can use, and its score is
        // what a form shows beside it, as it shows the one of the model that the role has.
        Assert.Equal(Stronger, platform.StrongestFor(Role.Strategist)!.Slice.Model.Identifier);
        Assert.Equal(1.5m, platform.Of(Role.Strategist, strongest)!.Score);
        Assert.Null(platform.Of(Role.Strategist, team));

        var result = await application.StoredAgents.ApplyRecommendedTeamAsync(RequestOf(ada.Id), agent, StrengthScope.Platform, confirmedForLive: false);

        Assert.Equal(ApplyTeamOutcome.Applied, result.Outcome);
        Assert.Equal([Role.Strategist], result.Changed);
        Assert.Equal(
            ["MarketAnalyst: claude-test-model", "SentimentAnalyst: claude-test-model", "Strategist: claude-b", "RiskManager: claude-test-model"],
            StoredAgentRole.Told(application.Database, agent));
        Assert.Equal("Platform", Assert.Single(application.Events(), written => written.Template == AppliedTemplate).Text("StrengthScope"));

        // A contributor who leaves the board takes the scores along: one user is left, which
        // shows nothing, and recommends nothing.
        await application.BoardContribution.SetAsync(contributors[1].User.Id, contributes: false, Cancellation);

        Assert.Empty((await application.StoredAgents.RoleRecommendationsAsync(RequestOf(ada.Id), Market.Spot, Timeframe.OneHour, StrengthScope.Platform)).Scored);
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
    /// What the form of an agent brings when it is saved with a team, and with everything else
    /// as the agent has it: each role as <c>Role: identifier</c>, of the models of Claude.
    /// </summary>
    private static async Task<AgentEntry> EntryOfAsync(AccountsApplication application, Guid userId, Guid agentId, IReadOnlyList<string> team)
    {
        var agent = (await application.StoredAgents.FindAsync(RequestOf(userId), agentId))!;
        var roles = new List<RoleEntry>();

        foreach (var told in team)
        {
            var (role, identifier) = (told.Split(": ")[0], told.Split(": ")[1]);
            var model = await application.GiveModelAsync("claude", identifier, Morning);

            roles.Add(new RoleEntry(Enum.Parse<Role>(role), "claude", model.ToString()));
        }

        return new AgentEntry(
            agent.Name,
            agent.Market.ToString(),
            agent.Symbol,
            agent.Timeframe.Code(),
            Written(agent.AllocatedCapital),
            Written(agent.Risk.RiskPerTradePercent),
            Written(agent.Risk.MinRewardToRisk),
            agent.Risk.LeverageCap.ToString(System.Globalization.CultureInfo.InvariantCulture),
            Written(agent.Risk.LiquidationBuffer),
            Written(agent.Risk.DailyLossPercent),
            Written(agent.Risk.DrawdownPercent),
            Written(agent.Risk.MaxEntryDistancePercent),
            roles,
            agent.ReassignsRoles);

        static string Written(decimal number) => number.ToString("0.########", System.Globalization.CultureInfo.InvariantCulture);
    }

    /// <summary>A request that is signed in as a user, as the handler of the sessions signs one in.</summary>
    private static DefaultHttpContext RequestOf(Guid userId) => new()
    {
        User = new ClaimsPrincipal(new ClaimsIdentity(
            [new Claim(ClaimTypes.NameIdentifier, userId.ToString())], SessionAuthentication.Scheme)),
    };

    /// <summary>
    /// The application, with a minimum sample and a damping that a test reaches with a few rows,
    /// a board that shows a score from 2 users and 4 samples on, and, where a test has one,
    /// something that stands before what says which models a user's key can use.
    /// </summary>
    private static AccountsApplication Application(StandInExposure? exposure = null, KeyModelsThatChange? keyModels = null) =>
        AgentsApplication.With(
            new StandInMarketData(),
            new TestClock(Morning),
            exposure,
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
        private int _answered;

        /// <summary>What the application registered, which answers.</summary>
        public IKeyModels? Real { get; set; }

        /// <summary>What a test does after the models that a user can select were said, with how often that was.</summary>
        public Func<int, Task>? AfterAnswer { get; set; }

        public async Task<IReadOnlyList<ProviderModels>> SelectableAsync(Guid userId, CancellationToken cancellationToken)
        {
            var answer = await Real!.SelectableAsync(userId, cancellationToken);

            if (AfterAnswer is { } after)
            {
                await after(Interlocked.Increment(ref _answered));
            }

            return answer;
        }

        public Task<ModelBlock?> BlockForAsync(Guid userId, Guid modelId, CancellationToken cancellationToken) =>
            Real!.BlockForAsync(userId, modelId, cancellationToken);
    }
}
