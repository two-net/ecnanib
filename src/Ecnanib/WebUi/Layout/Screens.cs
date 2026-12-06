using System.Globalization;
using Ecnanib.Accounts;
using Ecnanib.WebUi.Pages.Dashboard;
using Ecnanib.WebUi.Pages.Experience;
using Ecnanib.WebUi.Pages.Notifications;
using Ecnanib.WebUi.Pages.Usage;

namespace Ecnanib.WebUi.Layout;

/// <summary>A screen that the navigation leads to.</summary>
/// <param name="Name">What the link to it says.</param>
/// <param name="Path">Where the link leads.</param>
/// <param name="Under">
/// The paths that are part of the screen, each with every path below it. The link is marked
/// while one of them is open.
/// </param>
public sealed record Screen(string Name, string Path, params string[] Under)
{
    /// <summary>
    /// The drawing that stands beside the name of the screen in the navigation of a narrow
    /// screen, or none for a screen that this navigation does not lead to.
    /// </summary>
    public IconName? Icon { get; init; }
}

/// <summary>
/// The screens of the application and how the navigation names them, in one place (FR-UI-2,
/// NFR-USA-4): the bar at the top of every page, the navigation at the foot of a narrow screen,
/// the sections of the preferences, and the texts of the frame. See docs/layout.md.
/// </summary>
public static class Screens
{
    /// <summary>The name of the service, which leads to the start page from every page.</summary>
    public static string SiteName => "Ecnanib";

    /// <summary>The text of the link that leads past the bar, which is the first of every page.</summary>
    public static string SkipLink => "Skip to the content";

    /// <summary>The id of the part of a page that holds its content, which that link leads to.</summary>
    public const string ContentId = "view";

    /// <summary>
    /// What a screen reader says of the name of the service in the bar, which leads to the start
    /// page from every page. It begins with the name as the bar writes it.
    /// </summary>
    public static string BrandLabel => "Ecnanib, welcome page";

    /// <summary>
    /// The name of the navigation at the foot of a narrow screen, as a screen reader says it.
    /// It leads where the bar leads, and no two navigations of a page share a name (NFR-USA-1).
    /// </summary>
    public static string BottomNavigation => "Main, at the foot of the screen";

    /// <summary>What opens the pages that the navigation of a narrow screen has no room for.</summary>
    public static string More => "More";

    /// <summary>The name of those pages together, as a screen reader says it.</summary>
    public static string MorePages => "More pages";

    /// <summary>The text of the link to the start page among them.</summary>
    public static string Welcome => "Welcome";

    /// <summary>The name of the button of the bar that opens what the account of the user leads to.</summary>
    public static string AccountButton => "Your account";

    /// <summary>The name of what that button opens, as a screen reader says it.</summary>
    public static string AccountMenu => "Your account";

    /// <summary>
    /// The name of the button of the bar that changes the theme, which says the theme that the
    /// pages are in now: <c>Theme: system. Change theme</c> (FR-THM-1).
    /// </summary>
    public static string ThemeButton(Theme theme) => theme switch
    {
        Theme.Dark => "Theme: dark. Change theme",
        Theme.Light => "Theme: light. Change theme",
        _ => "Theme: system. Change theme",
    };

    /// <summary>
    /// The name of the button of the bar that opens the notifications, with how many of them
    /// its user has not read: <c>Notifications, 3 new</c> (FR-NTF-1). It says the number as
    /// the mark on the button shows it, so <c>more than 9</c> where the mark says <c>9+</c>:
    /// the name of a control holds what the control shows (NFR-USA-1; WCAG 2.1, 2.5.3).
    /// </summary>
    public static string NotificationsButton(int unread) => unread switch
    {
        > MostMarked => $"Notifications, more than {MostMarked.ToString(CultureInfo.InvariantCulture)} new",
        > 0 => $"Notifications, {unread.ToString(CultureInfo.InvariantCulture)} new",
        _ => "Notifications",
    };

    /// <summary>What the mark on that button says: the number, and <c>9+</c> for more than nine.</summary>
    public static string UnreadMark(int unread) =>
        unread > MostMarked ? $"{MostMarked.ToString(CultureInfo.InvariantCulture)}+" : unread.ToString(CultureInfo.InvariantCulture);

