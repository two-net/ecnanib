using Ecnanib.Notifications;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Microsoft.AspNetCore.Http;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.Notifications;

/// <summary>Notifications that a test needs a user to have, without what raises them.</summary>
internal static class StoredNotificationRows
{
    /// <summary>What the notification of <see cref="GiveNotificationAsync"/> says.</summary>
    public const string Content = "The stop-loss of the position in BTCUSDT (Demo) could not be placed, so the position was closed at market.";

    /// <summary>
    /// Gives a user a notification about one of their agents, which they have not read, stored
    /// as the application stores one, with no email to be sent for it. It is for a test that is
    /// about something else, and needs a row in every table that holds rows of users, and for a
    /// test of the pages, which says when each was raised, and the mode that each is about.
    /// </summary>
    /// <returns>The id of the notification.</returns>
    public static async Task<Guid> GiveNotificationAsync(
        this AccountsApplication application,
        Guid userId,
        Guid? agentId,
        DateTimeOffset at,
        string content = Content,
        NotificationType type = NotificationType.ProtectionFailure,
        TradingMode? mode = null)
    {
        // An id of the time that the notification is of, as the application assigns one.
        var id = Guid.CreateVersion7(at);

        await using var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken);

        context.Add(new Notification(id, userId, type, agentId, mode, content, isRead: false, at, emailPending: false, emailedAt: null));
        await context.SaveChangesAsync(TestContext.Current.CancellationToken);

        return id;
    }

    /// <summary>
    /// What a user was told: what each notification is about, the agent that it is about, and
    /// what it says. In the order that they were raised in, and those of one moment by their
    /// agent and by what they say: the ids of one moment are in no order of their own.
    /// </summary>
    public static async Task<IReadOnlyList<(NotificationType Type, Guid? AgentId, string Content)>> ToldAsync(
        this AccountsApplication application, Guid userId)
    {
        await using var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken);

        var stored = await context.Set<Notification>()
            .AsNoTracking()
            .Where(notification => notification.UserId == userId)
            .ToListAsync(TestContext.Current.CancellationToken);

        return
        [
            .. stored
                .OrderBy(notification => notification.CreatedAt)
                .ThenBy(notification => notification.AgentId)
                .ThenBy(notification => notification.Content, StringComparer.Ordinal)
                .Select(notification => (notification.Type, notification.AgentId, notification.Content)),
        ];
    }

    /// <summary>
    /// Gives a user the row that says they opted in to email for critical events, as the page
    /// stores it. It is for a test that is about something else, and needs a row in every table
    /// that holds rows of users.
    /// </summary>
    public static async Task GiveEmailOptInAsync(this AccountsApplication application, Guid userId, DateTimeOffset at)
    {
        await using var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken);

        context.Add(new EmailOptIn(userId, at));
        await context.SaveChangesAsync(TestContext.Current.CancellationToken);
    }

    /// <summary>
    /// Gives a user the row that says they muted a category of notifications, as the choice
    /// stores it. It is for a test that is about something else, and needs a row in every table
    /// that holds rows of users.
    /// </summary>
    public static async Task GiveNotificationMuteAsync(
        this AccountsApplication application, Guid userId, DateTimeOffset at, NotificationCategory category = NotificationCategory.Positions)
    {
        await using var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken);

        context.Add(new NotificationMute(userId, category, at));
        await context.SaveChangesAsync(TestContext.Current.CancellationToken);
    }
}

/// <summary>
/// Reaches what a user muted, and what they were told, past any page: it asks
/// <see cref="INotificationMutes"/> and <see cref="INotifications"/> for whoever sent the
/// request, as a page of the choice does. A test hands <see cref="HandleAsync"/> to its
/// application, and asks with the browser of a user who is signed in.
/// </summary>
internal static class DirectMutes
{
    private const string MutesPath = "/mutes-notifications-directly";
    private const string ToldPath = "/reads-notifications-directly";

    /// <summary>What <see cref="MuteAsync"/> answers for a number that names no category.</summary>
    public const string NoSuchCategory = "No such category";

    /// <summary>Answers a request at one of the two paths, and leaves every other to the application.</summary>
    public static async Task<bool> HandleAsync(HttpContext request)
    {
        if (request.Request.Path.StartsWithSegments(MutesPath))
        {
            var mutes = request.RequestServices.GetRequiredService<INotificationMutes>();

            if (request.Request.Query["category"].ToString() is { Length: > 0 } category)
            {
                try
                {
                    await mutes.SetAsync(request, Enum.Parse<NotificationCategory>(category), bool.Parse(request.Request.Query["muted"].ToString()));
                }
                catch (ArgumentOutOfRangeException)
                {
                    await request.Response.WriteAsync(NoSuchCategory);

                    return true;
                }
            }

            await request.Response.WriteAsync(string.Join(", ", (await mutes.OfUserAsync(request)).Order()));

            return true;
        }

        if (request.Request.Path.StartsWithSegments(ToldPath))
        {
            var notifications = request.RequestServices.GetRequiredService<INotifications>();
            var list = await notifications.OfUserAsync(request, page: 1);

            // Oldest first, as a test raises them.
            await request.Response.WriteAsync(
                $"{await notifications.UnreadCountAsync(request)} unread of {list.Total}: " +
                string.Join(", ", list.Notifications.Reverse().Select(told => $"{told.Type} {(told.IsRead ? "read" : "unread")}")));

            return true;
        }

        return false;
    }

    /// <summary>
    /// Mutes a category for the user of a browser, or turns it on again, and answers with the
    /// categories that are muted then, in their order.
    /// </summary>
    public static Task<string> MuteAsync(this HttpClient client, NotificationCategory category, bool muted = true) =>
        client.PageAsync($"{MutesPath}?category={(int)category}&muted={muted}");

    /// <summary>The categories that the user of a browser muted, in their order.</summary>
    public static Task<string> MutedAsync(this HttpClient client) => client.PageAsync(MutesPath);

    /// <summary>
    /// What the user of a browser was told, as the page of the notifications lists it and as
    /// the count of a page says it: how many are not read, how many there are, and each by what
    /// it is about and whether it is read, in the order they were raised in.
    /// </summary>
    public static Task<string> ToldAsync(this HttpClient client) => client.PageAsync(ToldPath);
}
