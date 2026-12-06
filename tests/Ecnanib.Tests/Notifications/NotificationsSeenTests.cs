using System.Net;
using System.Text.RegularExpressions;
using Ecnanib.Notifications;
using Ecnanib.Tests.Accounts;
using Ecnanib.WebUi;
using Ecnanib.WebUi.Pages.Notifications;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.Tests.Notifications;

/// <summary>
/// A notification can be marked as read (FR-NTF-1): a user who opens the notifications in the
/// bar of a page has read those that the bar listed, and the bar says so to the server, at an
/// endpoint that is no page. These tests hold the endpoint: that it marks the notifications of
/// its user through the one that the bar names, and none that was raised since, that one which
/// is another user's marks nothing, and that a request which is not signed in is answered with
/// nothing and marks nothing. See "The pages" in docs/notifications.md.
/// </summary>
/// <remarks>
/// That the form is refused without the token of its page, for a request that is signed in, is
/// held by <c>RequestForgeryTests</c>. What sends the form in a browser is the script of the
/// frame, which no test of these runs.
/// </remarks>
public partial class NotificationsSeenTests
{
    private const string Ada = "ada@example.com";
    private const string Grace = "grace@example.com";

    private static readonly DateTimeOffset Morning = new(2026, 11, 17, 9, 20, 0, TimeSpan.Zero);

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task What_the_bar_sends_marks_the_notifications_of_its_user_as_read_through_the_one_that_it_names()
    {
        using var application = new AccountsApplication();
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        var first = await application.GiveNotificationAsync(ada.Id, agentId: null, Morning.AddMinutes(1), "The first thing that happened.");
        var second = await application.GiveNotificationAsync(ada.Id, agentId: null, Morning.AddMinutes(2), "What happened after that.");
        var ofGrace = await application.GiveNotificationAsync(grace.Id, agentId: null, Morning.AddMinutes(1), "What happened to someone else.");

        // The page that the bar is on: its frame holds the form, with the token of the page,
        // and the bar names the newest notification that it lists.
        var page = await client.PageAsync("/");

        Assert.Matches($"<form [^>]*action=\"{WebUiModule.NotificationsSeenPath}\"[^>]*>", page);
        Assert.Equal(second.ToString(), NewestOn(page));

        // One that is raised after the page was written, which its user has not seen.
        var later = await application.GiveNotificationAsync(ada.Id, agentId: null, Morning.AddMinutes(3), "What happened since.");

        using var answer = await SendAsync(client, Browser.AntiforgeryTokenIn(page), NewestOn(page));

        // The answer says nothing: the bar is written again by itself when they are read.
        Assert.Equal(HttpStatusCode.NoContent, answer.StatusCode);
        Assert.Empty(await answer.Content.ReadAsStringAsync(Cancellation));

        // Those that the bar listed are read, the one that was raised since is not, and
        // neither is what another user was told.
        Assert.Equal([(first, true), (second, true), (later, false)], await ReadAsync(application, ada.Id));
        Assert.Equal([(ofGrace, false)], await ReadAsync(application, grace.Id));
    }

    [Fact]
    public async Task One_that_is_not_its_users_and_one_that_there_is_none_of_mark_nothing()
    {
        using var application = new AccountsApplication();
        var ada = await application.RegisterVerifiedAsync(Ada);
        var grace = await application.RegisterVerifiedAsync(Grace);
        using var client = application.CreateClient();
        await client.SignInAsync(Ada);

        var ofAda = await application.GiveNotificationAsync(ada.Id, agentId: null, Morning.AddMinutes(1));
        var ofGrace = await application.GiveNotificationAsync(grace.Id, agentId: null, Morning.AddMinutes(2));

        var token = Browser.AntiforgeryTokenIn(await client.PageAsync("/"));

        // The notification of another user, which was raised after her own: the form names
        // whose it is by nothing but the session, and one that is not hers is no mark of how
        // far she has read (NFR-SEC-3).
        foreach (var through in new[] { ofGrace.ToString(), Guid.CreateVersion7(Morning.AddHours(1)).ToString(), "not-an-id", string.Empty })
        {
            using var answer = await SendAsync(client, token, through);

            Assert.Equal(HttpStatusCode.NoContent, answer.StatusCode);
            Assert.Equal([(ofAda, false)], await ReadAsync(application, ada.Id));
            Assert.Equal([(ofGrace, false)], await ReadAsync(application, grace.Id));
        }
    }

    [Fact]
    public async Task A_request_that_is_not_signed_in_is_answered_with_nothing_and_marks_nothing()
    {
        using var application = new AccountsApplication();
        var ada = await application.RegisterVerifiedAsync(Ada);
        using var visitor = application.CreateClient();
        using var user = application.CreateClient();
        await user.SignInAsync(Ada);

        var told = await application.GiveNotificationAsync(ada.Id, agentId: null, Morning);

        // A visitor has no bar that sends it, and no notification to mark: a request without a
        // session is answered that way, with a token or without one.
        await visitor.PageAsync("/");

        using var named = new FormUrlEncodedContent([new(NotificationPages.ThroughField, told.ToString())]);
        using var without = await visitor.PostAsync(WebUiModule.NotificationsSeenPath, named, Cancellation);

        Assert.Equal(HttpStatusCode.NoContent, without.StatusCode);
        Assert.Equal([(told, false)], await ReadAsync(application, ada.Id));

        // And so is the request of a page whose session has ended since it was written: the
        // script that sent it is not sent to the page to sign in on, which it could not read.
        var page = await user.PageAsync("/");
        await user.SignOutAsync();

        using var ended = await SendAsync(user, Browser.AntiforgeryTokenIn(page), told.ToString());

        Assert.Equal(HttpStatusCode.NoContent, ended.StatusCode);
        Assert.Equal([(told, false)], await ReadAsync(application, ada.Id));
    }

    /// <summary>Sends what the bar sends when its user opens the notifications: the form of the frame, with the newest that was listed.</summary>
    private static async Task<HttpResponseMessage> SendAsync(HttpClient client, string token, string? through)
    {
        using var content = new FormUrlEncodedContent(
        [
            new("__RequestVerificationToken", token),
            new(NotificationPages.ThroughField, through ?? string.Empty),
        ]);

        return await client.PostAsync(WebUiModule.NotificationsSeenPath, content, Cancellation);
    }

    /// <summary>The newest notification that the bar of a page lists, as the bar names it for the script, or null when it lists none.</summary>
    private static string? NewestOn(string page) =>
        Newest().Match(page) is { Success: true } named && named.Groups[1].Value.Length > 0 ? named.Groups[1].Value : null;

    /// <summary>The notifications of a user, in the order that they were raised in, each with whether it is read.</summary>
    private static async Task<IReadOnlyList<(Guid Id, bool IsRead)>> ReadAsync(AccountsApplication application, Guid userId)
    {
        await using var context = await application.Contexts.CreateDbContextAsync(Cancellation);

        var stored = await context.Set<Notification>()
            .AsNoTracking()
            .Where(notification => notification.UserId == userId)
            .OrderBy(notification => notification.CreatedAt)
            .Select(notification => new { notification.Id, notification.IsRead })
            .ToListAsync(Cancellation);

        return [.. stored.Select(notification => (notification.Id, notification.IsRead))];
    }

    [GeneratedRegex("data-seen=\"([^\"]*)\"")]
    private static partial Regex Newest();
}