    // The highest number that the mark on the button of the notifications says as it is.
    private const int MostMarked = 9;

    /// <summary>The heading of the notifications that the button opens.</summary>
    public static string NotificationsHeading => "Notifications";

    /// <summary>The button that puts them away.</summary>
    public static string Close => "Close";

    /// <summary>What they say while there are none.</summary>
    public static string NoNotifications => "Nothing yet. Trades, halts, and catalog changes appear here.";

    /// <summary>The name of the two controls of the strip that pause the pages and have them follow again, as a screen reader says it.</summary>
    public static string LiveGroup => "Live updates";

    /// <summary>The name of the button of the strip that pauses the pages: they then change no more by themselves (NFR-USA-1).</summary>
    public static string PauseLive => "Pause live updates";

    /// <summary>The name of the button of the strip that has the pages follow again.</summary>
    public static string ResumeLive => "Resume live updates";

    /// <summary>
    /// What the strip says of the prices beside it: where they are from, and when they were
    /// read. They are of the public market data of Binance, in its Live environment.
    /// </summary>
    public static string PricesReadAt(string at) => $"Prices are from Binance’s public market data, read at {at}.";

    /// <summary>What the strip says while no price was read yet, or Binance gave none.</summary>
    public static string PricesNotKnown => "Prices are from Binance’s public market data. None is known at the moment.";

    /// <summary>What the strip says of its prices while they come in: where they are from, and when the newest was read.</summary>
    public static string PricesAsOf(string at) => $"Prices are from Binance’s public market data, as of {at}.";

    /// <summary>What it says while nothing has come from Binance for a while: when the newest that it has was read.</summary>
    public static string PricesLastKnownAt(string at) => $"Prices are from Binance’s public market data. None has come since {at}.";

    /// <summary>What the strip says on pages that their user paused: since when they are as they are.</summary>
    public static string LivePausedAt(string at) => $"Live updates are paused. The pages show what was so at {at}.";

    /// <summary>The name of the prices of the strip together, as a screen reader says it.</summary>
    public static string Ticker => "Reference prices from Binance";

    /// <summary>
    /// What every page says while the global halt is on (FR-OPS-3): what it stops, and what it
    /// leaves as it is.
    /// </summary>
    public static string GlobalHaltOn =>
        "Global halt is on. No agent opens a new position. Open positions stay managed and protected.";

    /// <summary>The link of that notice, for an operator: to where the halt is switched.</summary>
    public static string OpenOperator => "Open Operator";

    /// <summary>
    /// What the foot of every page says of the risk, in one sentence (NFR-LEG-1). The risk
    /// disclosure, which the foot links to, says the rest.
    /// </summary>
    public static string RiskInShort =>
        "Automated trading can lose all of the capital you allocate. Demo results differ from Live. Nothing here is investment advice.";

    /// <summary>The name of the navigation of the bar, as a screen reader says it.</summary>
    public static string MainNavigation => "Main";

    /// <summary>The name of the sections of the preferences together, as a screen reader says it.</summary>
    public static string SettingsNavigation => "Preferences section";

    /// <summary>The name of the links to the legal documents at the foot of every page.</summary>
    public static string LegalNavigation => "Legal";

    /// <summary>The name of what the foot of a page leads a visitor to beside them, as a screen reader says it.</summary>
    public static string DeviceNavigation => "This device";

    /// <summary>
    /// What the foot of every page says of whose service this is (NFR-LEG-4): that it is
    /// independent of the exchange and of the AI providers, and that their names only say
    /// which services it works with. It names no company behind a provider. The name of the
    /// service is written in it, and not taken from <see cref="SiteName"/>: it is one text,
    /// which the rule of the names lists as it stands. See "Names and logos" in docs/legal.md.
    /// </summary>
    public static string Independence =>
        "Ecnanib is an independent service. It is not affiliated with, endorsed by, or sponsored by Binance " +
        "or by the providers of Claude, Gemini, GPT, and Grok. Those names say which services it works with, " +
        "and are trademarks of their owners.";

    /// <summary>The text of the link of a visitor to the page they sign in on.</summary>
    public static string SignIn => "Sign in";

