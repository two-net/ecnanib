using System.Reflection;
using AngleSharp.Dom;
using AngleSharp.Html.Dom;
using AngleSharp.Html.Parser;
using Ecnanib.Accounts;
using Ecnanib.Tests.Architecture;
using Ecnanib.Tests.Persistence;
using Ecnanib.Tests.Settings;
using Ecnanib.WebUi;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Routing;
using Microsoft.AspNetCore.Routing.Patterns;
using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.Accounts;

/// <summary>
/// The audit trail records the security- and money-relevant actions that the requirement names
/// (NFR-LOG-7), and an event holds no secret. These tests hold what is recorded to
/// <see cref="AuditRules"/>: what each action is recorded as, which test shows it, and what an
/// action that is not recorded yet waits for.
/// </summary>
public class AuditRulesTests(EcnanibApplicationFactory application) : IClassFixture<EcnanibApplicationFactory>
{
    [Fact]
    public void The_actions_are_the_ones_the_requirement_names()
    {
        // Pinned, as the requirement lists them, so that a change shows in a review as what it
        // is: a decision about what the audit trail is for.
        Assert.Equal(
            [
                "sign-ins",
                "two-factor changes",
                "key changes",
                "agent start, pause, and stop",
                "mode switches",
                "manual closes",
                "risk setting changes",
                "operator actions",
            ],
            AuditRules.Requirement.Keys);

        // Each is recorded, or waits for something, and what waits says what is to be recorded.
        Assert.All(AuditRules.Requirement, action =>
        {
            var (recorded, waits) = (action.Value.RecordedAs.Count > 0, action.Value.WaitsFor is not null);

            Assert.True(recorded || waits, $"\"{action.Key}\" must be recorded, or wait for what will do it.");
            Assert.True(!waits || !string.IsNullOrWhiteSpace(action.Value.What), $"\"{action.Key}\" does not say what is to be recorded.");
        });

        // None waits any more, and that is pinned: the last to be built were the actions of
        // operators, which are the global halt, the controls of an account, and the trigger of a
        // catalog sync (FR-OPS-3, FR-OPS-4). An entry that waits again is a decision that shows.
        Assert.Empty(AuditRules.Requirement.Where(action => action.Value.WaitsFor is not null).Select(action => action.Key));
    }

    [Fact]
    public void Every_operator_function_is_listed_with_what_records_it()
    {
        // Nothing of the requirement waits for the operator functions any more, so the test
        // below, which asks only for what waits, would not see one that is built later. This
        // one does: every route that requires the operator policy, every type outside Accounts
        // that asks whether its user is an operator, and every component that shows a part of
        // itself to operators only, is a screen that only shows, a part that only leads, or is
        // listed with the actions that record what an operator does there (FR-OPS-5).
        var unlisted = WhyFurtherOperatorFunctionsAreBuilt();

        Assert.True(
            unlisted is null,
            $"An operator function is not recorded in the audit trail, as far as {nameof(AuditRules)} says: {unlisted}. Record what " +
            $"an operator does there with {nameof(AuditTrail)}.{nameof(AuditTrail.RecordAsync)}, and list it in " +
            $"{nameof(AuditRules.RecordedOperatorFunctions)} with the members that record it. If it only shows, list it in " +
            $"{nameof(AuditRules.OperatorScreensThatOnlyShow)} with why, and a part of a page of every user that only leads in " +
            $"{nameof(AuditRules.PartsForOperatorsThatOnlyLead)}. See \"Operators\" in docs/ownership.md.");
    }

    [Fact]
    public void Every_action_that_is_recorded_is_one_of_the_requirement_or_says_why_it_is_recorded()
    {
        var listed = AuditRules.Requirement.Values.SelectMany(action => action.RecordedAs)
            .Concat(AuditRules.BeyondTheRequirement.Keys)
            .ToList();

        var unlisted = Enum.GetValues<AuditAction>().Except(listed).ToList();
        Assert.True(
            unlisted.Count == 0,
            $"These members of {nameof(AuditAction)} are not listed in {nameof(AuditRules)}. List each under the action of " +
            $"the requirement that it records, or in {nameof(AuditRules.BeyondTheRequirement)} with why: {string.Join(", ", unlisted)}");

        Assert.Equal(listed.Count, listed.Distinct().Count());
        Assert.All(AuditRules.BeyondTheRequirement, action =>
            Assert.False(string.IsNullOrWhiteSpace(action.Value), $"{action.Key} does not say why it is recorded."));

        // Pinned, like the list above.
        Assert.Equal([AuditAction.Reauthenticated, AuditAction.PasswordChanged], AuditRules.BeyondTheRequirement.Keys);
    }

