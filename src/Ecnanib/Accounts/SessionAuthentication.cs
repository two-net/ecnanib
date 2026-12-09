using System.Globalization;
using System.Runtime.ExceptionServices;
using System.Security.Claims;
using System.Text.Encodings.Web;
using Microsoft.AspNetCore.Authentication;
using Microsoft.AspNetCore.WebUtilities;
using Microsoft.Extensions.Options;

namespace Ecnanib.Accounts;

/// <summary>
/// How a request is known to be signed in: by the session its cookie names (FR-ACC-2). See
/// docs/accounts.md.
/// </summary>
public static class SessionAuthentication
{
    /// <summary>The name of the authentication scheme, which is the application's only one.</summary>
    public const string Scheme = "Session";

    /// <summary>The path of the page a visitor signs in on.</summary>
    public const string SignInPath = "/sign-in";

    /// <summary>
    /// The path of the page that takes the code of a user with two-factor authentication, after
    /// the sign-in page took their password (FR-ACC-3).
    /// </summary>
    public const string SignInCodePath = "/sign-in/code";

    /// <summary>
    /// The path of the page a signed-in user proves who they are on again, before a sensitive
    /// action (FR-ACC-4). Whatever holds such an action back sends the browser here.
    /// </summary>
    public const string ReauthenticationPath = "/confirm-identity";

    /// <summary>The query parameter of these pages that says where to go afterwards.</summary>
    public const string ReturnUrlParameter = "returnUrl";

    /// <summary>
    /// The path of the connection that a page which follows what changes keeps open, with the
    /// paths under it. The framework names it. A request there is made by the page itself, and
    /// is no activity of its user: see <see cref="IConnectedSession"/>.
    /// </summary>
    public const string ConnectionPath = "/_blazor";

    /// <summary>
    /// The claim that says which session a request, or the connection of a page, was signed in
    /// with: the id of the session, which is not its token, and proves nothing.
    /// </summary>
    public const string SessionClaimType = "ecnanib:session";

    /// <summary>
    /// The claim that says how the pages look to the user of a request: the theme of their
    /// account, by the name of its member (FR-THM-3). It is read with the session on every
    /// request, so a page is written in the theme that the account has now, on every device.
    /// </summary>
    public const string ThemeClaimType = "ecnanib:theme";

    /// <summary>
    /// The claim that says how much of the pages moves for the user of a request: what their
    /// account says, by the name of its member (FR-ANI-4). It is read with the session on every
    /// request, as the theme is.
    /// </summary>
    public const string MotionClaimType = "ecnanib:motion";

    /// <summary>
    /// The claim that says which time zone the pages write a time in for the user of a request:
    /// what their account says, by the name of its member (NFR-USA-3). It is read with the
    /// session on every request, as the theme is.
    /// </summary>
    public const string TimeDisplayClaimType = "ecnanib:time-display";

    /// <summary>
    /// The path that a page asks at how long the session of its user has left, before it says
    /// that the session is about to end (NFR-USA-1). A request there is made by the page
    /// itself, and is no activity of its user. See <see cref="ISessionEnd"/>.
    /// </summary>
    public const string SessionLeftPath = "/session/left";

    /// <summary>
    /// The claim that says when the session of a request ends if nothing more is done with it,
    /// as a time in UTC. It is read with the session on every request, so a page says how long
    /// is left without asking again.
    /// </summary>
    public const string EndsClaimType = "ecnanib:session-ends";

    /// <summary>
    /// What a request is marked with, among its items, when a page of its user made it by
    /// itself: the page asked for itself again, as it said that it would. It is of the request,
    /// and not of the user, so it is no claim. See <see cref="SignedInUser.AskedAgain"/>.
    /// </summary>
    internal static readonly object AskedAgainItem = new();

    /// <summary>
    /// How long before a session ends its user is told so, and can say that they are still
    /// there (NFR-USA-1): a quarter of the period of inactivity, and two minutes at the most.
    /// It is never less than half a minute, so that there is time to read what is said and to
    /// answer it, also with the shortest period that the configuration file allows.
    /// </summary>
    /// <param name="idle">The period of inactivity after which a session ends.</param>
    public static TimeSpan WarnsBefore(TimeSpan idle)
    {
        var quarter = TimeSpan.FromTicks(idle.Ticks / 4);

        return quarter < LeastWarning ? LeastWarning : quarter > MostWarning ? MostWarning : quarter;
    }

