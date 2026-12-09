# Accounts

A visitor registers with an email address and a password, accepts the legal documents, and verifies the address with a link sent by email (FR-ACC-1, FR-ACC-7, FR-ACC-8, NFR-SEC-2). A user signs in with the address and the password, signs out, and resets a forgotten password by email (FR-ACC-2). Each of the three can be tried only so often (NFR-SEC-4). A browser that is signed in has a session, which ends after a period of inactivity (NFR-SEC-1). A user can turn on two-factor authentication with an authenticator app, and signing in then takes a code from the app after the password (FR-ACC-3). Sign-ins, re-authentications, new passwords, and the changes to two-factor authentication are recorded in the audit trail (NFR-LOG-7). Before an action that exposes keys or money, a user who is signed in proves again who they are (FR-ACC-4). A user can delete their account, which removes everything that belongs to it, and can download what is stored about them (FR-ACC-9, NFR-SEC-9). The only account type is the individual user (FR-ACC-5).

The code is in `src/Ecnanib/Accounts`, the pages in `src/Ecnanib/WebUi/Pages/Account` and `Pages/Legal`, and the email in `src/Ecnanib/Notifications`. The rules below are enforced by tests in `tests/Ecnanib.Tests/Accounts` and `tests/Ecnanib.Tests/Notifications`.

How requests travel, over TLS and with which cookies, and how the secrets in the database are encrypted, is in [security.md](security.md). Whose data a request reaches, and who is an operator, is in [ownership.md](ownership.md).

## Registering

The form is at `/register`. It asks for an email address, a password, and a tick for each of the three legal documents. While the service is not offered in every country, it also asks which country the visitor lives in.

| Rule | Detail |
|---|---|
| Email address | One `@`, with a name before it and a domain with a dot after it. It is trimmed and stored in lower case, so one address is one account however it is typed. |
| Password | 12 to 128 characters, counted as a person counts them. There are no rules about which characters. |
| Country | Asked only while the configuration file names a country that the service is not offered in. One of the list, and not one that the file names. See "The country a visitor lives in". |
| Legal documents | Each one accepted, in the version that is in force. |

What happens next depends on the address, but the visitor sees the same page, "Check your email", in every case:

| The address | What is stored | Email sent |
|---|---|---|
| Has no account | The account, not verified, and the three acceptances | A verification link |
| Has an account that is not verified | Only a new link, which ends the earlier one and sets the password when it is confirmed | A verification link, which says that confirming it means choosing a new password |
| Has a verified account | Nothing | A notice that someone tried to register, and that nothing changed |

Two things follow from this on purpose:

- **The form does not tell whether an address has an account.** The answer is the same, and so is the work done: every registration hashes the password, writes to the database, and sends one email.
- **A registration never changes an account that exists.** If it replaced the password of an account that is not verified yet, anyone who knows the address could take the account over.
- **The password of an address that was registered twice is chosen by whoever confirms it.** See "An address that was registered again" below.

If the email cannot be sent, the form says so and the error is logged. The account stays, and registering again sends a new link. That is also how to get a new link after one has expired. Such a link is one of an address that was registered again, so it asks for a password.

The form can be sent only so often, from one client and for one address, so it sends no address more email than that. See "Limits on attempts".

The log names an account by its id and never by its address.

### The country a visitor lives in

Restrictions by country are applied at registration (NFR-LEG-3). The configuration file names the countries that the service is not offered in, `Application:RestrictedCountries`, and nobody who says that they live in one of them is registered. Which countries those are is for counsel to say: see [legal.md](legal.md).

| Rule | Detail |
|---|---|
| **The form asks only while the file names a country.** | `IRegistration.AsksCountry`. With an empty list, which is what the tracked file has, the form has no such field, and a registration is not held to a country, whatever it brings. |
| **The visitor chooses from every country.** | A list of 250, by name, in the order of the alphabet, with a first choice that chooses none: the codes of `Countries`, in `Shared`, with the names of `CountryNames`. The countries that the service is not offered in are among them, so a visitor answers with where they live and is then told. |
| **A country that the file names is refused.** | "The service is not offered to people who live in Antarctica, so no account can be registered." No choice, and what is no code of a country, is refused too: "Choose the country that you live in." Both are problems of the form like a password that is too short: nothing is stored, no email is sent, and no attempt is counted. |
| **The answer is not kept.** | It is held against the list and then it is gone. No column holds it, no log event names it, no email says it, and the audit trail records no registration. Personal data stays what it was (NFR-SEC-9). `CountryRestrictionTests` holds that. |
| **It is what the visitor says.** | Nothing looks up where a request came from. |

What follows from keeping nothing is in "Restrictions by country" in [legal.md](legal.md): a country that is added to the list later does not reach the accounts that exist.

## Verifying the address

The email holds a link to `/verify-email?token=...` under `Application:PublicUrl`.

- The link works for 24 hours, once, and until a later link replaces it. A link that does not work gets one answer, whatever the reason.
- Opening the link shows a page with a button. The address is verified when the button is pressed, so a mail scanner that opens every link in a message verifies nothing.
- The token is 32 random bytes. The database keeps only its SHA-256 hash, so reading the database gives nobody a link that works.
- The query parameter is called `token`, which the masking of the log recognises, so a logged request shows `token=***`. See [logging.md](logging.md).

A user whose address is not verified can sign in, and cannot create agents or store a key. See "Creating agents" below, and "Storing a key" in [credentials.md](credentials.md).

### An address that was registered again

Someone can register an address that is not theirs, with a password of their own, and sign in to the account. If the first password still applied when the owner of the address registers later and confirms it, the owner would have confirmed an account that someone else can sign in to.

So the link of a repeat registration sets the password:

| Link | Confirming it |
|---|---|
| Of the first registration | Verifies the address. It takes no password. |
| Of a later registration of the same address | Asks for a new password. With one, it verifies the address, replaces the password, and ends every session of the account. The new password is recorded in the audit trail. |

- The password typed on the form of a later registration is not kept. The page of the link asks for it, so the person who reads the mail of the address is the one who chooses it.
- `users.email_verification_sets_password` marks such a link. The migration that added the column marked every link that was out at the time, because nothing stored told a first link from a later one.
- **Not covered:** an owner who confirms the first link of a registration they did not make. The email tells them to ignore it. If they confirm it anyway, the account is verified with the password of whoever registered. A password reset is their way in, and it ends every session. It is no way in once whoever registered has turned on two-factor authentication, which a verified account can: a reset does not turn that off.

## Signing in

The form is at `/sign-in`. It asks for the email address and the password.

- The address is trimmed and compared in lower case, as it was stored.
- **A sign-in that fails gets one answer,** "The email address or the password is not right", whatever was wrong. An address without an account is checked against a hash that no password matches, so the time it takes is the same too.
- What no account can have is refused before anything is looked up or hashed: text that is not an email address, no password, or a password of more than 128 characters. The answer is the same one.
- **A password can be tried only so often,** from one client and for one address. After that the form answers "Too many attempts" for a while, whatever the password is, and whether or not the address has an account. See "Limits on attempts".
- A page that needs a signed-in user carries `@attribute [Authorize]`. A visitor who opens it is sent to `/sign-in?returnUrl=...` and comes back after signing in. `returnUrl` is followed only when it is a path of this application: it starts with one `/`, and holds no control character. Anything else leads to the start page. `/account` is the first such page.
- An account with two-factor authentication is not signed in by its password. It is asked for a code: see "Signing in with a code" below. Only the right password tells that an account has it on.
- **An account that an operator disabled is not signed in,** and is asked for no code. The right password is answered with "This account is disabled, so you cannot sign in", and a wrong one as for any account: only the right password tells that an account is disabled. See "Disabling an account".
- The log names the account by its id: `User {UserId} signed in`, `A sign-in failed: ...`.
- A sign-in is recorded in the audit trail, in the transaction that starts the session. One that fails is not: see "The audit trail".

`ISignIn` does the work. The pages are rendered on the server for each request, so the password and the code travel in a form post.

## Sessions

Signing in starts a session: a row of the `sessions` table, and a cookie in the browser that names it.

| What | Detail |
|---|---|
| The token | 32 random bytes, in the cookie. The table keeps only its SHA-256 hash, so reading the database gives nobody a session. |
| The cookie | `__Host-ecnanib-session`: `Secure`, `HttpOnly`, `SameSite=Lax`, for the whole host. The `__Host-` prefix makes a browser refuse it unless this host set it over TLS. |
| Kept when the browser closes | The cookie is kept for 400 days (`SessionCookie.Kept`), which is as long as a browser keeps any. So a user who closes the browser is still signed in when they come back, for as long as the session stands. How long the cookie is kept says nothing of how long a session lasts: the server ends the session, and takes the cookie of one that has ended from the browser. |
| One for each browser | Signing in again on a browser ends the session it had. A user can be signed in on several browsers. |
| Inactivity | A session ends when it has not been used for `Security:SessionIdleMinutes` (NFR-SEC-1): a week in the file in source control, and 30 days at the most, which is less than the cookie is kept for. The setting is read at startup and applies to the sessions that exist. A page says so shortly before: see "The notice before a session ends". |

Each signed-in request counts as activity, but for what a page does by itself: see "The session of a connection". It is not written on every request: a session whose stored time is less than a minute old is left as it is (less than that when the period is under an hour). The period counts from the stored time, which is never later than the last request, so **a session never lasts longer than configured**, and can end up to a minute early.

A session that has ended is deleted when its cookie is next seen, and the cookie is taken from the browser. So is a cookie that names no session, or that does not hold a token at all. The sessions of a user that ended on browsers which never came back are deleted when the user signs in. Those of a user who never signs in again stay until the account is deleted: no job removes them yet. See "Not built yet" in [retention.md](retention.md).

### How a request is signed in

`SessionAuthenticationHandler` is the application's one authentication scheme, registered by `AddAccounts()`. It reads the cookie, finds the session and its account with one query, and makes the account the user of the request: the name identifier is the account's id, and the name is its address. The user also names the session, by its id, which is not its token: `SignedInUser.SessionIdOf`. The Web UI and the API see the same user, and every log event of the request carries the id as `UserId`. See [logging.md](logging.md).

Whatever needs the user of a request asks `SignedInUser.IdOf(request)`, and asks for that user's rows with `OwnedBy`. The handler also says whether the user is an operator, for the policy that an operator function requires. See [ownership.md](ownership.md).