    [Fact]
    public void Every_action_that_is_recorded_has_a_test_that_shows_it_being_recorded()
    {
        var marked = typeof(AuditRulesTests).Assembly.GetTypes()
            .SelectMany(type => type.GetMethods(BindingFlags.Instance | BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic))
            .Where(method => method.GetCustomAttribute<ShowsAuditOfAttribute>() is not null)
            .ToList();

        // The mark is on a test, or it shows nothing.
        Assert.All(marked, method => Assert.True(
            method.GetCustomAttributes<FactAttribute>().Any(),
            $"{method.DeclaringType!.Name}.{method.Name} is marked as showing an audit event and is not a test."));

        var shown = marked.SelectMany(method => method.GetCustomAttribute<ShowsAuditOfAttribute>()!.Actions).ToHashSet();

        var notShown = Enum.GetValues<AuditAction>().Where(action => !shown.Contains(action)).ToList();
        Assert.True(
            notShown.Count == 0,
            "No test shows that these actions are recorded in the audit trail when they are done. Write one for each, and " +
            $"mark it [ShowsAuditOf({nameof(AuditAction)}.…)]: {string.Join(", ", notShown)}");
    }

    [Fact]
    public void An_action_that_is_not_recorded_yet_waits_for_something_that_is_not_built()
    {
        using var model = ModelOnly.Context();

        var built = new List<string>();

        foreach (var (action, coverage) in AuditRules.Requirement.Where(action => action.Value.WaitsFor is not null))
        {
            var reason = coverage.WaitsFor switch
            {
                AuditRules.OperatorFunctions => WhyFurtherOperatorFunctionsAreBuilt(),
                _ => model.Model.GetEntityTypes().Any(entity => IsWithin(entity.ClrType.Namespace, coverage.WaitsFor!))
                    ? $"{coverage.WaitsFor} stores rows of its own"
                    : null,
            };

            if (reason is not null)
            {
                built.Add($"  \"{action}\": {reason}. {coverage.What}");
            }
        }

        Assert.True(
            built.Count == 0,
            "The audit trail must record these actions (NFR-LOG-7), and what does them is built now. For each: add its " +
            $"members to {nameof(AuditAction)}, record them with {nameof(AuditTrail)}.{nameof(AuditTrail.RecordAsync)} in the " +
            $"transaction of the action, mark the test that shows it, and list the members in {nameof(AuditRules)}: an " +
            $"operator function in {nameof(AuditRules.RecordedOperatorFunctions)} as well, with what records it. If one of " +
            "them is not built by this change, say there what it waits for instead. See docs/accounts.md:" +
            Environment.NewLine + string.Join(Environment.NewLine, built));
    }

    [Fact]
    public void What_tells_that_an_operator_function_is_built_can_see_one()
    {
        // The two ways an operator function asks whether its user is an operator, as
        // docs/ownership.md has them: the policy on a page or an endpoint, and IsOperator. The
        // test above looks for both, so both must be visible to it.
        //
        // A page says who may open it with an attribute, which is among what its endpoint
        // carries: the account page is for signed-in users.
        var account = Assert.Single(Endpoints(), endpoint => endpoint.RoutePattern.RawText == "/account");
        Assert.NotEmpty(account.Metadata.GetOrderedMetadata<IAuthorizeData>());

        // And a call of IsOperator is seen where there is one: the policy itself makes it.
        Assert.Contains(CallersOfIsOperator(), caller => IsWithin(caller, "Ecnanib.Accounts"));

        // So are the ones outside Accounts: what switches the global halt, and what has the
        // catalog synced, each ask again whether the user of their request is an operator, and
        // each is seen as the type that is listed for it.
        Assert.Contains(CallersOfIsOperator(), caller => AuditRules.IsOf(caller, "Ecnanib.Agents.GlobalHaltSwitch"));
        Assert.Contains(CallersOfIsOperator(), caller => AuditRules.IsOf(caller, "Ecnanib.Credentials.OperatorCatalogSync"));

        // The third way is of the pages: a component that shows a part of itself to whoever
        // the policy holds for, on a page that every user opens. The frame does, for the link
        // to the operator status screen, and so does the screen of the catalog, for the button
        // that syncs. A page that requires the policy as a whole is none of them: its route
        // says so, and is seen by that.
        var asking = AuditRules.ComponentsThatAskThePolicy();

        Assert.Contains("Ecnanib.WebUi.Layout.MainLayout", asking);
        Assert.Contains("Ecnanib.WebUi.Pages.Catalog.ModelCatalog", asking);
        Assert.DoesNotContain(asking, component => component.StartsWith("Ecnanib.WebUi.Pages.Operator.", StringComparison.Ordinal));
    }