    private static readonly TimeSpan LeastWarning = TimeSpan.FromSeconds(30);
    private static readonly TimeSpan MostWarning = TimeSpan.FromMinutes(2);

    /// <summary>
    /// What a request carries in its <c>Accept</c> header when a page asks for an address
    /// without leaving the page it is: how a page asks for itself again. The framework says it.
    /// </summary>
    internal const string AsksWithoutLeaving = "blazor-enhanced-nav=on";

    /// <summary>
    /// The address of one of these pages, with where to go afterwards carried along when there
    /// is somewhere to go.
    /// </summary>
    /// <param name="path">
    /// <see cref="SignInPath"/>, <see cref="SignInCodePath"/>, or <see cref="ReauthenticationPath"/>.
    /// </param>
    /// <param name="returnUrl">Where to go afterwards, as the page was given it.</param>
    public static string PageWith(string path, string? returnUrl) =>
        string.IsNullOrEmpty(returnUrl) ? path : QueryHelpers.AddQueryString(path, ReturnUrlParameter, returnUrl);

    /// <summary>
    /// Where to go after signing in: <paramref name="returnUrl"/> when it is a path of this
    /// application, and the start page when it is anything else. An address that leads elsewhere
    /// is never followed, so a link to the sign-in page cannot send a user on to another site.
    /// </summary>
    public static string LocalPathOrHome(string? returnUrl)
    {
        // A path starts with one slash. Two, or a slash and a backslash, start another host.
        var local = returnUrl is { Length: > 0 }
            && returnUrl[0] == '/'
            && (returnUrl.Length == 1 || (returnUrl[1] != '/' && returnUrl[1] != '\\'))
            && !returnUrl.Any(char.IsControl);

        return local ? returnUrl! : "/";
    }
}

