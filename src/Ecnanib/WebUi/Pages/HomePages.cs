namespace Ecnanib.WebUi.Pages;

/// <summary>
/// The texts of the start page, in one place (NFR-USA-4): the landing page of a visitor, which a
/// user who is signed in sees too, with the way to their dashboard (FR-UI-2). The providers and
/// the exchange are named only to say which they are (NFR-LEG-4): by their names as text, with
/// no logo and nothing that says more of them than whose model fills a role. See docs/layout.md,
/// and for the illustration of the team (FR-ANI-7) docs/motion.md.
/// </summary>
public static class HomePages
{
    /// <summary>The title of the page in the browser.</summary>
    public static string Title => "AI trading agents on Binance";

    /// <summary>The heading of the page: what the service is, in two short sentences.</summary>
    public static string Headline => "Four AI models. One trading desk.";

    /// <summary>What the service does, under that heading: who decides, and what holds the decisions.</summary>
    public static string Lede =>
        "Ecnanib runs every trading agent as a team: two analysts, a strategist, and a risk manager, each filled by the Claude, " +
        "Gemini, GPT, or Grok model you pick. Fixed rules size every order, and no model can override them.";

    /// <summary>The heading of the desk of the page while it shows the team of a new agent, as an illustration (FR-ANI-7).</summary>
    public static string TeamHeading => "The team of a new agent";

    /// <summary>The heading of the desk of the page while it shows the first agent of its user, by the name of that agent.</summary>
    public static string AtWork(string agentName) => $"{agentName} is at work";

    /// <summary>
    /// What the page says under the desk: how a cycle goes from one station to the next, in
    /// words, so that nothing relies on what moves (FR-THM-5).
    /// </summary>
    public static string CycleExplained =>
        "A cycle starts each time a candle closes. The two analysts report, the Strategist writes a ticket, the Risk Manager " +
        "stamps it, the Risk Guard checks every limit, and only then does an order reach the exchange.";

    /// <summary>
    /// Whose model fills a role of that team, by the name of the provider as the catalog has it:
    /// <c>A model of Claude</c>. The name says which provider it is, and nothing else (NFR-LEG-4).
    /// </summary>
    public static string ModelOf(string providerName) => $"A model of {providerName}";

    /// <summary>What the station of the Risk Guard says in the illustration: what it is there for.</summary>
    public static string RiskGuardJob => "Checks every plan against fixed limits and works out the size of the order.";

    /// <summary>What the station of the exchange says in the illustration.</summary>
    public static string ExchangeJob => "Places the entry and its protective orders on Binance, or nothing at all.";

    /// <summary>What the station of the exchange says in place of a model, in the illustration: both markets of Binance.</summary>
    public static string ExchangeNote => "Binance Spot and Futures";

    /// <summary>The first of the four ways into the service: the screen of an agent.</summary>
    public static string TerminalTitle => "Open an agent’s terminal";

    /// <summary>What that screen holds.</summary>
    public static string TerminalSays =>
        "Chart, order book, trades, and open orders for its pair, next to every decision the team made.";

    /// <summary>The second: the markets.</summary>
    public static string MarketsTitle => "Browse the markets";

    /// <summary>What the markets hold.</summary>
    public static string MarketsSays => "Spot and perpetual pairs with live prices. Start a new agent from any row.";

    /// <summary>The third: the experience.</summary>
    public static string ExperienceTitle => "Assign roles by strength";

    /// <summary>What the experience is for.</summary>
    public static string ExperienceSays => "Compare models by measured results in each role, then apply the recommended team.";

    /// <summary>The fourth: the model catalog.</summary>
    public static string CatalogTitle => "See the model catalog";

    /// <summary>What the catalog holds.</summary>
    public static string CatalogSays =>
        "The models of each provider, as the catalog syncs them, and what each can do.";

    /// <summary>What is at stake, before the link to the risk disclosure.</summary>
    public static string Risk =>
        "Demo uses Binance's test environment and no real funds. Live trades on your real account, and can lose money. Read the";

    /// <summary>The text of the link to the risk disclosure, at the end of that sentence.</summary>
    public static string RiskLink => "risk disclosure";

    /// <summary>The text of the link that leads a visitor to register, while registration is open.</summary>
    public static string RegisterLink => "Create an account";

    /// <summary>What the page says in place of that link while registration is closed.</summary>
    public static string RegistrationClosed => "Registration is closed. No new accounts are being accepted at the moment.";

    /// <summary>The text of the link that leads a visitor to sign in.</summary>
    public static string SignInLink => "Sign in";

    /// <summary>The text of the link that leads a user who is signed in to their dashboard.</summary>
    public static string DashboardLink => "Open the dashboard";

    /// <summary>The text of the link that leads a user to the screen of their first agent.</summary>
    public static string AgentLink => "Follow this agent";

    /// <summary>The text of the link that leads a user who has no agent yet to create one.</summary>
    public static string NewAgentLink => "Create an agent";

    /// <summary>The heading of the page that says there is no page at an address.</summary>
    public static string NotFoundTitle => "Page not found";

    /// <summary>
    /// What that page says. It answers for an address that has no page, and for a page that is
    /// not for the user who asked for it.
    /// </summary>
    public static string NotFound => "There is no page for you at this address.";

    /// <summary>The text of the link that leads from there to the start page.</summary>
    public static string BackToStart => "Back to the start page";

    /// <summary>The title, in the browser, of the page that a request which failed is answered with.</summary>
    public static string ErrorTitle => "Something went wrong";

    /// <summary>The heading of that page.</summary>
    public static string ErrorHeading => "Something went wrong.";

    /// <summary>What that page says: nothing of the error itself (NFR-LOG-6).</summary>
    public static string ErrorRecorded => "The error has been recorded. Try again in a moment.";

    /// <summary>What it says before the reference that the error was logged under.</summary>
    public static string ErrorReference => "If it keeps happening, report it with this reference:";
}