    [Fact]
    public async Task An_operator_function_that_is_recorded_is_there_and_says_what_records_it()
    {
        var guarded = Endpoints()
            .Where(endpoint => endpoint.Metadata.GetOrderedMetadata<IAuthorizeData>().Any(data => data.Policy == OperatorAccess.Policy))
            .Select(endpoint => endpoint.RoutePattern.RawText)
            .ToHashSet();
        var callers = CallersOfIsOperator().Where(caller => !IsWithin(caller, "Ecnanib.Accounts")).ToList();
        var asking = AuditRules.ComponentsThatAskThePolicy();

        // Each one that is listed is there: a route that requires the policy, a type outside
        // Accounts that asks whether its user is an operator, or a component that shows a part
        // of itself to operators only. Nothing is listed that is gone.
        var stale = AuditRules.RecordedOperatorFunctions.Keys
            .Where(listed => !guarded.Contains(listed) && !callers.Any(caller => AuditRules.IsOf(caller, listed)) && !asking.Contains(listed))
            .ToList();
        Assert.True(
            stale.Count == 0,
            $"{nameof(AuditRules)} lists operator functions that the application does not have: {string.Join(", ", stale)}");

        // None is a screen that only shows as well, or a part that only leads: it is one or the other.
        Assert.DoesNotContain(AuditRules.RecordedOperatorFunctions.Keys, AuditRules.OperatorScreensThatOnlyShow.ContainsKey);
        Assert.DoesNotContain(AuditRules.RecordedOperatorFunctions.Keys, AuditRules.PartsForOperatorsThatOnlyLead.ContainsKey);

        // What records them is what the requirement is recorded as, and nothing else.
        Assert.All(AuditRules.RecordedOperatorFunctions, function => Assert.NotEmpty(function.Value));
        Assert.Equal(
            AuditRules.Requirement["operator actions"].RecordedAs.Order(),
            AuditRules.RecordedOperatorFunctions.Values.SelectMany(actions => actions).Distinct().Order());

        // And what the page of each holds follows nothing, as an operator sees it: who is an
        // operator is decided with each request, and a part that follows would decide it once,
        // as its connection is made. The parts of the frame that follow are on every page of
        // every user, and are of the user and of nobody as an operator: what the bar shows of
        // what they were told, and the prices of the strip. See "Operators" in docs/ownership.md.
        using var hosted = new AccountsApplication(
            settings: file => file.WithJson("Application:Operators", "[ \"olive@example.com\" ]"));
        using var client = hosted.CreateClient();
        var olive = await hosted.RegisterVerifiedAsync("olive@example.com");
        await client.SignInAsync("olive@example.com");

        foreach (var route in AuditRules.RecordedOperatorFunctions.Keys.Where(guarded.Contains))
        {
            // The page of one account is opened for an account that there is: her own.
            var page = Parsed(await client.PageAsync(route.Replace("{Id:guid}", olive.Id.ToString(), StringComparison.Ordinal)));
            var content = page.QuerySelector("main");

            Assert.True(content is not null, $"{route} has no content.");
            Assert.True(content.QuerySelector("h1") is not null, $"{route} has no heading in its content.");
            Assert.True(PartsThatFollow(content).Count == 0, $"{route} is an operator function, and what it holds follows.");
            AssertFollowsOnlyInItsFrame(route, page);
        }
    }