The query finds no session of an account that is disabled, as it finds none that has ended: no request is signed in for a disabled account, also where one of its sessions is still stored. See "Disabling an account".

The same query reads the theme of the account, and the user of the request says it: `SignedInUser.ThemeOf`. So a page is written in the theme that the account has now, on every device, and asks the database nothing more for it. See [themes.md](themes.md). It reads how much of the pages moves for the account in the same way, `SignedInUser.MotionOf`: see [motion.md](motion.md). And which time zone they write a time in, `SignedInUser.TimeDisplayOf`: see [times.md](times.md).

Authentication runs ahead of the error handling, so the handler does not fail a request. When the database cannot be reached:

- The request goes on as not signed in, the browser keeps its cookie, and a warning is logged.
- A page that needs a signed-in user answers with the error page and its reference. It does not send a user who is signed in to the sign-in form.

### Signing out

The button posts to `/sign-out`, from any page: it is behind the button of the account in the bar, with who is signed in. See "The bar" in [layout.md](layout.md). The session is deleted from the database and the cookie is taken from the browser, so a copy of the cookie stops working too. A sign-in of the browser that waits for a code ends in the same way.

A signed-in request must carry the token against request forgery. A request whose session has already ended is sent to the start page without one: the token of a page that is older than its session was made for the user the page showed.

### The notice before a session ends

A session ends after its period of inactivity, and it used to end without a word: a form that was filled in for longer than the period was sent to nobody. So a page of a user says shortly before that they are about to be signed out, and they can say that they are still there (NFR-USA-1; WCAG 2.1, 2.2.1). The session ends as before for a user who says nothing.

| What | Detail |
|---|---|
| When | `SessionAuthentication.WarnsBefore`: a quarter of the period before the end, two minutes at the most, and never less than half a minute. With the period of a week, two minutes before. |
| What it is | A dialog over the page, `SessionNotice.razor` in `src/Ecnanib/WebUi/Layout`, which names why and when: "… you will be signed out in about 2 minutes, at 14:32 UTC+1 …", in the time zone of the page (NFR-USA-3): see [times.md](times.md). The time is said once and does not count down, so a screen reader reads it once. Its texts are in `SessionPages`. |
| "Stay signed in" | Sends the form of the frame that signs out to `/session/stay` in its place. That is a request of the user, so it is activity, and the period starts anew. The key that closes a dialog says the same. |
| "Sign out now" | The button that signs out, said again in the dialog. |
| A user who says nothing | Is signed out when the period is over, as before. The page then asks for itself anew, which leads to the page that signs in, and from there back. |

```csharp
public interface ISessionEnd
{
    SessionEnd? Of(ClaimsPrincipal user);
}

public readonly record struct SessionEnd(DateTimeOffset At, TimeSpan Left, TimeSpan WarnsBefore);
```

| Rule | Detail |
|---|---|
| **A page is told how long its session has left, in seconds that the server counted.** | The query that signs a request in says when the session ends if nothing more is done with it, which the user of the request carries: `SignedInUser.SessionEndsOf`, as it carries the theme. `ISessionEnd` makes of it what is left, and the page writes that with the seconds of notice and where to ask: `data-left`, `data-warn`, and `data-ask` on the part around the dialog. The clock of the device has no part in it. A page of a visitor has no notice, and no dialog. |
| **The page asks again before it says anything.** | What it was told is of when it was written, and another window of the same browser may have used the session since. So the script asks at `/session/left` when the moment has come, and shows the dialog only when the answer says that little is left. It asks once more when the session is to have ended. A browser waits for 25 days at the most, and a session may have more left than that: the script then asks after the longest wait, and waits for the rest. |
| **Asking how long is left is no activity.** | A request for `/session/left` finds the session and does not count as use of it, as the connection of a page does not. An answer that kept the session would make the question pointless. |
| **"Stay signed in" does nothing but be a request.** | `/session/stay` answers how long is left now, which is the whole period. It checks the token against request forgery for a request that is signed in, as signing out does, and is listed in `ForgeryRules` with why. |
| **Neither address is a page, and neither sends anyone to sign in.** | A visitor and a session that has ended are answered `{"left":0}`, and whatever is signed in `{"left":118,"says":"…"}`, in whole seconds rounded down and with the sentence of the dialog. A session that stands is never said to have ended. Neither answer is kept by a browser. |
| **The dialog adds no form and no heading to a page.** | Its two buttons name the form of the frame that signs out, `form="sign-out"`, and the first sends it to another address. So the script needs no token of its own, a page that offers no way to change anything has the forms of the frame and no other, and the outline of a page is as it was. It looks as every dialog of the pages does: what it is called at its head, what it says under that, and its buttons at its foot. |
| **A dialog that is open stays open while its page asks for itself again.** | The part around it is marked `data-permanent`, which the framework leaves as it is: only the three figures on it are written anew. A page that follows what changes asks for itself again without activity, so what it says is left falls, and the notice comes on it as on any page. |
| **The script holds no address, no text, and no time of day.** | `wwwroot/session.js`: it waits once, asks at the two addresses that the page names, shows and hides what the page wrote, and writes the sentence that the server said, as text. It polls nothing, reads no cookie, and stores nothing. `ScriptRuleTests` holds it, as every script and as it is written, to holding no address and no words, polling nothing, reading no cookie, and storing nothing, and lists it among the scripts that send something, with what it sends: see "The scripts of a page" in [security.md](security.md). |
| **When the server gives no answer, nothing is said of the session.** | The dialog shows with a line that says the server could not be reached, and the script asks again after a quarter of a minute. A session is never said to have ended by the script alone. |
| **A page works without the script.** | Its session then ends as it always did. The dialog is in the page and is never shown. |

`SessionNoticeTests` holds the server to these, and `AccessibilityBrowserTests` the dialog in a browser, when a run is told to: see [accessibility.md](accessibility.md).

### The session of a connection

A page that follows what changes keeps a connection open, over which the application writes to it: see [live-updates.md](live-updates.md). A page that is rendered for each request is checked with each request. A connection is signed in when it is made, by the handler above, and is not asked for again. And such a page makes requests that its user did not. `IConnectedSession` answers for both:

```csharp
public interface IConnectedSession
{
    Task<bool> StandsAsync(ClaimsPrincipal user, CancellationToken cancellationToken);
    void ExpectsPageAgain(ClaimsPrincipal user, string address);
}
```

| Rule | Detail |
|---|---|
| **What writes to a page over its connection asks whether the session of the connection still stands.** | `StandsAsync` takes the user of the connection, which names its session. The session stands while its row is there and was used within the period of inactivity. The feed of a page asks when the database says that a session of its user ended, and once a minute. |
| **Asking is no activity, and ends nothing.** | A session that is past its period ends when a request next carries its token, as before. |
| **A session stands for its own user alone.** | It is asked for with `OwnedBy`. A user who names no session, or whom nothing vouched for, has none that stands. |
| **A session that does not stand ends for the page.** | Nothing more is written to it, and the browser loads it anew, which leads to the page that signs in. So signing out, a new password, the deletion of the account, and an operator disabling the account end what an open page is told, as they end what a request is answered. |
| **The connection of a page is no activity of its user.** | A request under `/_blazor` is made by the page, and made again whenever the connection was lost. It finds the session, and does not count as use of it. |
| **A page that asks for itself again is no activity either.** | The feed of the page says `ExpectsPageAgain` first, with the path and the query of the page. The request of that session for that address which follows within 10 seconds, and asks the way a page asks without leaving the page that it is, is not written down as activity. |
| **A request with which a page asked for itself again says so to what answers it.** | `SignedInUser.AskedAgain`, for the one request that the page was expected with. Such a request is no choice of its user either: the dashboard keeps the mode that its user last chose on the device, and keeps nothing for it. See "One mode for each page" in [dashboard.md](dashboard.md). |
| **The word of a page is good for one request.** | Each page that says so is counted: two tabs of one address that hear the same change are both expected, and a third request counts. A request for another address, with another session, after the 10 seconds, or as a browser asks when its user follows a link, counts. |
| **The period of inactivity holds for a page that follows.** | Whatever a request is, a session that was not used for the period has ended when the request finds it. So a page that follows keeps no browser signed in that nobody sits at (NFR-SEC-1). |

What is expected is kept in memory, by each running instance for itself, as the limits on attempts are. `ConnectedSessionTests` holds Accounts to the rules above.

## Resetting a password

The form is at `/forgot-password`, linked from the sign-in page. It asks for the email address.

| The address | What is stored | Email sent |
|---|---|---|
| Has an account | A new link, which ends an earlier one | The reset link |
| Has no account | Nothing | A notice that the address has no account |

As with registration, the visitor sees the same page, "Check your email", in both cases, and every request sends one email. If the email cannot be sent, the form says so.

A link can be asked for only so often, from one client and for one address. A request that is refused sends nothing and replaces no link, so the link that was sent last still works. See "Limits on attempts".

The email holds a link to `/reset-password?token=...` under `Application:PublicUrl`.

- The link works for one hour, once, and until a later link replaces it. A link that does not work gets one answer, whatever the reason.
- The token is stored as the verification token is: only its SHA-256 hash, under a parameter that the log masks.
- The new password meets the rules of registration. One that does not is refused, and the link still works.

Setting the password does five things:

1. The password hash is replaced and the link is spent.
2. **Every session of the account ends,** in the same transaction. Whoever was signed in knew the earlier password, or held a browser of someone who did. A sign-in that waits for a code ends with them.
3. A verification link that sets the password ends too, or whoever holds it could replace the password that was just set. A first link, which only verifies the address, stands.
4. The new password is recorded in the audit trail, in the same transaction, with where the request came from.
5. A notice is sent to the address, so that an owner who did not do this finds out. It is sent even when whoever set the password closes the connection at once. If it cannot be sent, the error is logged and the password is set all the same.

The user then signs in with the new password. A reset does not sign in, and **it does not confirm the address**: only a link from the registration form does, because that form is where the legal documents are accepted. **It does not turn two-factor authentication off** either, and it does not end a wait after too many wrong codes: whoever reads the mail of the address would otherwise need nothing else.

A sign-in with the earlier password cannot slip in behind a reset. Starting a session locks the account's row and checks that the password hash is still the one that was verified, and a reset changes that row before it ends the sessions. Whichever comes first, nobody stays signed in on the earlier password.

