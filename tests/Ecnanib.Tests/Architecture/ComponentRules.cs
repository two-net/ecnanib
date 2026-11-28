namespace Ecnanib.Tests.Architecture;

/// <summary>
/// The architecture rules of the application, in one place. This file is the source of truth:
/// <c>docs/architecture.md</c> explains the rules, and <see cref="DependencyRuleTests"/> enforces them.
///
/// To change a rule, edit this file. The dependency graph must stay free of cycles.
/// </summary>
internal static class ComponentRules
{
    // Foundation. Not SRS components: shared vocabulary, and the cross-cutting plumbing
    // (configuration, persistence, logging, background work) that every component builds on.
    public const string Shared = "Shared";
    public const string Platform = "Platform";

    // The eleven logical components of SRS section 3.1. Each is the namespace Ecnanib.<Name>.
    public const string WebUi = "WebUi";
    public const string Accounts = "Accounts";
    public const string Credentials = "Credentials";
    public const string Catalog = "Catalog";
    public const string Agents = "Agents";
    public const string DecisionEngine = "DecisionEngine";
    public const string RiskGuard = "RiskGuard";
    public const string AiProviderGateway = "AiProviderGateway";
    public const string ExchangeGateway = "ExchangeGateway";
    public const string Experience = "Experience";
    public const string Notifications = "Notifications";

    // The HTTP API. Like the Web UI, it is an entry point on top of the components.
    public const string Api = "Api";

    public static readonly IReadOnlyList<string> SrsComponents =
    [
        WebUi, Accounts, Credentials, Catalog, Agents, DecisionEngine, RiskGuard,
        AiProviderGateway, ExchangeGateway, Experience, Notifications,
    ];