    [Fact]
    public async Task A_part_that_only_operators_are_shown_is_listed_and_one_that_only_leads_does_nothing()
    {
        // Each component that is listed asks the policy for a part of itself: nothing is listed
        // that the rule would not have found.
        var asking = AuditRules.ComponentsThatAskThePolicy();

        var stale = AuditRules.PartsForOperatorsThatOnlyLead.Keys.Where(listed => !asking.Contains(listed)).ToList();
        Assert.True(
            stale.Count == 0,
            $"{nameof(AuditRules)} lists components that show operators nothing of their own: {string.Join(", ", stale)}");

        Assert.All(AuditRules.PartsForOperatorsThatOnlyLead.Values, why => Assert.False(string.IsNullOrWhiteSpace(why)));

        // Pinned: the one that only leads is the frame. Another one is a decision that shows.
        Assert.Equal(["Ecnanib.WebUi.Layout.MainLayout"], AuditRules.PartsForOperatorsThatOnlyLead.Keys);

        // And the frame does only lead. On a page that every user opens, while the global halt
        // is on, an operator is shown what any other user is shown, and links to the operator
        // status screen: no form and no control more, so nothing that an operator could do.
        using var hosted = new AccountsApplication(
            settings: file => file.WithJson("Application:Operators", "[ \"olive@example.com\" ]"));
        using var anOperator = hosted.CreateClient();
        using var user = hosted.CreateClient();
        await hosted.RegisterVerifiedAsync("olive@example.com");
        await hosted.RegisterVerifiedAsync("ada@example.com");
        await anOperator.SignInAsync("olive@example.com");
        await user.SignInAsync("ada@example.com");
        await anOperator.SubmitAsync(WebUiModule.GlobalHaltPath, "halt-on");

        var hers = FrameOf(Parsed(await anOperator.PageAsync(WebUiModule.AccountPath)));
        var theirs = FrameOf(Parsed(await user.PageAsync(WebUiModule.AccountPath)));

        Assert.Equal(theirs.Forms, hers.Forms);
        Assert.Equal(theirs.Controls, hers.Controls);

        // In the bar, among the further pages of a narrow screen, and in what the page says of the halt.
        Assert.Equal(3, hers.Links.Count(link => link == WebUiModule.OperatorStatusPath));
        Assert.DoesNotContain(WebUiModule.OperatorStatusPath, theirs.Links);
        Assert.Equal(theirs.Links, hers.Links.Where(link => link != WebUiModule.OperatorStatusPath));

        // What a page shows around its content: where its forms are posted to, its controls
        // by what each is, and where its links lead.
        static (string[] Forms, string[] Controls, string[] Links) FrameOf(IHtmlDocument page)
        {
            page.QuerySelector("main")!.Remove();

            return (
                [.. page.QuerySelectorAll("form").Select(form => form.GetAttribute("action") ?? string.Empty)],
                [.. page.QuerySelectorAll("button, input, select, textarea").Select(control => $"{control.LocalName}#{control.Id}[{control.GetAttribute("name")}]")],
                [.. page.QuerySelectorAll("a[href]").Select(link => link.GetAttribute("href")!)]);
        }
    }