    /// <summary>The text of the link of a visitor to the page they register on.</summary>
    public static string Register => "Register";

    /// <summary>The text of the button that signs a user out.</summary>
    public static string SignOut => "Sign out";

    /// <summary>
    /// The id of the form of the bar that signs a user out. The notice before a session ends
    /// names it, so its buttons send that form and the page has no second one: see
    /// <c>SessionNotice</c>.
    /// </summary>
    public const string SignOutFormId = "sign-out";

    /// <summary>
    /// What takes the focus when a page opens (NFR-USA-1), as a selector that the browser is
    /// given: what a form answered with, above the form, where the page has that, and the
    /// heading of the page otherwise. So a screen reader says first what the page is, or what
    /// became of what was sent, and the first stop of the keyboard after it is in the content.
    /// A page whose form names a field as wrong and says nothing above the form gives the
    /// focus to that field itself. See docs/accessibility.md.
    /// </summary>
    public const string FocusOnLoad = "main:not(:has(.form-error, .form-done)) h1, main .form-error, main .form-done";

    /// <summary>The name of the dialog that says the page is rejoining the server, as a screen reader says it.</summary>
    public static string ServerConnection => "Connection to the server";

    /// <summary>The name of the button that puts away what the page says of an error nothing handled, as a screen reader says it.</summary>
    public static string Dismiss => "Dismiss";

    /// <summary>What a screen reader is told while a page that was asked for is on its way for long.</summary>
    public static string Loading => "Loading the page.";

    /// <summary>What a page says when an error of it was handled by nothing.</summary>
    public static string UnhandledError => "An unhandled error has occurred.";

    /// <summary>The text of the link that asks for the page anew then.</summary>
    public static string Reload => "Reload";

    /// <summary>
    /// The language that the pages are written in, as a page says it to the browser and to a
    /// screen reader, on its first element: English (NFR-USA-4). It is the one place that says
    /// so. See docs/texts.md.
    /// </summary>
    public static string Language => "en";

    public static readonly Screen Dashboard =
        new(DashboardPages.Title, WebUiModule.DashboardPath, WebUiModule.DashboardPath) { Icon = IconName.Dashboard };

    /// <summary>The markets: every pair that an agent can trade, with its price (FR-UI-2).</summary>
    public static readonly Screen Markets = new("Markets", WebUiModule.MarketsPath, WebUiModule.MarketsPath) { Icon = IconName.Markets };

    /// <summary>The list of the agents, with the editor and the screen of each agent under it.</summary>
    public static readonly Screen Agents = new("Agents", WebUiModule.AgentsPath, WebUiModule.AgentsPath) { Icon = IconName.Agents };

    public static readonly Screen Experience =
        new(ExperiencePages.Title, WebUiModule.ExperiencePath, WebUiModule.ExperiencePath) { Icon = IconName.Experience };

    /// <summary>The AI usage of a user, which the account of the bar and the keys lead to.</summary>
    public static readonly Screen Usage = new(UsagePages.Title, WebUiModule.UsagePath, WebUiModule.UsagePath);

    public static readonly Screen Catalog = new("Model catalog", WebUiModule.CatalogPath, WebUiModule.CatalogPath) { Icon = IconName.Catalog };

    /// <summary>
    /// The preferences, which are the settings of FR-UI-2: the link leads to the appearance, as
    /// the first of their sections, and every page of the account is under it.
    /// </summary>
    public static readonly Screen Settings =
        new("Preferences", WebUiModule.AppearancePath, WebUiModule.AccountPath) { Icon = IconName.Preferences };

    /// <summary>The operator status screen, which the bar leads an operator to, and nobody else.</summary>
    public static readonly Screen OperatorStatus =
        new("Operator", WebUiModule.OperatorStatusPath, WebUiModule.OperatorStatusPath) { Icon = IconName.Operator };

    /// <summary>The start page, which the navigation of a narrow screen leads to among its further pages.</summary>
    public static readonly Screen Start = new(Welcome, WebUiModule.HomePath) { Icon = IconName.Home };