    public static readonly RuleSet Rules = new(
        RootNamespace: "Ecnanib",

        // For each area, the other areas its code may reference. Anything not listed is forbidden.
        AllowedDependencies: new Dictionary<string, IReadOnlySet<string>>
        {
            [Shared] = Only(),
            [Platform] = Only(Shared),

            // Leaves. The gateways receive keys with each call and never fetch them, and the
            // Risk Guard is rules only, so none of them needs another component.
            [Accounts] = Component(),
            [AiProviderGateway] = Component(),
            [ExchangeGateway] = Component(),
            [RiskGuard] = Component(),

            [Notifications] = Component(Accounts),
            [Catalog] = Component(AiProviderGateway),
            [Experience] = Component(Catalog, ExchangeGateway),
            [Credentials] = Component(Accounts, Notifications, Catalog, AiProviderGateway, ExchangeGateway),
            [Agents] = Component(
                Accounts, Notifications, Credentials, Catalog, Experience, RiskGuard, ExchangeGateway),

            // No Accounts here: the engine composes prompts and must not see personal data (FR-PRM-9).
            [DecisionEngine] = Component(
                Agents, Credentials, Catalog, Experience, RiskGuard, Notifications,
                AiProviderGateway, ExchangeGateway),

            // Entry points. They reach AI providers only through other components.
            [WebUi] = Component(
                Accounts, Notifications, Credentials, Catalog, Experience, Agents, RiskGuard,
                DecisionEngine, ExchangeGateway),
            [Api] = Component(
                Accounts, Notifications, Credentials, Catalog, Experience, Agents, RiskGuard,
                DecisionEngine, ExchangeGateway),
        },

        // Namespaces with a narrower audience than the component they belong to. Besides these,
        // every <Component>.Adapters namespace is private to its component.
        RestrictedNamespaces: new Dictionary<string, IReadOnlySet<string>>
        {
            // Order placement. Only the Decision Engine may place orders, after schema
            // validation and the Risk Guard (NFR-SEC-6).
            ["ExchangeGateway.Trading"] = Only(ExchangeGateway, DecisionEngine),

            // The maintenance that is announced, and the measure of availability. Accounts
            // records who announced what, and the Web UI shows it. Nothing that trades may read
            // it, so maintenance pauses no agent and closes no position (NFR-REL-6).
            ["Platform.Availability"] = Only(Platform, Accounts, WebUi),
        },

        // Types that talk to another system over the network. They may be used only inside an
        // Adapters namespace, so every external system is reached through its adapter.
        OutboundNetworkNamespaces:
        [
            "System.Net.Http",
            "System.Net.Mail",
            "System.Net.WebSockets",
            "System.Net.Sockets",

            // The SMTP client library of the email adapter.
            "MailKit",
        ],

        // Namespaces outside the application that only Platform may use, and those that
        // nothing may use.
        ReservedNamespaces: new Dictionary<string, IReadOnlySet<string>>
        {
            // The host's configuration API. Every other area takes typed settings, which the
            // platform reads from the host's configuration once and validates, so no area
            // reads a key that was not checked at startup (NFR-CFG-4).
            ["Microsoft.Extensions.Configuration"] = Only(Platform),

            // The logging library. Every other area writes through the host's ILogger, so no
            // event can reach an output without passing the one place that masks secrets
            // (NFR-LOG-4).
            ["Serilog"] = Only(Platform),

            // The database driver. Every other area reaches the database through the context
            // the platform registers, so there is one connection to one database, with one
            // model and one set of migrations (NFR-DAT-1, NFR-DAT-2).
            ["Npgsql"] = Only(Platform),

            // Database commands, whose text is SQL as it is sent. The few statements the platform
            // sends itself are fixed text with parameters. Every other area asks through the
            // context, which sends what a request brought as a parameter and never as SQL
            // (NFR-SEC-4).
            ["System.Data"] = Only(Platform),

            // The framework's hubs, which nothing may use: a hub of the application's own would
            // be a second push channel. Live UI updates use one push channel from the
            // application to the browser, which is the connection that the framework keeps for
            // a page that follows what changes (NFR-ARC-6). See docs/live-updates.md.
            ["Microsoft.AspNetCore.SignalR"] = Only(),

            // The events of a stream that a server sends, for the same reason.
            ["System.Net.ServerSentEvents"] = Only(),
        },

        // Methods that no code may call.
        ForbiddenCalls:
        [
            // Direct access to the process environment, so the application adds no environment
            // variable or command-line argument of its own (NFR-CFG-3).
            "System.Environment::GetEnvironmentVariable",
            "System.Environment::SetEnvironmentVariable",
            "System.Environment::ExpandEnvironmentVariables",
            "System.Environment::GetCommandLineArgs",
            "System.Environment::get_CommandLine",

            // Creating an HTTP client. An adapter takes one from the host's factory, which logs
            // every call it makes (NFR-LOG-5).
            "System.Net.Http.HttpClient::.ctor",

            // SQL that is put together as text, where what a request brought could become part
            // of the statement. The forms that take an interpolated string, ExecuteSql, SqlQuery,
            // and FromSql, send each value as a parameter (NFR-SEC-4).
            "Microsoft.EntityFrameworkCore.RelationalDatabaseFacadeExtensions::ExecuteSqlRaw",
            "Microsoft.EntityFrameworkCore.RelationalDatabaseFacadeExtensions::SqlQueryRaw",
            "Microsoft.EntityFrameworkCore.RelationalQueryableExtensions::FromSqlRaw",

            // The time zone of the machine that the application runs on, and its local time. It
            // is the time zone of no user: a time is written in the time zone of its page, which
            // the device of its user said, or in UTC (NFR-USA-3). See docs/times.md.
            "System.TimeZoneInfo::get_Local",
            "System.DateTime::get_Now",
            "System.DateTime::get_Today",
            "System.DateTime::ToLocalTime",
            "System.DateTimeOffset::get_Now",
            "System.DateTimeOffset::get_LocalDateTime",
            "System.DateTimeOffset::ToLocalTime",

            // Text that a page writes as markup. Everything else a page writes is encoded, so
            // what a person typed is shown as text and is never run (NFR-SEC-4).
            "Microsoft.AspNetCore.Components.MarkupString::",

            // What would open a push channel of the application's own beside the one that there
            // is (NFR-ARC-6): an endpoint of a hub, a WebSocket that the application takes, and
            // a stream of events that it sends. See docs/live-updates.md.
            "Microsoft.AspNetCore.Builder.HubEndpointRouteBuilderExtensions::MapHub",
            "Microsoft.AspNetCore.Builder.WebSocketMiddlewareExtensions::UseWebSockets",
            "Microsoft.AspNetCore.Http.WebSocketManager::AcceptWebSocketAsync",
            "Microsoft.AspNetCore.Http.TypedResults::ServerSentEvents",
            "Microsoft.AspNetCore.Http.Results::ServerSentEvents",
        ]);

    private static IReadOnlySet<string> Only(params string[] areas) => new HashSet<string>(areas);

    private static IReadOnlySet<string> Component(params string[] components) =>
        new HashSet<string>([Shared, Platform, .. components]);
}
