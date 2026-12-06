using Ecnanib.Accounts;

namespace Ecnanib.WebUi.Pages.Account;

/// <summary>
/// The texts of the two pages of the appearance, in one place (NFR-USA-4): the one among the
/// preferences, where a user chooses the theme of their account, and the one of a visitor, who
/// chooses the theme of their device (FR-THM-1, FR-THM-3, FR-UI-2). See docs/themes.md. The page
/// of a user also takes how much of the pages moves (FR-ANI-4), see docs/motion.md, and the time
/// zone that the pages write a time in (NFR-USA-3), see docs/times.md.
/// </summary>
public static class AppearancePages
{
    /// <summary>The heading of the page of a visitor. The page of a user is named by its screen.</summary>
    public static string Title => "Appearance";

    /// <summary>
    /// The name of the field that says which theme was chosen: of the choice on either page, and
    /// of the button of the bar. The three are sent to one address: see <c>WebUiModule.ThemePath</c>.
    /// </summary>
    public const string Field = "Theme";

    /// <summary>What the choices are a choice of: the heading over them, and their name as a screen reader says it.</summary>
    public static string Legend => "Theme";

    /// <summary>What a user is told about where their choices hold.</summary>
    public static string SavedToAccount =>
        "Your choice is saved to your account, and the pages look that way on every device you sign in on.";

    /// <summary>What a visitor is told about where their choice holds.</summary>
    public static string SavedOnDevice =>
        "Your choice is saved on this device, in this browser. Sign in to save a choice to your account, " +
        "which the pages then follow on every device you sign in on.";

    /// <summary>The themes, in the order that a page offers them: the one of a new user first.</summary>
    public static readonly IReadOnlyList<Theme> Choices = [Theme.System, Theme.Light, Theme.Dark];

    /// <summary>What a theme is called.</summary>
    public static string NameOf(Theme theme) => theme switch
    {
        Theme.Dark => "Dark",
        Theme.Light => "Light",
        _ => "System",
    };

    /// <summary>
    /// What the page says under the choice while the pages are as the device is set, before a
    /// script has said which of the two that is: the server is never told it.
    /// </summary>
    public static string FollowsDevice => "System follows your device and switches with it.";

    /// <summary>The same, with which of the two the device is set to now. The script of the frame shows the one that holds.</summary>
    /// <param name="dark">Whether the device is set to dark.</param>
    public static string FollowsDeviceNow(bool dark) =>
        dark
            ? "System follows your device and switches with it. Right now that is dark."
            : "System follows your device and switches with it. Right now that is light.";

    /// <summary>What the page says under the choice while a theme is chosen whatever the device is set to, with where that holds.</summary>
    /// <param name="theme">The theme that is chosen: dark or light.</param>
    /// <param name="ofAccount">Whether the choice is of an account, which holds on every device, and not of the device of a visitor.</param>
    public static string Always(Theme theme, bool ofAccount) => (theme, ofAccount) switch
    {
        (Theme.Dark, true) => "Always dark on every device you sign in on. Your choice is saved.",
        (Theme.Dark, false) => "Always dark in this browser. Your choice is saved.",
        (_, true) => "Always light on every device you sign in on. Your choice is saved.",
        _ => "Always light in this browser. Your choice is saved.",
    };

    /// <summary>What the page of the account says of the theme that is stored with it.</summary>
    public static string Stored(Theme theme) =>
        $"Theme: {NameOf(theme)}. Your choice is stored with your account, and is in a download.";

    /// <summary>The name of the form that saves how much of the pages moves.</summary>
    public const string MotionForm = "motion";

    /// <summary>The name of the field of that form that says what was chosen.</summary>
    public const string MotionField = "Motion";

    /// <summary>What those choices are a choice of: the heading over them, and their name as a screen reader says it.</summary>
    public static string MotionLegend => "Motion";

    /// <summary>What a form is told that names no such choice.</summary>
    public static string ChooseMotion => "Choose System, Reduced, or Full.";

    /// <summary>The choices, in the order that the page offers them: the one of a new user first.</summary>
    public static readonly IReadOnlyList<Motion> MotionChoices = [Motion.System, Motion.Reduced, Motion.Full];

    /// <summary>What a choice of how much moves is called.</summary>
    public static string NameOf(Motion motion) => motion switch
    {
        Motion.Reduced => "Reduced",
        Motion.Full => "Full",
        _ => "System",
    };

    /// <summary>
    /// What the page says under the choice while the pages move as the device asks, before a
    /// script has said what the device asks: the server is never told it.
    /// </summary>
    public static string MotionFollowsDevice => "System follows your device.";