## Two-factor authentication

A user can protect their account with a second factor: a code from an authenticator app on their phone (FR-ACC-3). The app and the application share a key, and each works out the code of the present time from it. `ITwoFactor` turns it on and off, `ISignIn` asks for the code, and `TwoFactorCodes` judges a code wherever one is taken.

| What | Detail |
|---|---|
| The codes | Time-based one-time passwords as RFC 6238 defines them: HMAC-SHA1, six digits, a new code every 30 seconds. These are the values every authenticator app uses unless it is told otherwise. `Totp` makes them. .NET has what the algorithm needs, so no package is used. |
| The key | 20 random bytes. It is stored encrypted, and in no other form: see "The key" below. |
| Which codes are right | The code of the present 30 seconds, and of the 30 seconds before and after, for a clock that is a little off and for the time it takes to type. |
| Once | A code is accepted only for a later step of time than the last code that was accepted. So no code is accepted twice, also not when two requests bring it at the same time. A code that two of the three steps share is taken for the later one. |
| Recovery codes | Ten, for a user who has lost the app. See "Recovery codes" below. |

### Turning it on

The page is `/account/two-factor`, linked from `/account`.

1. The page shows a new key, as a QR code for the app to scan and as text for typing. The QR code carries what an app reads: the key, the name in `Application:Name`, and the address of the account, which the app shows beside the code.
2. The user enters the code that the app shows, and their password.
3. With both right, two-factor authentication is on. The answer shows the recovery codes.

| Rule | Why |
|---|---|
| **Nothing is stored until the first code is accepted.** Every opening of the page makes a new key. The form carries it back, encrypted for the account it was made for. | If a key were stored when the page is opened, someone who once held a session could open the page, note the key, and wait for the owner to confirm it. |
| The key of a page can be confirmed for 30 minutes (`TwoFactorRules.SetupLifetime`). Then the page offers another. | A page that was left open, by whoever was at the browser, is of no use to them later. |
| The password is asked for. | Someone at a browser that was left signed in could otherwise enroll an app of their own, and keep the account from its owner. |
| The address of the account must be verified. | An address that is not verified may have been registered by someone it does not belong to. Its owner can still take the account over by registering it again. They could not, if a code of the first registrant stood in the way. |
| Every other session of the account ends, and every sign-in that waits for a code. | They were started with the password alone. The browser that turned it on stays signed in. |
| The step of the first code is stored with the key. | The code that turned it on does not sign in as well. |

All of it is one transaction, which starts with one statement that sets the key only while the account has none, its address is verified, and its password is still the one that was checked. Of two requests at the same time, one turns it on and the other finds it on.

The QR code is drawn on the server, as part of the page, with the package `Net.Codecrete.QrCodeGenerator`, because .NET has no QR encoder of its own. The key goes to the browser of its user and nowhere else. The pages that show the key and the recovery codes are not stored by the browser: an answer with a form is sent with `Cache-Control: no-store`.

### Signing in with a code

The right password of an account with two-factor authentication starts **no session**. It starts a sign-in that waits for a code:

| What | Detail |
|---|---|
| In the database | A row of `pending_sign_ins`, with the hash of a token, as a session has. |
| In the browser | The cookie `__Host-ecnanib-sign-in`, which holds the token. It is not a session cookie, and opens no page. See [security.md](security.md). |
| How long | Ten minutes. Then the password is asked for again. A row that waited too long is deleted when the password of its account is next given. |
| The page | `/sign-in/code`, which the sign-in page leads to, with `returnUrl` carried along. It takes a code from the app or a recovery code, in one field. |

A code that is right ends the wait and starts the session, in one transaction. So **a session of an account with two-factor authentication never starts without a code that was accepted in the same transaction.** Four things keep it so:

- **The password step decides under its lock.** `Sessions.StartAsync` locks the row of the account, as it did before, and the same statement says whether the account asks for a code. Turning two-factor authentication on changes that row. So a password that arrives while it is being turned on waits, and then is asked for a code.
- **The code step locks the row first,** and then looks again whether the sign-in still waits. A password reset and turning two-factor authentication off both change the row and end the sign-ins that wait.
- **The code step ends the wait itself, or starts nothing.** Signing out ends a wait without the lock on the account. If it comes in while a code is judged, the code step finds the wait gone and is undone, and the code is not spent.
- **Whatever ends the sessions of an account ends its waiting sign-ins:** a password reset, the link of a repeat registration, and turning two-factor authentication on. So do turning it off and signing out, and giving a password again on the same browser.
- **Every transaction that changes the row takes its lock as the first thing it asks of the row.** None of them waits for another while holding a lock the other needs.
- **Two passwords of one account can be taken at the same time,** because the password step only shares the row. Each clears away the sign-ins of the account that waited too long, and leaves alone one that the other is ending, so neither waits for the other.

A browser that is signed in to one account and gives the password of another stays signed in to the first until the code is accepted.

### Wrong codes

A code of six digits can be found by trying, unless trying is limited.

| Rule | Detail |
|---|---|
| Five wrong codes in a row | Every code of the account is refused for 15 minutes. The fifth wrong code starts the wait, and the count starts again. The numbers are `TwoFactorRules.WrongCodesAllowed` and `TwoFactorRules.RefusedFor`. |
| While codes are refused | A code is not looked at, right or wrong, so trying gains nothing. A recovery code is not spent by it. |
| For the account | The count is the account's, whichever browser sends the codes and whichever form takes them: signing in, turning it off, making new recovery codes, or proving who one is again before a sensitive action. |
| A right code | Starts the count again. |
| What cannot be a code | Is refused and not counted: nothing, or text that is neither six digits nor sixteen letters and digits. |
| A right code from the app, a second time | Is refused and not counted. It was not a guess, and a form that is sent again by a reload is then harmless. |
| A recovery code, a second time | Is a wrong code, and is counted: its row is gone, so nothing tells it from a guess. |
| A wrong code | Is counted in the transaction that judged it, which is committed whatever the answer, and whether or not the browser is still there. |

At that rate, someone who has the password gets 480 tries a day at three codes in a million.

Only someone who has the password, or a browser that is signed in, can reach a form that takes a code, so only they can make the codes of an account be refused. The owner's answer to that is a new password, which also ends every session. The log has a warning for each wait: `The codes of user {UserId} are refused for {Minutes} minutes, after {WrongCodes} wrong ones in a row`.

### Recovery codes

Turning two-factor authentication on gives the user ten recovery codes, for the day they lose the app.

- A code is 80 random bits, shown as sixteen letters and digits in groups of four: `ABCD-EFGH-IJKL-MNOP`. It is the same in small letters, and with or without its hyphens.
- **A code works once.** It signs in, turns two-factor authentication off, makes new recovery codes, or is the code of a re-authentication, in place of a code from the app. Its row is deleted as it is found, so of two requests with one code, one finds it gone.
- **They are shown once,** in the answer that made them. The table `two_factor_recovery_codes` keeps only their SHA-256 hashes, so reading the database gives nobody a way in. A user who did not see that answer, because the form was sent twice or the connection broke, makes new ones.
- `/account/two-factor/recovery-codes` replaces all ten, for a user who has used some or lost the list. It takes a code. The earlier ones stop working, used or not.
- `/account` and `/account/two-factor` say how many are left.

### Turning it off

`/account/two-factor/turn-off` takes a code, from the app or a recovery code. The key and the recovery codes are deleted, and signing in takes the password alone again. This is also how a user moves to another phone: turn it off, and turn it on again with the new one.

### The key

The key is in `users.two_factor_secret`, encrypted by `StoredSecrets` with the active master key of the configuration file, and `users.two_factor_secret_key_id` names that key (NFR-SEC-5, FR-KEY-6). The value is bound to the account: copied to the row of another account, it does not decrypt. Accounts declares the column as a stored secret, so when the active master key has changed, the key is encrypted again with it at the next start, and the app of the user goes on working (FR-KEY-7). See "Stored secrets" in [security.md](security.md).

It is decrypted to judge a code, in memory, and forgotten when the code is judged (FR-KEY-9). No page shows it after it is turned on.

### Not covered

- A user who has lost both the app and the recovery codes cannot sign in. Nothing in the application turns two-factor authentication off for them. Until an operator can, it takes a statement on the database that sets the six `two_factor_` columns of the account to nothing (the count to 0) and deletes its recovery codes.
- No email tells the owner that two-factor authentication was turned on or off. The audit trail records it.

## Re-authentication

Being signed in is not enough for an action that exposes keys or money. Before one, the user proves again who they are (FR-ACC-4). `SensitiveAction` names these actions:

| Action | Member |
|---|---|
| Adding or replacing a key | `AddOrReplaceKey` |
| Switching an agent to Live | `SwitchAgentToLive` |
| Deleting the account | `DeleteAccount` |

| Rule | Detail |
|---|---|
| The proof | What signing in takes: the password, and for an account with two-factor authentication a code as well, from the app or a recovery code. |
| How long it holds | Ten minutes (`ReauthenticationRules.HoldsFor`), counted from the proof. An action that is done does not make it hold longer. |
| For which browser | The one that gave it. The proof is `sessions.reauthenticated_at`, in the row of that browser's session, and nowhere else. Another browser of the same user is asked itself. |
| Signing in | Is not a proof. A session starts without one, so the first sensitive action of a session always asks. |
| What ends it | Whatever ends the session: signing out, staying away for the period of inactivity, a password reset, and signing in again on the browser. |

### Doing something sensitive

Whatever does one of these actions asks `IReauthentication` first, on the server, in the request that asks for the action:

```csharp
if (!await reauthentication.IsRecentAsync(request, SensitiveAction.AddOrReplaceKey))
{
    // Not done.
}
```

- **The answer is read from the database at that moment,** for the session that the cookie of the request names. It is no for a request that is not signed in.
- **The action is not done when the answer is no.** A page then sends the browser to `SessionAuthentication.PageWith(SessionAuthentication.ReauthenticationPath, returnUrl)`, and the user comes back after the proof. A form that was posted is not posted again: the user fills it in again.
- **The check is in the action, and not only in the page that leads to it,** so it holds for a request that no page of the application made.
- The log says which action was held back: `User {UserId} is asked to confirm who they are before {Action}`.

An action that changes rows asks inside its own transaction, after it has locked the row of the account, with the form of the question that takes the context:

```csharp
if (!await reauthentication.IsRecentAsync(context, request, SensitiveAction.AddOrReplaceKey))
{
    // Not done.
}
```

The answer then holds until the action is done. Whatever ends the proof, such as a new password, changes that row, so it came before or waits.

Deleting the account is built, and asks this way: see "Deleting the account". So is adding or replacing a key, in Credentials: see [credentials.md](credentials.md). And so is switching an agent to Live, in Agents: see "The switch to Live" in [agents.md](agents.md).

### Proving it

The page is `/confirm-identity`, for signed-in users. It asks for the password, and for a code when the account has two-factor authentication on. `returnUrl` is followed as it is after signing in: only when it is a path of this application. Someone who has just proved it is sent on without being asked.

It is written as a dialog, as every page that asks once more is: see "What opens over a page" in [layout.md](layout.md). A question that opened over a page and needs the proof first is answered with this page, which takes its place in the dialog, and the proof leads on to the action that asked for it. "Cancel" confirms nothing, and leads to the screen that the action is a part of, which asks for no proof: the keys, the profile, the agents, and otherwise the dashboard.

`IReauthentication.ConfirmAsync` takes the proof:

- **For an account with two-factor authentication the code is judged first, and a code that is not right is the answer whatever the password was.** So someone at a browser that was left signed in, who does not have the app, learns nothing about the password from the form, and their wrong codes are counted: see "Wrong codes".
- **A right code is spent even when the password is wrong,** a recovery code included. The page asks for the next one. If the code could be given again, one code would serve for as many passwords as can be tried in the minute and a half that it is right.
- The password is verified before the transaction, because a hash takes its time. The transaction then locks the row of the account, judges the code, looks whether the password is still the one that was verified, and writes the time into the session. A password reset ends the session, so a proof never outlives the password it was given with.
- If the session has ended by then, nothing is written, the code is not spent, and the browser is sent to sign in.
- The proof is recorded in the audit trail, in the transaction that writes it into the session. A recovery code that is used here is recorded as everywhere, ahead of the proof it gave.
- **The password of an account can be tried here only so often.** For an account without two-factor authentication, whoever holds a browser that is signed in could otherwise find the password by trying. A proof that is refused is refused before anything is looked at, so it spends no code. See "The password of an account that is signed in" under "Limits on attempts".
- The log names the account by its id: `User {UserId} confirmed who they are`, `User {UserId} did not confirm who they are: the password was not right`.

## Limits on attempts

Signing in, registering, and asking for a password reset link can each be tried only so often (NFR-SEC-4). Without a limit, a password could be guessed at without a pause, and the two forms that send email could send one address as much of it as someone likes. `AttemptLimits` counts the attempts, and each of the three asks it first.

| What | From one client | For one email address | Within | In the configuration file |
|---|---|---|---|---|
| Signing in with a password | 30 times | 10 times | 15 minutes | `Limits:SignIn` |
| Registering | 10 times | 3 times | 60 minutes | `Limits:Registration` |
| Asking for a reset link | 10 times | 3 times | 60 minutes | `Limits:PasswordReset` |

These are the defaults of the tracked configuration file. Each key holds `PerClient`, `PerAddress`, and `Minutes`, and applies to every user alike. See [configuration.md](configuration.md).

| Rule | Detail |
|---|---|
| Within a period | A client, or an address, has room for an attempt while it has fewer than its number in the minutes that end now. So it is refused from its last attempt until its oldest one is that many minutes old, and then has room for one. |
| A client | The IP address a request came from, as the connection knows it. An IPv6 address counts as its network of 64 bits, because one subscriber is given that many addresses. Requests whose connection names no address count as one client. |
| An address | The email address as it is stored: trimmed and in lower case. It is counted whether or not it has an account, so **being refused does not tell whether an address has an account**. |
| Both or neither | An attempt counts for its client and for its address. One that either of them refuses counts for neither: a client that is refused uses up nothing of the addresses it names. |
| Being refused | Is not counted. Trying again while refused does not make the wait longer. |
| What is refused for what it is | Is not counted either: text that is not an address, no password, a registration that breaks a rule. It costs nothing, and tells nothing. |
| Before anything else | The limit is asked before an account is looked up, a password is hashed, or an email is sent, and a refused attempt does none of that. A refused request for a reset link replaces no link. |
| The answer | The form again, with "Too many attempts. Try again in up to 15 minutes.", and status 429. It is the same whatever the password was. The minutes are those of the period, which is the longest the wait can be. |
| The log | `A sign-in was refused: too many attempts from one client`, or `for one address`. It names neither of them. |

At the default, the password of one account can be tried 960 times a day on the sign-in form, from however many clients.

### The password of an account that is signed in

Two more forms take a password, both from a browser that is signed in: the page that asks for it before a sensitive action, and the form that turns two-factor authentication on. Someone at a browser that was left signed in could try passwords on them.

- **The two forms together take as many tries as the sign-in form takes for one address:** `Limits:SignIn:PerAddress` in `Limits:SignIn:Minutes`. They are counted for the account, whichever of its browsers tries.
- **They are counted apart from the sign-in form.** Someone who tries the sign-in form for an address does not keep its owner, who is signed in, from a sensitive action.
- **A proof that is refused spends no code,** and counts none as wrong: it is refused before the code is looked at.
- On the form that turns two-factor authentication on, a code that is not right is told so first and is not a try of the password. Whoever is at the browser can make as many keys and codes as they like, so the code keeps nobody out there.
- The log names the account by its id: `User {UserId} was refused confirming who they are: too many attempts for one account`.

### Using up the attempts of someone else

**Someone can use up the attempts of an address that is not theirs.** Its owner is then refused on that form until an attempt is old enough. This is decided: a limit for each client alone does not hold back guessing that is spread over many clients, and a limit for the address does.

| Form | What its owner loses for the period | What they keep |
|---|---|---|
| Signing in | Signing in on a browser that is not signed in. | Every session that is open, and the sensitive actions on it. |
| Registering | Registering the address, or getting a new verification link. | The link that was sent last. |
| Asking for a reset link | Asking for another link. | The link that was sent last, which nobody can replace while the address is refused. |

### Where the counts are

- **In memory, in each running instance.** They start again when the application does, and a second instance would count on its own.
- **Nothing of them is stored.** The address of a client, and an email address that may have no account, are not kept about anyone (NFR-SEC-9).
- What no longer counts is dropped once in a period, so an address that was tried once does not stay in memory.
- **Behind a proxy, the application must be told to believe the proxy's headers,** or every visitor counts as the one client that the proxy is. See "Behind a proxy that terminates TLS" in [security.md](security.md).

### Not covered

- The pages of a link from an email, `/verify-email` and `/reset-password`, are not limited. Their token is 32 random bytes, which cannot be found by trying, and a link that does not work costs one query and no hash.
- The page that takes a code after the password has its own limit, for the account: see "Wrong codes".
- How many requests of any kind one client may make. That is for whatever stands in front of the application.

## Deleting the account

A user can delete their account (FR-ACC-9). The page is `/account/delete`, linked from `/account`, the profile among the preferences. It is written as a dialog, and has a link that keeps the account and leads back to the profile. `IAccountDeletion` does the work.

| Rule | Detail |
|---|---|
| Re-authentication | Deleting the account is a sensitive action. The page is shown only to a user who has just proved again who they are: everyone else is sent to `/confirm-identity` and comes back. The button asks again, in the action. |
| Agents | The account is deleted only while every agent of the user is stopped. Otherwise the page says so, and nothing is deleted. See "Agents" below. |
| Operators | The account of an operator is not deleted while the configuration file lists its address. The page says so in place of the form, and asks for no proof first. See "An operator" below. |
| What goes | The row of `users`, and with it every row that belongs to the user, in every table. Stored keys are such rows, so they are gone at once. Nothing is marked now and removed later. |
| What stays | The rows of the service, which carry no owner. The global halt is such a row: it stays as it is, and who switched it last is set to nobody. Statistics that count across users are such rows, once there are any. The platform-wide board stores none: it is worked out from the trades that are stored each time it is shown, so the trades of a deleted account leave it at once. See "The platform-wide board" in [experience.md](experience.md). |
| Sessions | Every browser of the user is signed out. The browser that deleted the account loses its session cookie, and is sent to `/account/deleted`, a page for visitors. |
| The address | Has no account any more. Registering it again makes a new account, with nothing of the earlier one. |
| A last message | Tells the address that the account was deleted. If it cannot be sent, the error is logged and the account is deleted all the same. The address is kept nowhere after it. |
| The audit trail | Records nothing: the events of an account go with it. The log has `User {UserId} deleted their account, which ended {SessionCount} sessions`. |

### An operator

What an operator does is recorded in the audit trail under their own account (FR-OPS-5), and the events of an account go with it. So an operator could switch the global halt and then delete the record of it with their account.

| Rule | Detail |
|---|---|
| **An operator does not delete their account** | `IAccountDeletion` asks `OperatorAccess.IsOperator` of the user of the request: as the page opens, before any proof is asked for, and again in the action, under the lock. The answer is `AccountDeletionOutcome.IsOperator`, and the log has `User {UserId} did not delete their account: the configuration file lists them as an operator`. |
| **Once the file no longer lists the address, they do** | Who is an operator is decided from the file, with each request. Taking an address off `Application:Operators` takes a restart, and whoever runs the service does it. After that the account is one like any other, and is deleted with its events, those of what its user did as an operator among them. |
| **So the trail is kept from the operator, and not for good** | An operator cannot remove their own events alone. Keeping them after the account is gone would take a record that names no account, and is not built. |
| **The halt does not go with the account** | `runtime_flags.changed_by` is set to nobody, and the halt stays as it is. See "What is not asked for by owner" in [ownership.md](ownership.md). |
| **An operator is not disabled either** | An operator who was disabled could switch no global halt. See "Disabling an account". |

`AccountDeletionTests` refuses a listed operator, on the page and for a form that is posted all the same. `GlobalHaltTests` takes the address off the list, deletes the account, and finds the halt on and nothing of the account left.

### How it is done

Deleting an account is one transaction:

1. It locks the row of the account with `FOR UPDATE`, as the first thing it asks of the row.
2. It asks whether the user of the request is an operator, whose account stays: see "An operator".
3. Under that lock it asks whether the session of the request holds a proof that is recent enough.
4. It asks whether an agent of the user is not stopped.
5. It ends the sign-ins of the account that wait for a code, and then its sessions.
6. It deletes the row of `users`. The database deletes every row that points at it. A row of the service that says who changed it last is set to nobody: see [ownership.md](ownership.md).