    /// <summary>
    /// The notifications of a user. The link to them is in the bar on a narrow screen too, and
    /// says how many are not read: see <c>NotificationsLink</c>.
    /// </summary>
    public static readonly Screen Notifications = new(NotificationPages.Title, WebUiModule.NotificationsPath, WebUiModule.NotificationsPath);

    /// <summary>The profile: the page of the account itself, and the page that deletes it.</summary>
    public static readonly Screen Profile = new("Profile", WebUiModule.AccountPath, WebUiModule.DeleteAccountPath);

    /// <summary>The security of an account, which is its two-factor authentication.</summary>
    public static readonly Screen Security = new("Security", WebUiModule.TwoFactorPath, WebUiModule.TwoFactorPath);

    public static readonly Screen Keys = new("API keys", WebUiModule.KeysPath, WebUiModule.KeysPath);

    public static readonly Screen Appearance = new("Appearance", WebUiModule.AppearancePath, WebUiModule.AppearancePath);

    /// <summary>
    /// The appearance for a visitor, who chooses the theme of their device there (FR-THM-3).
    /// The foot of a page of a visitor leads to it. A user has <see cref="Appearance"/>.
    /// </summary>
    public static readonly Screen DeviceAppearance =
        new("Appearance", WebUiModule.DeviceAppearancePath, WebUiModule.DeviceAppearancePath);

    /// <summary>
    /// The choice of email for critical events. What the service told a user is
    /// <see cref="Notifications"/>, and the two links have names of their own, so each says
    /// where it leads (NFR-USA-1).
    /// </summary>
    public static readonly Screen NotificationSettings =
        new("Notifications", WebUiModule.NotificationEmailPath, WebUiModule.NotificationEmailPath);

    /// <summary>The screens that the bar leads every user to, in its order.</summary>
    public static readonly IReadOnlyList<Screen> Bar = [Dashboard, Markets, Agents, Experience, Catalog, Settings];

    /// <summary>
    /// How many of them the navigation at the foot of a narrow screen has room for: the first
    /// of the bar. The others, the operator screen, and the start page are behind
    /// <see cref="More"/>.
    /// </summary>
    public const int AtTheFoot = 4;

    /// <summary>
    /// The settings of FR-UI-2, as the sections of the preferences, in their order: how the
    /// pages look, the keys, and the notifications first, and then the account itself.
    /// </summary>
    public static readonly IReadOnlyList<Screen> OfSettings = [Appearance, Keys, NotificationSettings, Profile, Security];

    /// <summary>The legal documents, in the order that the foot of a page links to them.</summary>
    public static readonly IReadOnlyList<LegalDocument> Legal =
        [LegalDocument.TermsOfService, LegalDocument.PrivacyPolicy, LegalDocument.RiskDisclosure];

    /// <summary>The path of an address, as a request asked for it: without what follows a question mark.</summary>
    public static string PathOf(string address) => new Uri(address, UriKind.Absolute).AbsolutePath;

    /// <summary>
    /// What the link to a screen says about the page that is open, for <c>aria-current</c>:
    /// <c>page</c> when the link leads to that very page, <c>true</c> when the page is a part of
    /// the screen, and nothing otherwise.
    /// </summary>
    /// <param name="screen">The screen that the link leads to.</param>
    /// <param name="path">The path of the page that is open.</param>
    public static string? CurrentOf(Screen screen, string path)
    {
        ArgumentNullException.ThrowIfNull(screen);
        ArgumentNullException.ThrowIfNull(path);

        if (Same(path, screen.Path))
        {
            return "page";
        }

        return screen.Under.Any(part => Same(path, part) || Below(path, part)) ? "true" : null;
    }

    /// <summary>Whether a page is one of the settings, which carry the navigation of the settings.</summary>
    public static bool IsOfSettings(string path) => CurrentOf(Settings, path) is not null;

    // An address is found whatever its case, and with a slash at its end or without.
    private static bool Same(string path, string other) =>
        string.Equals(Trimmed(path), Trimmed(other), StringComparison.OrdinalIgnoreCase);

    private static bool Below(string path, string other) =>
        Trimmed(path).StartsWith(Trimmed(other) + "/", StringComparison.OrdinalIgnoreCase);

    private static string Trimmed(string path) => path.Length > 1 ? path.TrimEnd('/') : path;
}