/// <summary>
/// Reads the session cookie of a request and makes the user of its session the user of the
/// request, with the account's id as the name identifier. It also says whether that user is an
/// operator, which is decided here on every request and stored nowhere (FR-OPS-1).
/// </summary>
/// <remarks>
/// Authentication runs ahead of the error handling, so this does not throw. When the session
/// cannot be looked up, the request goes on as not signed in, with its cookie left alone, and a
/// page that needs a signed-in user fails with that error instead of asking the user to sign in.
/// </remarks>
internal sealed class SessionAuthenticationHandler(
    IOptionsMonitor<AuthenticationSchemeOptions> options,
    ILoggerFactory logger,
    UrlEncoder encoder,
    Sessions sessions,
    Operators operators)
    : AuthenticationHandler<AuthenticationSchemeOptions>(options, logger, encoder)
{
    private Exception? _lookupFailure;

    protected override async Task<AuthenticateResult> HandleAuthenticateAsync()
    {
        if (SessionCookie.TokenOf(Request) is not { } token)
        {
            return AuthenticateResult.NoResult();
        }

        SessionUser? user;
        try
        {
            user = await sessions.FindAsync(token, UseOf(Request), Context.RequestAborted);
        }
        catch (OperationCanceledException) when (Context.RequestAborted.IsCancellationRequested)
        {
            // The browser has gone, and with it whoever would get an answer.
            return AuthenticateResult.NoResult();
        }
        catch (Exception error)
        {
            _lookupFailure = error;

            // The error itself is logged in full, once, if a page turns out to need the user.
            Logger.LogWarning(
                "The session of a request could not be looked up, so the request goes on as not signed in: {Reason}",
                error.Message);

            return AuthenticateResult.NoResult();
        }

        if (user is null)
        {
            // The session has ended, so the browser need not send its token again.
            SessionCookie.Clear(Response);

            return AuthenticateResult.NoResult();
        }

        var identity = new ClaimsIdentity(
            [
                new Claim(ClaimTypes.NameIdentifier, user.Id.ToString()),
                new Claim(ClaimTypes.Name, user.Email),

                // Which session it is, for the connection of a page that follows what changes:
                // the connection is not asked for again, so the page asks whether its session
                // still stands. See IConnectedSession.
                new Claim(SessionAuthentication.SessionClaimType, user.SessionId.ToString()),

                // How the pages look to the user, for the page that this request is answered
                // with. See SignedInUser.ThemeOf.
                new Claim(SessionAuthentication.ThemeClaimType, user.Theme.ToString()),

                // And how much of them moves. See SignedInUser.MotionOf.
                new Claim(SessionAuthentication.MotionClaimType, user.Motion.ToString()),

                // And which time zone they write a time in. See SignedInUser.TimeDisplayOf.
                new Claim(SessionAuthentication.TimeDisplayClaimType, user.TimeDisplay.ToString()),

                // When the session ends if nothing more is done with it, for the page that
                // says so shortly before. See SignedInUser.SessionEndsOf.
                new Claim(SessionAuthentication.EndsClaimType, user.EndsAt.ToString("O", CultureInfo.InvariantCulture)),
            ],
            Scheme.Name);

        // What a page of the user asked by itself, for a page that remembers what its user
        // chose: see SignedInUser.AskedAgain.
        if (user.AskedAgain)
        {
            Context.Items[SessionAuthentication.AskedAgainItem] = true;
        }

        // What an operator function checks, apart from whose a row is. See OperatorAccess.
        if (operators.Includes(user.Email, user.IsVerified))
        {
            identity.AddClaim(new Claim(OperatorAccess.ClaimType, bool.TrueString));
        }

        return AuthenticateResult.Success(new AuthenticationTicket(new ClaimsPrincipal(identity), Scheme.Name));
    }

    /// <summary>
    /// What a request is to its session: the connection of a page that follows, a page that
    /// asks for itself again, a page that asks how long is left, or what its user did. Only
    /// the last is activity for certain.
    /// </summary>
    private static SessionUse UseOf(HttpRequest request) => new(
        IsConnection: request.Path.StartsWithSegments(SessionAuthentication.ConnectionPath),
        AsksAgain: HttpMethods.IsGet(request.Method)
            && request.Headers.Accept.Any(accept => accept?.Contains(SessionAuthentication.AsksWithoutLeaving, StringComparison.OrdinalIgnoreCase) == true)
            ? request.Path.ToUriComponent() + request.QueryString.ToUriComponent()
            : null,
        AsksWhatIsLeft: HttpMethods.IsGet(request.Method)
            && request.Path.Equals(SessionAuthentication.SessionLeftPath, StringComparison.OrdinalIgnoreCase));

    /// <summary>Sends a visitor who asked for a page of signed-in users to the sign-in page, and from there back.</summary>
    protected override async Task HandleChallengeAsync(AuthenticationProperties properties)
    {
        await HandleAuthenticateOnceAsync();

        if (_lookupFailure is { } failure)
        {
            // The user may well be signed in. This is inside the error handling, which answers
            // with the error page and logs the error.
            ExceptionDispatchInfo.Throw(failure);
        }

        // A page is asked for again after signing in. A form that was posted is not posted again.
        var page = Request.PathBase.Add(Request.Path).ToString();
        var returnUrl = HttpMethods.IsGet(Request.Method) || HttpMethods.IsHead(Request.Method)
            ? page + Request.QueryString
            : page;

        Response.Redirect(QueryHelpers.AddQueryString(
            SessionAuthentication.SignInPath, SessionAuthentication.ReturnUrlParameter, returnUrl));
    }

    /// <summary>Refuses a signed-in user what is not for them, such as an operator function.</summary>
    protected override Task HandleForbiddenAsync(AuthenticationProperties properties)
    {
        // The path without its query, which may carry what must not be logged.
        Logger.LogWarning(
            "User {UserId} was refused {Path}, which is not for them",
            SignedInUser.IdOf(Context),
            Request.PathBase.Add(Request.Path).ToString());

        Response.StatusCode = StatusCodes.Status403Forbidden;

        return Task.CompletedTask;
    }
}