The cookie, the log event, and the last message come after the commit.

- **The lock is the lock of a deletion,** and not the `FOR NO KEY UPDATE` of the other changes to an account. A weaker lock would let a row that points at the account be added while it is being deleted. It is taken first, so the transaction never has to make a lock stronger while it holds one.
- **The proof is looked at under the lock.** A new password ends the session that holds the proof, and changes the row, so it comes before the deletion or waits for it. An account is never deleted on a proof that was given with a password which no longer is one.
- **The sessions are ended before the row is deleted,** in the order every other transaction ends them: the sign-ins that wait, then the sessions. The database would end them with the account, in an order of its own, and two transactions that lock the same rows in different orders can each end up waiting for the other.
- **A form that is sent twice is answered as the first one was.** A request that finds its account gone is told that it is deleted.
- **A request of another browser that is under way when the account goes is answered.** `ITwoFactor` says that an account which does not exist has nothing on and is not verified, and the export sends the browser to sign in. Its next request is a visitor's.
- A sign-in of the browser that waits for a code is left alone. It may be one of another account: see "Signing in with a code".

### Agents

Accounts depends on no other component, so it cannot look at agents. It declares `IAgentActivity`, and Agents implements and registers it. See "When a lower component must trigger a higher one" in [architecture.md](architecture.md).

```csharp
public interface IAgentActivity
{
    Task<bool> HasAgentsNotStoppedAsync(EcnanibDbContext context, Guid userId, CancellationToken cancellationToken);
}
```

- **It is asked inside the transaction that deletes the account,** with the context that holds it.
- **An implementation locks the rows of the agents it reads** (`FOR UPDATE`). The lock on the account keeps an agent from being created, and does not keep one that exists from being started. With the rows locked, an agent that is started at the same moment is seen as not stopped, or waits and finds its account gone.
- **Agents answers it.** An agent stands in the way while it is active: in any state other than Draft or Stopped. A draft was never started, and stands in the way no more than a stopped agent. See [agents.md](agents.md).
- A user stops every agent on its page before the account is deleted. `AccountDeletionTests` has a test that fails when Agents has a table of its own and no implementation.

### That nothing is left

| Rule | How it is enforced |
|---|---|
| The rows of a user go with the account. | Each foreign key that carries the owner to `users` deletes the row with what it points at, at every row on the way. `OwnershipModelTests` reads the model. See [ownership.md](ownership.md). |
| Deleting an account leaves no row of its user, and changes no row of another. | `AccountDeletionTests` gives two users a row in every table of the model that holds rows of users, deletes one account, and compares. A table that is added later fails that test until the test gives both users a row in it. |

**That is of the database. A backup that was taken before the account was deleted still holds its rows,** until the backup is kept no longer, which is 14 days with the tracked file, and a restore of such a backup brings the account back. See "The files" and "Restoring by hand" in [backups.md](backups.md).

## Disabling an account

An operator can disable or enable a user account (FR-OPS-4). A disabled account is not signed in: its sessions end as it is disabled, and its password starts none. Nothing of it is deleted, and enabling it puts it back as it was. `IAccountDisabling` does it, in `AccountDisabling.cs`, and the pages are of the Web UI: see "Disabling and enabling an account" in [ownership.md](ownership.md).

```csharp
public interface IAccountDisabling
{
    Task<OperatorFoundAccount?> FindAsync(HttpContext request, string email);
    Task<OperatorFoundAccount?> FindAsync(HttpContext request, Guid accountId);
    Task<AccountSwitchOutcome> DisableAsync(HttpContext request, Guid accountId);
    Task<AccountSwitchOutcome> EnableAsync(HttpContext request, Guid accountId);
}

public sealed record OperatorFoundAccount(Guid Id, string Email, DateTimeOffset? DisabledAt, bool IsOperator);

public enum AccountSwitchOutcome { Done, AlreadySo, NotFound, IsOperator, Refused }
```

| Rule | Detail |
|---|---|
| **It is stored with the account** | As `users.disabled_at`: since when, and empty for an account that is not disabled. Who disabled it is in the audit trail, and in no column. |
| **Its sessions end at once** | `Sessions.EndAllAsync`, in the transaction that disables: every browser of the user is signed out, and a sign-in of theirs that waits for a code ends. A page of theirs that follows what changes stops within moments: see "The session of a connection". |
| **Its password starts no session** | `Sessions.StartAsync` asks under its lock, before a sign-in that waits for a code is made, and `ISignIn` answers `SignInOutcome.Disabled`. The page says "This account is disabled, so you cannot sign in", to the right password alone. A code that was asked for before signs nobody in: `SignInCodeOutcome.StartAgain`. |
| **No request is signed in for it** | The query that signs a request in finds no session of a disabled account. So an account that was disabled in the database by hand is signed out with its next request, though its sessions are still stored. |
| **One transaction, under the locks of both accounts** | The row of the operator and the row of the account are locked in one statement, in the order of their ids. A sign-in, a start of an agent, and a change to a key each take the lock of the account, so each comes before the disabling or finds the account disabled. |
| **What depends on the account is told** | Through `IAccountDependents`, in the same transaction. Agents implements it: the agents of the account that run move to Attention required. See "When an account is disabled" in [agents.md](agents.md). |
| **The account of an operator is not disabled** | `AccountSwitchOutcome.IsOperator`, their own included. |
| **Twice switches once** | An account that is as asked for already stays as it is: `AlreadySo`, and nothing is recorded. |
| **Enabling undoes the one thing** | It clears `disabled_at`. No session comes back, and no agent is moved: the user signs in, and resumes what they want to run. |
| **It is recorded under the operator** | `AccountDisabled` and `AccountEnabled` carry the operator as their user, and name the other account as their target. So the event is in the export of the operator, goes with the account of the operator, which is not deleted while they are one, and stays when the account that it names is deleted: the id then names nobody. |
| **Everything is asked again** | Each member asks `OperatorAccess.IsOperator` of the user of its request, whatever calls it, and answers a request that is not as for an account that is not there. |

What a disabled account still does, and does not:

- **Its links still work.** A verification link and a reset link start no session, so they are followed as before. A new password signs nobody in.
- **The service still works for it.** Its keys are checked, its positions are reconciled and protected, and its notifications are raised and sent. Only what its user would do is kept from it.
- **Its user cannot export or delete it.** Both need a session.

`AccountStanding.IsDisabledAsync` says whether an account is disabled, for what acts for a user and reaches the lock of the account only after it was disabled: Agents asks it before an agent starts to run.

`AccountDisablingTests` disables and enables an account from the pages, as an operator does, and holds each rule above to what is stored, recorded, logged, and shown.

## Exporting your data

A user can download what is stored about them (NFR-SEC-9). The link is on `/account`, and leads to `/account/export`. `IDataExport` reads the data, and an endpoint of the Web UI answers with it as a file.

| Section | What it holds |
|---|---|
| `exportedAt` | When the export was made. |
| `account` | The id, the email address, when it was registered and verified, whether two-factor authentication is on, since when, and how many recovery codes are left, the theme of the account (FR-THM-3): `System`, `Dark`, or `Light`, which time zone its pages write a time in (NFR-USA-3): `Device` or `Utc`, how much of its pages moves (FR-ANI-4): `System` or `Reduced`, and what the user said on the setup checklist (FR-UI-4): when they marked the decisions as reviewed, and when they considered Live, each empty while they have not. Not since when the account is disabled: a user who makes an export is signed in, so their account is not. |
| `legalAcceptances` | Each document that was accepted, with its version and the time. |
| `sessions` | Each browser that is signed in: when it signed in, and when it was last used. |
| `auditEvents` | Each event of the account in the audit trail: the action, what it was done to, when, and the IP address it came from. |
| `notifications` | Each notification of the user: what it is about, the id of the agent that it is about, the mode that it is about, what it says, whether it is read, when it was raised, and when it was sent by email as well, where it was. |
| `emailOptIn` | Whether the user opted in to email for critical events (FR-NTF-3): one row with when they did, and none for a user who is sent no such email. |
| `notificationMutes` | Which categories of in-app notifications the user muted (FR-NTF-1): one row for each, with the category and when they muted it, and none for a user who muted nothing. |
| `aiKeys` | Each key of an AI provider that is stored: its id, the provider, its last four characters, when it was saved, what its last check found and when, and the identifiers of the models that the provider listed to it, or nothing where it has listed none yet. Never the key. |
| `exchangeKeys` | Each Binance credential that is stored: its id, the environment, the last four characters of the API key, when it was saved, what its last check found and when, and what Binance said it may do: trade on Spot, trade on Futures, and work only from listed addresses. Never a key. |
| `agents` | Each agent: its id, its name, its mode, market, symbol, and timeframe, its allocated capital and the asset it is in, its risk settings, its state with its cause and since when, when it was created, whether its roles are reassigned automatically, and when the service last reassigned one. |
| `agentRoles` | Each role of an agent that was given a model: the id of the agent, the role, and the provider and the identifier of the model. |
| `agentStateChanges` | Each change of the state of an agent that the user has: the id of the agent, the state it came to, why, and when. |
| `lessons` | The lesson of each closed position of the user's agents (FR-EXP-8): the id of the agent, the mode, market, symbol, and timeframe of the position, when it was closed, its result in R, what the lesson says, what it is about, whether it is enabled, and when it was written. A lesson that waits to be written, or that could not be, says which, and has no words. |
| `boardOptOuts` | Whether the user left the platform-wide board (FR-EXP-10): one row with when they left, and none for a user whose trades are counted there. |

| Rule | Detail |
|---|---|
| **It holds no secret** (FR-KEY-8). | Not the hash of the password, not the key of two-factor authentication, not the hash of a token or of a recovery code, and not a key of an AI provider or of Binance. None of them says anything about the user, and each is of use only to someone who wants in. They are not read for an export at all. |
| It is the user's own. | The rows are asked for with `OwnedBy`, for the user of the session. See [ownership.md](ownership.md). |
| It is for a signed-in user. | A visitor is sent to sign in. It is not one of the three sensitive actions, so it asks for no proof. |
| It is a file. | JSON, one thing to a line, with the names of things and not their numbers. It is sent as an attachment called `account-data-<date>.json`, and with `Cache-Control: no-store`, so that neither the browser nor anything on the way keeps it. The link is marked `download`, so the browser asks for the file once. |
| Every table is decided. | `ExportRules` in [`DataExportTests.cs`](../tests/Ecnanib.Tests/Accounts/DataExportTests.cs) lists each table of users' rows as exported, or as not exported with why. A table that is added later fails the test until it is listed. |

