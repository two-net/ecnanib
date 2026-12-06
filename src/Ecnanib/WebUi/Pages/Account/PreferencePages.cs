using Ecnanib.Notifications;

namespace Ecnanib.WebUi.Pages.Account;

/// <summary>
/// The texts that the sections of the preferences say alike, in one place (NFR-USA-4): what
/// stands under the heading that they share. The sections themselves are named by their
/// screens: see <c>Screens.OfSettings</c>. And the texts of the section of the notifications
/// that are of no other page: what the service tells a user on its pages, and the categories
/// of it that a user can turn off, with the names of their forms (FR-NTF-1). What that section
/// says of the email for critical events is in <c>NotificationPages</c>, with the other texts
/// of that email (FR-NTF-3).
/// </summary>
public static class PreferencePages
{
    /// <summary>What the preferences are, under their heading: their sections, in the order that the page offers them.</summary>
    public static string Explained => "Appearance, the keys you bring, notifications, your profile, and security.";

    /// <summary>What the first switch of the notifications is of: what the service tells a user on its own pages (FR-NTF-1).</summary>
    public static string InApp => "In-app notifications";

    /// <summary>What those are about, under the name of the switch. They are always on.</summary>
    public static string InAppExplained => "Positions, halts, key problems, retired models, and order failures.";

    /// <summary>What the switch of a category is called: the notifications that it turns off, and on again (FR-NTF-1).</summary>
    public static string NameOf(NotificationCategory category) => category switch
    {
        NotificationCategory.Positions => "Position opened or closed",
        NotificationCategory.AgentState => "Agent halted or needs attention",
        NotificationCategory.Catalog => "Model catalog changes",
        _ => throw new ArgumentOutOfRangeException(nameof(category), category, "The category has no name."),
    };

    /// <summary>
    /// Which notifications a category holds, under the name of its switch: each kind that
    /// <see cref="NotificationTypes.CategoryOf"/> says is of it, as the page of the
    /// notifications calls it. So the switch says no more and no less than it turns off.
    /// </summary>
    public static string Covers(NotificationCategory category) =>
        string.Join(", ", Enum.GetValues<NotificationType>().Where(type => NotificationTypes.CategoryOf(type) == category).Select(NotificationTypes.Describe)) + ".";

    /// <summary>
    /// What turning a category off does, and what it does not, under the switches (FR-NTF-1,
    /// FR-NTF-3): see "Muting a category" in docs/notifications.md.
    /// </summary>
    public static string MutedExplained =>
        "A category that is turned off is not announced. Its notifications are still stored and are listed with your " +
        "notifications as read, so nothing pops up for them and the bell does not count them. A critical event of such a " +
        "category is still sent by email while the email for critical events is on. What puts money at risk, such as an " +
        "order or a protection that failed and a liquidation warning, is of no category and cannot be turned off.";

    /// <summary>The id of the switch of a category, which its label names.</summary>
    public static string SwitchId(NotificationCategory category) => $"notify-{CodeOf(category)}";

    /// <summary>The name of the form that turns a category off, which is on the page while the category is on.</summary>
    public static string TurnOffForm(NotificationCategory category) => $"notify-off-{CodeOf(category)}";

    /// <summary>The name of the form that turns a category on again, which is on the page while the category is off.</summary>
    public static string TurnOnForm(NotificationCategory category) => $"notify-on-{CodeOf(category)}";

    /// <summary>The text of the button that turns a category off, on a page whose scripts have not run: it says which.</summary>
    public static string TurnOff(NotificationCategory category) => $"Turn off: {NameOf(category)}";

    /// <summary>The text of the button that turns a category on again, on a page whose scripts have not run: it says which.</summary>
    public static string TurnOn(NotificationCategory category) => $"Turn on: {NameOf(category)}";

    /// <summary>What the page tells a user who turned a category off, in a few words.</summary>
    public static string TurnedOff(NotificationCategory category) => $"Turned off: {NameOf(category)}";

    /// <summary>What it adds to that: what becomes of the notifications of the category from now on.</summary>
    public static string TurnedOffSays => "From now on these are listed with your notifications as read, and are announced nowhere.";

    /// <summary>What the page tells a user who turned a category on again, in a few words.</summary>
    public static string TurnedOn(NotificationCategory category) => $"Turned on: {NameOf(category)}";

    /// <summary>What it adds to that: from when the user is told again.</summary>
    public static string TurnedOnSays => "You are told of these again from now on.";

    /// <summary>
    /// What the forms and the ids of the page know a category by. It is a word of the code, and
    /// is not the name that the category is stored by.
    /// </summary>
    private static string CodeOf(NotificationCategory category) => category switch
    {
        NotificationCategory.Positions => "positions",
        NotificationCategory.AgentState => "agent-state",
        NotificationCategory.Catalog => "catalog",
        _ => throw new ArgumentOutOfRangeException(nameof(category), category, "The category has no forms."),
    };
}