    /// <summary>The same, with what the device asks now. The script of the frame shows the one that holds.</summary>
    /// <param name="reduced">Whether the device asks for reduced motion.</param>
    public static string MotionFollowsDeviceNow(bool reduced) =>
        reduced
            ? "System follows your device, which asks for reduced motion."
            : "System follows your device, which allows motion.";

    /// <summary>What the page says under the choice while its user chose how much moves, whatever the device asks.</summary>
    /// <param name="motion">What is chosen: reduced, or in full.</param>
    public static string Explain(Motion motion) => motion switch
    {
        Motion.Full => "Animation plays in full, even if the device asks for less.",
        _ => "Non-essential animation is replaced by instant changes.",
    };

    /// <summary>What the page of the account says of the choice that is stored with it.</summary>
    public static string Stored(Motion motion) =>
        $"Motion: {NameOf(motion)}. Your choice is stored with your account, and is in a download.";

    /// <summary>
    /// What the ticket under that choice is: an example, which shows how a stamp lands with what
    /// is chosen. It is of no agent, and its figures are of no market.
    /// </summary>
    public static string SampleTicket => "Sample ticket";

    /// <summary>What the example ticket is for, as a ticket of an agent says it: to open a long position.</summary>
    public static string SampleSide => "OPEN LONG";

    /// <summary>
    /// The figures of the example ticket, each after what a ticket calls it: the entry, the stop
    /// loss, the take profit, and the share of the capital that is at risk.
    /// </summary>
    public static IReadOnlyList<(string Label, string Figure)> SampleFigures =>
        [("ENT", "64,210.5"), ("SL", "63,880.0"), ("TP", "64,870.0"), ("RISK", "2.0%")];

    /// <summary>The button that stamps the example ticket, once for each press.</summary>
    public static string StampIt => "Stamp it";

    /// <summary>The first stamp that the button sets on the example ticket: what the risk checks say of a plan that passes.</summary>
    public static string StampApproved => "Approved";

    /// <summary>The second: what they say of a plan whose size was reduced.</summary>
    public static string StampReduced => "Reduced";

    /// <summary>The third: what they say of a plan that was refused.</summary>
    public static string StampVetoed => "Vetoed";

    /// <summary>The fourth: what is said of an order that the exchange filled.</summary>
    public static string StampFilled => "Filled";

    /// <summary>The name of the form that saves the time zone that the pages write a time in.</summary>
    public const string TimeForm = "times";

    /// <summary>The name of the field of that form that says what was chosen.</summary>
    public const string TimeField = "Times";

    /// <summary>What those choices are a choice of: the heading over them, and their name as a screen reader says it.</summary>
    public static string TimeLegend => "Time zone";

    /// <summary>What a form is told that names no such choice.</summary>
    public static string ChooseTime => "Choose This device or UTC.";

    /// <summary>The choices, in the order that the page offers them: the one of a new user first.</summary>
    public static readonly IReadOnlyList<TimeDisplay> TimeChoices = [TimeDisplay.Device, TimeDisplay.Utc];

    /// <summary>What a choice of the time zone is called.</summary>
    public static string NameOf(TimeDisplay display) => display switch
    {
        TimeDisplay.Utc => "UTC",
        _ => "This device",
    };

    /// <summary>What choosing it means, which the page says under the choice of the one that is chosen.</summary>
    public static string Explain(TimeDisplay display) => display switch
    {
        TimeDisplay.Utc =>
            "Times are written in UTC, whatever your device says: the time that Binance and the candles go by.",
        _ =>
            "Times are written in the time zone of the device that you sign in on, and each says how far that is from UTC. " +
            "A device says its time zone when you sign in on it.",
    };

    /// <summary>
    /// What the page says of the device that it is opened on, under the choices: the time zone
    /// that the device has said, by its name, with how far that is from UTC now.
    /// </summary>
    /// <param name="zone">The name of the time zone that the device has said.</param>
    /// <param name="offset">How far it is from UTC now, as a time says it.</param>
    public static string DeviceSays(string zone, string offset) =>
        $"This device has said that its time zone is {zone}, which is {offset} now.";

    /// <summary>
    /// What it says of a device that has said no time zone: the pages are in UTC there, also
    /// for a user who chose the device, and how the device comes to say one.
    /// </summary>
    public static string DeviceSaysNone =>
        "This device has said no time zone yet, so its times are in UTC. It says one when you choose This device here, or " +
        "sign in again.";

    /// <summary>What the page of the account says of the choice that is stored with it.</summary>
    public static string Stored(TimeDisplay display) =>
        $"Time zone: {NameOf(display)}. Your choice is stored with your account, and is in a download.";
}