Sixteen tables are not in this export. `pending_sign_ins` holds the hash of a token and a time, for ten minutes at most. `two_factor_recovery_codes` holds hashes: the export says how many codes are left. The other fourteen hold what the agents of a user traded and decided, and a user takes that out of the service as two downloads of their own, as CSV (FR-RPT-4): the trades and the decisions. See [export.md](export.md). `decision_cycles` holds what the teams of a user's agents decided, cycle by cycle, with the summary of the data package that each decided on: a cycle is a row of the CSV of the decisions, and a user reads each as a timeline on the pages of the agent (FR-CYC-10). `role_outputs` holds what their models answered, and `risk_checks` and `risk_check_rules` what the Risk Guard made of the plans of those cycles, rule by rule: the answer of each role, the verdict of each check, and the rules that a plan did not pass are on the row of their cycle. `positions` holds what the agents of a user traded: a closed position is a row of the CSV of the trades, with its result, which `position_results` holds, and the model that held each role when it was opened, which `position_roles` holds. `orders`, `fills`, and `fundings` hold the orders of those positions, their executions, and what the positions received and paid as funding: what they come to is on the row of the trade, and what a cycle placed is on the row of its decision. Neither file has them row by row, and a user has each of them at Binance. `equity_snapshots` holds the equity of an agent over time, and `equity_marks` what its loss limits are counted from: both are worked out from those trades, and are in neither file. The Decision Engine keeps all twelve, and may not use Accounts, which declares what this export is made of. `analyst_calls` and `shadow_trades` hold what Experience scores of those decisions: the calls of the analysts, each with whether the price went the way that was called, and what the plans that a Risk Manager vetoed would have produced. Experience keeps the two, and may not use Accounts either: they are worked out from the decisions, and are in neither file. None of the fourteen holds personal data: see "The record of a cycle" in [team.md](team.md), "The record of a check" in [risk-guard.md](risk-guard.md), "The record of an order" in [orders.md](orders.md), and "The data" in [experience.md](experience.md).

Accounts depends on no other component, so it cannot read the rows that a component above it keeps. It declares `IExportedPart`, and that component implements and registers it, once for each section. See "When a lower component must trigger a higher one" in [architecture.md](architecture.md).

```csharp
public interface IExportedPart
{
    string Section { get; }

    Task<IReadOnlyList<object>> ReadAsync(EcnanibDbContext context, Guid userId, CancellationToken cancellationToken);
}
```

- **A part is a section of the file,** beside the ones of Accounts, under the name it gives. It is there also when the user has no such rows, as an empty list.
- **A part asks for the rows of the user it is given,** with `OwnedBy`, and holds no secret.
- Credentials hands over `aiKeys` and `exchangeKeys` this way, Agents hands over `agents`, `agentRoles`, and `agentStateChanges`, and Notifications hands over `notifications`, `emailOptIn`, and `notificationMutes`, of which the last two are preferences of the user. See [credentials.md](credentials.md), [agents.md](agents.md), and [notifications.md](notifications.md).
- **Agents hands over `lessons` as well, which Experience keeps.** Experience may not use Accounts, and stays so: it recalls lessons into prompts, and what feeds a prompt is kept out of reach of personal data (FR-PRM-9). Agents may use both, and reads the rows of Experience as they are stored. See "The data" in [experience.md](experience.md).
- **Agents hands over `boardOptOuts` in the same way,** for the same reason: Experience keeps who left the platform-wide board. It is a preference of the user, and so it is in the export.

The log has `User {UserId} exported their data`, and nothing of the data.

## The audit trail

Security- and money-relevant actions are recorded in the table `audit_events`, in the database and apart from the logs (NFR-LOG-7). Accounts records its own: sign-ins, re-authentications, new passwords, the changes to two-factor authentication, an operator disabling or enabling an account, and an operator announcing, cancelling, or ending maintenance. Credentials records the changes to a key, and that an operator asked for a sync of the catalog, and Agents what a user does to an agent and an operator switching the global halt. Every action of the requirement is recorded: see "What is not recorded yet".

| Column | What it holds |
|---|---|
| `user_id` | The user who did it. For the one action that the service does itself, `KeyRejected`, the user it was done for: the owner of the key. |
| `action` | What was done, as the name of a member of `AuditAction`. |
| `target` | What it was done to, as a kind and an id: `user:<id>` for an account, `ai-key:<id>` for the key of an AI provider, `exchange-key:<id>` for a Binance credential, `agent:<id>` for an agent, and `maintenance:<id>` for maintenance that an operator announced. The account is that of `user_id`, but for what an operator does to the account of another user, where it is that other account. What the service has one of has a name in place of an id: `runtime-flag:global-halt`, which `AuditTarget.GlobalHalt` is, and `catalog:models`, which `AuditTarget.ModelCatalog` is. |
| `occurred_at` | When. |
| `origin` | The IP address the request came from, as the connection knows it, or nothing when it does not, or when no request did it. |

| Action | Recorded when |
|---|---|
| `SignedIn` | A session started: with the password, and for an account with two-factor authentication when the code was accepted. |
| `Reauthenticated` | The user proved again who they are, before a sensitive action. |
| `PasswordChanged` | A new password was set with a reset link, or with the link of an address that was registered again. |
| `TwoFactorTurnedOn` | Two-factor authentication was turned on. |
| `TwoFactorTurnedOff` | It was turned off. |
| `TwoFactorRecoveryCodesReplaced` | New recovery codes were made. |
| `TwoFactorRecoveryCodeUsed` | A recovery code was used, for any of the four things a code does. |
| `KeyAdded` | A key of an AI provider or of Binance was stored where none was. |
| `KeyReplaced` | A key was stored in place of the one that was stored. The id of the key stays the same. |
| `KeyDeleted` | A stored key was deleted, by its user. |
| `KeyRejected` | A stored Binance key was deleted by the service: when it was checked again, Binance reported that it can withdraw (FR-KEY-4). See "Binance permissions" in [credentials.md](credentials.md). |
| `AgentRiskSettingsChanged` | A risk setting of an agent was changed. |
| `AgentStarted`, `AgentPaused`, `AgentResumed`, `AgentStopped` | The user started, paused, resumed, or stopped an agent. |
| `AgentPositionCloseRequested` | The user asked for the position of an agent to be closed at market, by hand. It is recorded when it is asked for, before the order. See "The audit trail" in [agents.md](agents.md). |
| `AgentSwitchedToLive`, `AgentSwitchedToDemo` | The user switched an agent from Demo to Live, where it trades with real money, or back. See "The mode" in [agents.md](agents.md). |
| `GlobalHaltSwitchedOn`, `GlobalHaltSwitchedOff` | An operator switched the global halt on, or off (FR-OPS-3, FR-OPS-5). The event carries the operator as its user. See "The global halt" in [ownership.md](ownership.md). |
| `AccountDisabled`, `AccountEnabled` | An operator disabled the account of a user, or enabled it again (FR-OPS-4, FR-OPS-5). The event carries the operator as its user, and names the other account as its target. See "Disabling an account". |
| `CatalogSyncRequested` | An operator asked for a sync of the model catalog, outside its schedule (FR-OPS-4, FR-OPS-5). It is recorded when it is asked for, before a provider is asked. The target is `catalog:models`. See "On demand" in [catalog.md](catalog.md). |
| `MaintenanceAnnounced`, `MaintenanceCancelled`, `MaintenanceEnded` | An operator announced maintenance, cancelled it before it started, or ended it while it was under way (NFR-REL-6, FR-OPS-5). The event carries the operator as its user, and the target is `maintenance:<id>`, the row of what was announced. See "Announced maintenance" in [reliability.md](reliability.md). |

- **An event is written in the transaction of the action it records,** by `AuditTrail.RecordAsync`. It is stored when the action is, and not when it is not. `RecordAsync` refuses a context that holds no transaction.
- **A sign-in is recorded where the session is stored,** in `Sessions.AddAsync`, which is the one place. So no session starts without its event. A password that only leads to the page that asks for a code records nothing: nobody is signed in.
- **An event holds no secret, and cannot.** Nothing that makes one takes text: the action is a member of `AuditAction`, the target is made from an id by `AuditTarget`, and the origin is read from the connection by `AuditOrigin`. `AuditEvent` has no constructor that anything else can call. So what a request brought, such as a key or a password, cannot be written into the trail, whatever records the event.
- **The ids of events are in the order the events were recorded in.** An id starts with a time in milliseconds, and `AuditTrail` hands each one out for a later millisecond than the one before. So two events of one transaction are in order too: a recovery code, and then the sign-in it made. This holds for the events that one running instance records.
- **The origin is personal data,** and it is not on the list of NFR-SEC-9. It is kept because an audit trail that cannot say where an action came from does not show a takeover. It is the one thing stored about a person beyond that list: see "Personal data". It is in the export of the user's data.
- **The events of an account are deleted with the account.** So deleting an account is not an event: the log says that it was deleted.
- **An event is kept for a time.** It is deleted when it is older than the days of `Retention:AuditDays`, 730 in the tracked file, whatever it records: `AuditRetention` deletes them every hour, in small batches, found by the index of `occurred_at` (NFR-DAT-5). Deleting an event is not an event. See [retention.md](retention.md).
- Behind a proxy, the origin is the address of the browser only when the application is told to believe the proxy's headers. Otherwise it is the address of the proxy. See "Behind a proxy that terminates TLS" in [security.md](security.md).

Two actions are recorded though the requirement does not name them. A re-authentication says who was at the browser when keys or money were at stake. A new password by a link from the mail is how an account is taken over by whoever reads that mail.

### What is not recorded

| What | Why |
|---|---|
| A sign-in that fails, and a code that is not right | An event belongs to an account, and an address without an account has none to belong to. Recording only for the addresses that have one would make a failed sign-in do other work for them, and so tell whether an address has an account. They are in the log, and wrong codes are counted on the account. |
| Signing out | A session also ends by staying away, which is nobody's action. |
| Staying signed in, from the notice before a session ends | It is use of a session, as any request of its user is. |
| Registering, and verifying an address with a first link | They sign nobody in, and change no password. |
| Deleting the account | The events of an account go with it. |