    [Fact]
    public async Task A_screen_of_an_operator_that_only_shows_is_listed_and_does_nothing()
    {
        // Each screen that is listed is there, and requires the policy: nothing is listed that
        // the rule would not have found.
        var guarded = Endpoints()
            .Where(endpoint => endpoint.Metadata.GetOrderedMetadata<IAuthorizeData>().Any(data => data.Policy == OperatorAccess.Policy))
            .Select(endpoint => endpoint.RoutePattern.RawText)
            .ToHashSet();

        var stale = AuditRules.OperatorScreensThatOnlyShow.Keys.Where(route => !guarded.Contains(route)).ToList();
        Assert.True(
            stale.Count == 0,
            $"{nameof(AuditRules)} lists screens that no page requires the operator policy for: {string.Join(", ", stale)}");

        Assert.All(AuditRules.OperatorScreensThatOnlyShow.Values, why => Assert.False(string.IsNullOrWhiteSpace(why)));

        // The forms of the frame each say what they do, and none is listed that the frame has not.
        Assert.All(AuditRules.FormsOfTheFrame.Values, what => Assert.False(string.IsNullOrWhiteSpace(what)));

        // And each does nothing, as an operator sees it. The forms of its page are those of
        // the frame, which every page of every user has, and what the screen itself holds
        // takes nothing. The first form that is put on it is something an operator does: the
        // screen is taken off the list then, and what waits for the operator functions fails
        // until it is built (FR-OPS-3, FR-OPS-5).
        using var hosted = new AccountsApplication(
            settings: file => file.WithJson("Application:Operators", "[ \"olive@example.com\" ]"));
        using var client = hosted.CreateClient();
        await hosted.RegisterVerifiedAsync("olive@example.com");
        await client.SignInAsync("olive@example.com");

        foreach (var route in AuditRules.OperatorScreensThatOnlyShow.Keys)
        {
            var page = Parsed(await client.PageAsync(route));

            const string says = "is listed as a screen that only shows, and";

            var content = page.QuerySelector("main");
            Assert.True(content is not null, $"{route} has no content.");
            Assert.True(content.QuerySelector("h1") is not null, $"{route} has no heading in its content.");

            Assert.True(content.QuerySelector("form") is null, $"{route} {says} has a form of its own.");
            Assert.Equal(
                AuditRules.FormsOfTheFrame.Keys.Order(StringComparer.Ordinal),
                page.QuerySelectorAll("form").Select(form => form.GetAttribute("action") ?? string.Empty).Order(StringComparer.Ordinal));

            // What the screen itself holds, between the bar and the foot, is text, and no
            // control but one that only leads: it has no name and stands in no form, so
            // nothing sends it, and it names the page that it opens, which is an operator
            // function that is listed with what records it.
            Assert.All(content.QuerySelectorAll("button, input, select, textarea, [contenteditable]"), control => Assert.True(
                control.GetAttribute("name") is null
                    && control.GetAttribute("form") is null
                    && control.GetAttribute("data-modal") is { } opens
                    && AuditRules.RecordedOperatorFunctions.ContainsKey(opens),
                $"{route} {says} has a control that does more than lead to an operator function: {control.OuterHtml}"));

            // It may read itself again as time passes. What has it do so keeps a connection
            // and writes nothing to the page: it shows nothing that was decided as the
            // connection was made, and nothing of the page is sent over it.
            Assert.All(PartsThatFollow(content), part => Assert.True(
                part.ParentElement is { ChildElementCount: 0 } holder && string.IsNullOrWhiteSpace(holder.TextContent),
                $"{route} {says} has a part that is written over a connection: {part.ParentElement?.OuterHtml}"));

            AssertFollowsOnlyInItsFrame(route, page);
        }
    }

    [Fact]
    public void An_operator_function_beside_a_screen_that_only_shows_is_still_seen()
    {
        // The rule, asked about endpoints of the test's own: the screen that is listed alone is
        // no operator function, and anything else that requires the policy is one, whether it
        // is under the address of that screen or elsewhere.
        var listed = Assert.Single(AuditRules.OperatorScreensThatOnlyShow.Keys);

        Assert.Null(AuditRules.WhyFurtherOperatorFunctionsAreBuilt(Serving(ForOperators(listed), ForUsers("/account"))));

        // The page of the global halt is under the address of that screen, and is an operator
        // function that is built and recorded: nothing waits for it.
        Assert.Null(AuditRules.WhyFurtherOperatorFunctionsAreBuilt(
            Serving(ForOperators(listed), ForOperators(WebUiModule.GlobalHaltPath), ForUsers("/account"))));

        Assert.Equal(
            $"{listed}/users requires the operator policy",
            AuditRules.WhyFurtherOperatorFunctionsAreBuilt(
                Serving(ForOperators(listed), ForOperators(WebUiModule.GlobalHaltPath), ForOperators($"{listed}/users"))));

        Assert.Equal(
            "/api/catalog/sync requires the operator policy",
            AuditRules.WhyFurtherOperatorFunctionsAreBuilt(Serving(ForOperators("/api/catalog/sync"), ForOperators(listed))));

        static RouteEndpoint ForOperators(string route) => Endpoint(route, new AuthorizeAttribute { Policy = OperatorAccess.Policy });

        static RouteEndpoint ForUsers(string route) => Endpoint(route, new AuthorizeAttribute());

        static RouteEndpoint Endpoint(string route, AuthorizeAttribute required) =>
            new(_ => Task.CompletedTask, RoutePatternFactory.Parse(route), order: 0, new EndpointMetadataCollection(required), route);

        static IServiceProvider Serving(params RouteEndpoint[] endpoints) =>
            new ServiceCollection()
                .AddSingleton<EndpointDataSource>(new DefaultEndpointDataSource(endpoints))
                .BuildServiceProvider();
    }