### Recording an event

Whatever does one of the actions of the requirement records it, in its own transaction. Agents records what a user does to an agent this way. Starting one is recorded like this:

```csharp
await AuditTrail.RecordAsync(
    context, userId, AuditAction.AgentStarted, AuditTarget.Agent(agent.Id), now, AuditOrigin.Of(request), cancellationToken);
```

1. Add the action to `AuditAction`, and a method for the kind of target to `AuditTarget` when the kind is new. Both are in Accounts, so that the vocabulary of the trail is in one place.
2. Record inside the transaction that does the action, with the context that holds it. `RecordAsync` saves that context.
3. Take the origin from the request, with `AuditOrigin.Of`.
4. Write a test that does the action and finds the event, and mark it `[ShowsAuditOf(AuditAction.…)]`.
5. List the action in [`AuditRules.cs`](../tests/Ecnanib.Tests/Accounts/AuditRules.cs), under the action of the requirement that it records.

A component that may not use Accounts, such as the Decision Engine, records nothing itself. Whoever takes the request does: it opens the transaction, records the event, and hands its context down.

### What is not recorded yet

`AuditRules.cs` is the source of truth. It lists the actions that the requirement names, each with the members of `AuditAction` that record it, or with what it waits for. None of them waits any more: the last to be built were the actions of operators.

Each operator function is listed in `AuditRules.RecordedOperatorFunctions` with the members that record what an operator does there:

| Operator function | Recorded as |
|---|---|
| The page `/operator/global-halt`, and `GlobalHaltSwitch` of Agents, which asks whether the user of its request is an operator | `GlobalHaltSwitchedOn`, `GlobalHaltSwitchedOff` |
| The pages `/operator/accounts` and `/operator/accounts/{id}`. What switches an account is `AccountDisabling` of Accounts, which asks the same there. | `AccountDisabled`, `AccountEnabled` |
| The page `/operator/catalog-sync`, and `OperatorCatalogSync` of Credentials, which asks the same | `CatalogSyncRequested` |

What a user does to an agent is recorded: risk setting changes, starts, pauses, resumes, and stops, manual closes, and switches of its mode. Agents takes the request for a manual close and records it, and whatever keeps positions places the order. See "The audit trail" in [agents.md](agents.md).

`AuditRulesTests` fails for an action that still waits once what it waits for is built. And it fails for an operator function that is not listed: a page or an endpoint that requires the operator policy, something outside Accounts that calls `OperatorAccess.IsOperator`, or a component that asks the policy for a part of itself, and is not in `AuditRules.RecordedOperatorFunctions` with what records it. A screen of an operator that only shows is left out: the operator status screen is listed in `AuditRules.OperatorScreensThatOnlyShow`, and the same tests hold it to having no form of its own. See "Operators" in [ownership.md](ownership.md). It also fails for a member of `AuditAction` that no marked test shows being recorded.

## The setup marks

A first-time user sees a setup checklist on the dashboard: add keys, create a Demo agent, review its decisions, then consider Live (FR-UI-4). Its first two steps are read from the keys and the agents of the user. Its last two are what the user says of themself, and Accounts stores them with the account: `ISetupMarks`, in `SetupMarks.cs`. What the checklist makes of them is in "The setup checklist" in [dashboard.md](dashboard.md).

```csharp
public interface ISetupMarks
{
    Task<SetupMarks> ReadAsync(HttpContext request);
    Task SetAsync(HttpContext request, SetupMark mark);
}

public enum SetupMark { DecisionsReviewed, LiveConsidered }

public sealed record SetupMarks(DateTimeOffset? DecisionsReviewedAt, DateTimeOffset? LiveConsideredAt);

public static class SetupMarking
{
    public static Task<bool> RecordAsync(
        EcnanibDbContext context, Guid userId, SetupMark mark, DateTimeOffset at, CancellationToken cancellationToken);
}
```

| Rule | Detail |
|---|---|
| **A mark is a time in the row of the account.** | `users.decisions_reviewed_at` and `users.live_considered_at`, each empty until its user says so. A new account has neither. |
| **The first time stands.** | A mark is written only where it is empty: one that is set again changes nothing, and none is taken back. |
| **It is of the user of the session, and of no other** (NFR-SEC-3). | `ISetupMarks` takes the request, and no path and no form names a user. It fails for a request that is not signed in. An account that was deleted since the request was signed in said nothing. |
| **It is read where it is needed, and not with the session.** | The dashboard alone reads the marks, so a request is not told them as it is signed in, as it is told the theme. |
| **Whoever does what a mark says records it with their own transaction.** | `SetupMarking.RecordAsync`, as `AuditTrail.RecordAsync` is for an event: Agents stores that Live was considered with the switch of an agent to Live, so the mark is stored when the switch is, and not when it is not. See "The switch to Live" in [agents.md](agents.md). |
| **It asks for no proof of identity, and is in no event of the audit trail.** | A mark exposes no key and moves no money. The log says it, by the id of the user: "User {UserId} marked {SetupMark} on the setup checklist", once, when it is stored. |
| **It is in the export, and goes with the account.** | `decisionsReviewedAt` and `liveConsideredAt` of the section `account`. |
| **An account from before has considered Live if it switched an agent to Live.** | The migration `AddSetupMarks` adds the two columns, and gives such an account the time of its first switch, as the audit trail holds it. Nothing says that anyone reviewed decisions before, so no account did. |

`SetupMarkTests` in `tests/Ecnanib.Tests/Accounts` holds the application to it.

## Passwords

A password is stored only as a salted hash from Argon2id, a memory-hard algorithm (NFR-SEC-2). `PasswordHasher` makes and verifies the hashes, with the package `Konscious.Security.Cryptography.Argon2`, because .NET has no memory-hard algorithm of its own.

```
$argon2id$v=19$m=19456,t=2,p=1$<salt>$<hash>
```

| Part | Value |
|---|---|
| Memory | 19 MiB (`m=19456`, in KiB) |
| Passes | 2 |
| Lanes | 1 |
| Salt | 16 random bytes, new for every hash |
| Hash | 32 bytes |

These are the smallest parameters that OWASP's password storage guidance recommends for Argon2id. A hash names its own parameters, so they can be raised in `PasswordHasher` at any time: hashes made earlier still verify.

A password is brought to one Unicode form (NFKC) before it is hashed, so the same password typed on another device gives the same hash. No more hashes run at once than the machine has processors, because each holds its memory for as long as it runs.

The password is passed to `IRegistration` on its own, never inside a value that can be printed, and the form does not write it back into the page.

## Legal documents

At registration the user accepts the Terms of Service, the Privacy Policy, and the risk disclosure, and the accepted versions and the time are recorded (FR-ACC-8).

| What | Where |
|---|---|
| The texts | Pages of the Web UI: `/legal/terms`, `/legal/privacy`, `/legal/risk-disclosure`, in `WebUi/Pages/Legal`. The risk disclosure is written, at version `1.0`. The Terms of Service and the Privacy Policy are drafts at version `0.1` until their legal wording is written. |
| The version in force | `LegalDocuments.CurrentVersionOf` in `Accounts/LegalDocuments.cs`. |
| What a user accepted | The table `legal_acceptances`: one row for each user, document, and version, with the time. |

Each tick box on the form carries the version the page showed. A registration is refused unless it carries the version in force for every document, so nobody is recorded as accepting a text they did not see.

**To change a text,** change its page and its version in `LegalDocuments` in the same commit. A row of `legal_acceptances` is never changed: accepting a later version adds a row.

### The risk disclosure

The risk disclosure says what a user risks when an agent trades for them (NFR-LEG-1). Its text is in `RiskDisclosurePages`, in `WebUi/Pages/Legal`: two paragraphs that say what the document is and that it is about Live, then seven sections, each a heading and its paragraphs. The page writes them as they stand there.

| The specification requires that it states | The section that opens with it |
|---|---|
| That automated trading can lose all allocated capital. | "You can lose all of the capital you allocate" |
| That the aggressive profile raises that risk. | "The aggressive profile raises that risk" |
| That leverage can cause rapid losses. | "Leverage can cause rapid losses" |
| That nothing in the service is investment advice. | "Nothing in this service is investment advice" |
| That past results do not predict future results. | "Past results do not predict future results" |

Two sections say more than the five. "The limits reduce the risk and do not remove it" says that the Risk Guard, the stop-loss, and the loss limits guarantee nothing. "No AI model is a proven trader" says that no model has shown a reliable ability to trade (risk R3 of the specification).

| Rule | Detail |
|---|---|
| **The text is pinned to its version.** | `RiskDisclosureTests` holds the version and a fingerprint of the words together. A word that changes fails it, and its message says what to do: give the text a new version in `LegalDocuments`, then pin the new version and the new fingerprint. The message names the new fingerprint. |
| **The text holds no value of the configuration file.** | It names no leverage cap, no risk per trade, and no limit. A value that changed in the file would change what the document says, under a version that stayed. |
| **The draft is no longer accepted.** | A form that was opened while the disclosure was at `0.1` is refused, and says to read and accept the current one. |
| **It says in full what other pages say in short.** | The page that switches an agent to Live lists the risks with `AgentPages.LiveRisks` and leads to the disclosure, and so do the start page and the setup checklist. See [agents.md](agents.md). |

The wording was written from the specification. **It has not been reviewed by counsel.** A review that changes a word gives the text a new version, as any change does.

## The registration switch and fair-use limits

Both come from the configuration file, are read at startup, and apply to every user alike (FR-ACC-7). See [configuration.md](configuration.md).

| Key | Effect |
|---|---|
| `Application:RegistrationOpen` | When `false`, the form is replaced by a notice and no account is created. An address that registered earlier can still be verified. |
| `Application:RestrictedCountries` | The countries that the service is not offered in. While it names one, the form asks which country a visitor lives in, and refuses those. See "The country a visitor lives in". |
| `Limits:MaxAgentsPerUser` | The most agents one user may have. No account carries a limit of its own. |
| `Limits:SignIn`, `Limits:Registration`, `Limits:PasswordReset` | How often each may be tried. See "Limits on attempts". |

### Creating agents

Whatever creates an agent asks `IFairUse` first:

```csharp
var answer = await fairUse.MayCreateAgentAsync(userId, agentsOwned, cancellationToken);
```

| Answer | Meaning |
|---|---|
| `Allowed` | The user may create one more agent. |
| `EmailNotVerified` | The user has not verified their address (FR-ACC-1). |
| `AgentLimitReached` | The user has `Limits:MaxAgentsPerUser` agents already. |

Agents asks it for a new agent and for a copy of one, with the count that it reads under its lock on the account: see "Creating, changing, copying, and deleting" in [agents.md](agents.md).

## Personal data

Personal data is limited to the email address, the password hash, and preferences (NFR-SEC-9).

| What | Where it is stored |
|---|---|
| The email address | `users.email` |
| The password hash | `users.password_hash` |
| Preferences | Six. The theme of the account (FR-THM-3) is `users.theme`: `System`, `Dark`, or `Light`, which every account has, and which a new one has as `System`. See [themes.md](themes.md). How much of its pages moves (FR-ANI-4) is `users.motion`: `System` or `Reduced`, which a new account has as `System`. See [motion.md](motion.md). Which time zone its pages write a time in (NFR-USA-3) is `users.time_display`: `Device` or `Utc`, which a new account has as `Device`. It says which of the two, and not where a device is: that is kept on the device. See [times.md](times.md). Whether the user left the platform-wide board (FR-EXP-10) is a row of `board_opt_outs`, which Experience keeps: the id of the user and when they left, and no row for a user who did not. See "Leaving the board" in [experience.md](experience.md). Whether the user is sent email for critical events (FR-NTF-3) is a row of `email_opt_ins`, which Notifications keeps: the id of the user and when they opted in, and no row for a user who did not. See "Email for critical events" in [notifications.md](notifications.md). Which categories of in-app notifications the user turned off (FR-NTF-1) is a row of `notification_mutes` for each such category, which Notifications keeps as well: the id of the user, the category, and when they turned it off, and no row for a category that is on. It is chosen with the switches of the section of the notifications among the preferences. See "Muting a category" in [notifications.md](notifications.md). No column of these can say who someone is, so `PersonalDataRules` lists none of them. Each is in the export, and goes with the account. |
| **Beyond the list:** the IP address a security-relevant action came from | `audit_events.origin`. See "The audit trail". |

- **Which categories of in-app notifications the user muted is a preference as well** (FR-NTF-1), beside the ones of the table: the rows of `notification_mutes`, which Notifications keeps, each the id of the user, the name of a category, and when they muted it, and no row for a category that is on. No column of it can say who someone is, so `PersonalDataRules` lists none. It is in the export, and goes with the account. See "Muting a category" in [notifications.md](notifications.md).
- **The origin is the one exception,** and it is a decision: the specification lists it for an audit event, and an audit trail without it does not show a takeover. It is in the export, and goes with the account.
- [`PersonalDataRules.cs`](../tests/Ecnanib.Tests/Persistence/PersonalDataRules.cs) is the source of truth. It lists every column of `users` and of the tables of users' rows with what it holds, unless the type of the column cannot say who someone is: an id, a flag, a number, a time, or one of a fixed set of names.
- `PersonalDataTests` reads the model. A column that is added and not listed fails it, so what is kept about a person is decided in one visible place. The two lists of personal data are pinned there.
- The rule reads types and not meanings. A time, such as when a session was last used, or when a user marked a step of the setup checklist, is listed nowhere. It is in the export, and goes with the account.
- **The name of an agent is what its user typed,** to tell their agents apart, and is listed as that. Nothing asks a user for anything about themselves in it. It is shown to its user alone, is in the export, is in no log event, and goes with the account. See [agents.md](agents.md).
- **The country that a registration says is not stored.** It is asked only while the service is not offered everywhere, and is held against the configuration file and nothing else. So it is in no column, in no export, and in no log. See "The country a visitor lives in".
- The id of an account tells nothing about the person, so it is not personal data. See [ownership.md](ownership.md).
- The logs hold neither an address nor an origin: they name an account by its id. See [logging.md](logging.md).

A user can export this data and delete it: see "Exporting your data" and "Deleting the account".

## The data

| Table | Columns |
|---|---|
| `users` | `id`, `email` (unique), `password_hash`, `registered_at`, `email_verified_at`, `email_verification_token_hash` (unique), `email_verification_expires_at`, `email_verification_sets_password`, `password_reset_token_hash` (unique), `password_reset_expires_at`, `two_factor_secret`, `two_factor_secret_key_id`, `two_factor_enabled_at`, `two_factor_last_step`, `two_factor_failed_codes`, `two_factor_locked_until`, `theme`, `motion`, `time_display`, `decisions_reviewed_at`, `live_considered_at`, `disabled_at` |
| `legal_acceptances` | `user_id`, `document`, `version`, `accepted_at`. The rows of an account are deleted with it. |
| `sessions` | `id`, `user_id`, `token_hash` (unique), `created_at`, `last_active_at`, `reauthenticated_at`. The rows of an account are deleted with it. |
| `pending_sign_ins` | `id`, `user_id`, `token_hash` (unique), `expires_at`. The rows of an account are deleted with it. |
| `two_factor_recovery_codes` | `user_id`, `code_hash`, `created_at`. The rows of an account are deleted with it. |
| `audit_events` | `id`, `user_id`, `action`, `target`, `occurred_at`, `origin`. The rows of an account are deleted with it. |

An account's id is a version 7 UUID that the application assigns. A table that belongs to a user points at `users.id` (NFR-DAT-9). The five tables below `users` are such tables: their entities implement `IUserOwned`, and what is asked for a user is asked with `OwnedBy`. A session and a sign-in that waits are also found by the hash of their token, which is how a request comes to be signed in. See [ownership.md](ownership.md).

Deleting an account deletes its row of `users`, and the database deletes the rows of the five tables with it. See "Deleting the account".

`users` has no column for a kind of account, because there is one kind. Who is an operator is in the configuration file and is stored nowhere. `disabled_at` says since when an operator has an account disabled, and is empty for an account that is not: it is the status of an account in the data model of the specification. Who disabled it is in the audit trail.

The first three `two_factor_` columns are empty together or set together: two-factor authentication is on exactly while `two_factor_enabled_at` is set. None of the six has an index.

## Email

Accounts depends on no other component, so it cannot call Notifications. It declares `IAccountMailer`, and Notifications implements it: `AccountMailer` writes the messages and hands them to `IEmailAdapter`. See "When a lower component must trigger a higher one" in [architecture.md](architecture.md).

These are the messages of an account: a link, or a notice of what was done to the account. They go to the address that the request names, whoever asked. The one other email is what Notifications sends of its own, about a critical event, to a user who opted in and whose address is verified: see "Email for critical events" in [notifications.md](notifications.md).

The adapter is `SmtpEmailAdapter` in `Notifications/Adapters/Smtp`. It sends through the mail server of the `Email` section, with the package MailKit, over a connection of its own for each message. It logs each send with its outcome and duration, and never the address.

The file has no key for encryption. The port and the sign-in decide it:

| `Email` section | Connection |
|---|---|
| `Port` is 465 | Encrypted from the start. |
| `User` and `Password` are set | The server must offer STARTTLS, and the sign-in is sent only after it. A server that does not offer it gets nothing. |
| `User` and `Password` are empty | STARTTLS when the server offers it, and none when it does not. This is for a relay on the same machine. |

For development, `docker compose up -d` starts a mail server on `localhost:1025`, which the tracked configuration file names. It delivers nothing: read what the application sent at `http://localhost:8025`.

## Not built yet

- A button that sends the verification link again. Until then, a user gets a new link by registering again, which is not possible while registration is closed.
- Limits on attempts that outlast a restart, or that several instances share. The counts are in memory: see "Limits on attempts".
- Preferences, but for six. Whether a user left the platform-wide board is stored, and so are whether they are sent email for critical events, which categories of notifications they turned off, the theme of their account, how much of its pages moves, and which time zone they write a time in, and all six are in the export. The account page has no settings of its own: it says that there are those choices, but for the categories, which it does not name, and leads to the board, to the page of the email, where the categories are turned off too, and to the page of the appearance, where each is made. It is the profile among the preferences, whose sections are side by side under their heading on each of their pages: see "The head of a page" in [layout.md](layout.md). When another preference is stored, it is personal data of an allowed kind, and it is in the export.
- Keeping the audit events of operator actions for good. An operator cannot delete their account while the configuration file lists it, so they cannot remove their own events alone: see "An operator". Once the address is off the list, the account is deleted with its events. A record that outlasts the account would name no account, and is not built.
- Showing a user that an operator disabled or enabled their account, in their export. The event is the operator's: see "Disabling an account".
- A reason for disabling an account, and an email that tells its user. They are told at the sign-in, with the right password.
- Exporting or deleting a disabled account by its user: both need a session.
- A screen that shows a user, or an operator, the audit trail. A user reads theirs in the export.
- A way for an operator to turn two-factor authentication off for a user who has lost both the app and the recovery codes, and an email that tells the owner when it is turned on or off.
- What a protected endpoint under `/api` answers to a request that is not signed in. Today it would be sent to the sign-in page, as a page is. No such endpoint exists yet.
- Sharing what a page is expected to ask for between instances. A page that follows says to the instance of its connection that it asks for itself again, and a request that another instance takes counts as activity of its user. See "The session of a connection".
- A page that is loaded anew after its connection could not be made again. The browser asks for it as for any page, which counts as activity of its user.
- Removing accounts that were never verified, and the sessions and waiting sign-ins of users who never come back.
- The wording of the Terms of Service and of the Privacy Policy. The Privacy Policy is to say what goes to AI providers, under whose keys and whose terms (NFR-SEC-8): the pages of the keys and the page of an agent's prompts say it already. See [prompts.md](prompts.md).
- A review of the risk disclosure by counsel: see "The risk disclosure". What else is for counsel before the service opens to the public is in [legal.md](legal.md).
- Holding an account that exists to a restriction by country: at the sign-in, or when an agent is switched to Live. The country is asked at registration and not kept, so a country that the file names later reaches nobody who registered before. See "Not built yet" in [legal.md](legal.md).
- Asking a user who accepted an earlier version of a document to accept the one in force. A new version is accepted by whoever registers after it. An account that registered before it keeps its record of the version that it accepted, and is asked nothing.