    [Fact]
    public void Nothing_that_makes_an_audit_event_takes_text()
    {
        // An event is made from an action of a fixed set, a target that is made from an id, and
        // an origin that is read from a connection. So nothing that a request brought, such as
        // a key or a password, can be written into the trail, whatever records the event.
        var takers = AuditRules.FindTextTakers(typeof(AuditEvent), typeof(AuditTrail), typeof(AuditTarget), typeof(AuditOrigin));

        Assert.True(
            takers.Count == 0,
            "An audit event holds no secret, because nothing that makes one takes text. These would:" +
            Environment.NewLine + string.Join(Environment.NewLine, takers.Select(taker => $"  {taker}")));

        // Nor can an event, a target, or an origin be made past the trail: none has a
        // constructor that anything else could call.
        const BindingFlags every = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance;

        Assert.All(
            new[] { typeof(AuditEvent), typeof(AuditTarget), typeof(AuditOrigin) },
            type =>
            {
                Assert.True(type.IsSealed, $"{type.Name} can be derived from.");
                Assert.All(type.GetConstructors(every), constructor => Assert.True(
                    constructor.IsPrivate, $"{type.Name} has a constructor that is not private."));
            });
    }

    [Fact]
    public void A_member_that_takes_text_is_found()
    {
        Assert.Equal(
            [
                "Planted..ctor: takes String target",
                "Planted.Describe: takes Object anything",
                "Planted.Record: takes String origin",
            ],
            AuditRules.FindTextTakers(typeof(Planted)));
    }

    /// <summary>
    /// Why a further operator function counts as built, or null while none is: one that is
    /// neither a screen that only shows nor listed as recorded. <see cref="AuditRules"/> says
    /// how that is told.
    /// </summary>
    private string? WhyFurtherOperatorFunctionsAreBuilt() => AuditRules.WhyFurtherOperatorFunctionsAreBuilt(application.Services);

    /// <summary>The page and endpoint routes that the running application serves.</summary>
    private IEnumerable<RouteEndpoint> Endpoints() => AuditRules.Endpoints(application.Services);

    /// <summary>A page as a browser reads it.</summary>
    private static IHtmlDocument Parsed(string page) => new HtmlParser().ParseDocument(page);

    /// <summary>
    /// The parts of a piece of a page that keep a connection, each by where it begins: the page
    /// marks that with a comment, which the framework makes the connection by.
    /// </summary>
    private static List<IComment> PartsThatFollow(INode within) =>
        [.. within.GetDescendants().OfType<IComment>().Where(comment => comment.Data.StartsWith("Blazor:{\"type\":\"server\"", StringComparison.Ordinal))];

    /// <summary>
    /// Holds a page of an operator to what follows around its content: the parts of the frame,
    /// in the bar and in the strip, which every page of every user has, and nothing else.
    /// </summary>
    private static void AssertFollowsOnlyInItsFrame(string route, IHtmlDocument page) =>
        Assert.All(
            PartsThatFollow(page).Where(part => part.ParentElement?.Closest("main") is null),
            part => Assert.True(
                part.ParentElement?.Closest("header.bar, div.strip") is not null,
                $"{route} has a part that follows around its content, and it is none of the bar or of the strip: {part.ParentElement?.OuterHtml}"));

    /// <summary>The types of the application that call <see cref="OperatorAccess.IsOperator"/>.</summary>
    private static IReadOnlyList<string> CallersOfIsOperator() => AuditRules.CallersOfIsOperator();

    /// <summary>True when a type or a namespace is in a namespace, or nested in it.</summary>
    private static bool IsWithin(string? name, string @namespace) => AuditRules.IsWithin(name, @namespace);

    /// <summary>A type with members that take text, and with members that the rule leaves alone.</summary>
    private sealed class Planted
    {
        // Not fine: anything could call these with what a request brought.
        public Planted(string target) => _ = target;

        internal static void Record(Guid userId, string origin) => _ = (userId, origin);

        public string Describe(object anything) => anything.ToString()!;

        // Fine: private, or without text.
        private Planted(string kind, Guid id) => _ = (kind, id);

        public static Planted Of(Guid id) => new("planted", id);

        private static string Text(string of) => of;

        public string Kind() => Text("planted");
    }
}
