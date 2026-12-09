# Security

How requests travel between a browser and the application: over TLS, with cookies that are sent only over TLS and that scripts cannot read (NFR-SEC-1). How the application defends against injection, cross-site scripting, request forgery, and clickjacking (NFR-SEC-4). And how a secret is kept in the database: encrypted (NFR-SEC-5).

The options, the headers, and the encryption are in `src/Ecnanib/Platform/Security`, and the order of the request pipeline is in `src/Ecnanib/Program.cs`. The rules below are enforced by tests in `tests/Ecnanib.Tests/Security`, `tests/Ecnanib.Tests/Accounts`, and `tests/Ecnanib.Tests/Architecture`.

Sign-in, sessions, password reset, two-factor authentication, and re-authentication before a sensitive action are in [accounts.md](accounts.md). So is what is stored about a person, and how a user exports and deletes it (NFR-SEC-9). Whose data a request reaches, and the check that an operator function requires, are in [ownership.md](ownership.md). How often signing in, registering, and asking for a password reset may be tried is under "Limits on attempts" in [accounts.md](accounts.md). What an AI provider is sent, how a prompt is kept free of secrets and personal data, and what a prompt tells a model about untrusted content are in [prompts.md](prompts.md) (FR-PRM-8, FR-PRM-9, NFR-SEC-8). How the packages that the application is built from are scanned for known vulnerabilities is in [dependencies.md](dependencies.md) (NFR-SEC-10).

## TLS

"All traffic" here means the traffic between browsers or API clients and the application.

| Rule | How |
|---|---|
| A request over plain HTTP is not served. | It is answered with status 307 and the same address over TLS, at the port of `Application:PublicUrl`. This holds for pages, the API, and static files, and for a form that is posted. |
| The address users reach the application at is an `https` address. | `Application:PublicUrl` is checked at startup, with the rest of the configuration file. The links in emails are built from it. See [configuration.md](configuration.md). |
| A browser that has been here does not try plain HTTP again. | Outside the Development environment every answer over TLS carries `Strict-Transport-Security: max-age=31536000`, which is one year. Subdomains are not included: they are not this application's to decide for. An answer to `localhost` never carries it. |

The connections the application opens itself follow their own rules. The connection to the mail server is described under "Email" in [accounts.md](accounts.md). The connection to the database is what `ConnectionStrings:EcnanibDbContext` says.

### For development

The tracked configuration file names `https://localhost:7109`, and the launch profile listens there and on `http://localhost:5195`, which redirects. Trust the development certificate once:

```
dotnet dev-certs https --trust
```

### Behind a proxy that terminates TLS

When a proxy takes the TLS connections and passes the requests on over plain HTTP, the application must be told which requests arrived over TLS, or it redirects every one of them. Set the platform's own variable:

```
ASPNETCORE_FORWARDEDHEADERS_ENABLED=true
```

The application then believes the `X-Forwarded-Proto` and `X-Forwarded-For` headers of every request, whoever sent it. **Only the proxy may be able to reach the application's port.** Anyone else who can reach it can claim that a plain request arrived over TLS, and can claim to come from any address.

The variable also decides where a request is taken to come from. The limits on attempts count by that address, and the audit trail records it. **Without the variable, every request comes from the proxy:** all visitors then count as one client, and reach the limit of one client together. See "Limits on attempts" in [accounts.md](accounts.md).

## Cookies

Every cookie the application sets is `Secure` and `HttpOnly`, and at least `SameSite=Lax`. One place enforces it, the cookie policy at the start of the pipeline, so it holds for a cookie that a later feature or the framework adds.

| Cookie | Purpose | Attributes |
|---|---|---|
| `__Host-ecnanib-session` | The token of a session. See "Sessions" in [accounts.md](accounts.md). | `Secure`, `HttpOnly`, `SameSite=Lax`, `Path=/`, kept for 400 days: the server ends the session |
| `__Host-ecnanib-sign-in` | The token of a sign-in that waits for a code, from the page that took the password to the page that takes the code. It is set only for an account with two-factor authentication, and taken back when the code is accepted. See "Signing in with a code" in [accounts.md](accounts.md). | `Secure`, `HttpOnly`, `SameSite=Strict`, `Path=/`, no expiry |
| `__Host-ecnanib-antiforgery` | One half of the token against request forgery that every form carries. | `Secure`, `HttpOnly`, `SameSite=Strict`, `Path=/`, no expiry |
| `__Host-ecnanib-theme` | The theme that a visitor chose for their device: `dark` or `light`. It is set by the button of the bar that changes the theme and by the page that a visitor chooses on, says nothing of who they are, and is read by the server alone. See "The cookie of a visitor" in [themes.md](themes.md). | `Secure`, `HttpOnly`, `SameSite=Lax`, `Path=/`, kept for one year |
| `__Host-ecnanib-live` | That the pages of a device are paused, and change no more by themselves: `paused`. It is set by the button of the strip that pauses the pages, taken back by the same button, says nothing of who uses the device, and is read by the server alone, which writes a paused page without the part that makes a connection. See "Pausing" in [live-updates.md](live-updates.md). | `Secure`, `HttpOnly`, `SameSite=Lax`, `Path=/`, kept for one year |
| `__Host-ecnanib-mode` | The mode that the user of a device last chose on the dashboard or on the experience screen: `demo` or `live`. It is set when its user asks for one of the two at an address that says a mode, as the links of the choice on them do, and never by a page that asks for itself again. It says nothing of who uses the device, and is read by the server alone, which opens the two in that mode where their address says none. It chooses which of the two modes is shown, and nothing else: a link from another site that says a mode changes no more than that, and each page says its mode itself. See "One mode for each page" in [dashboard.md](dashboard.md) and "The experience screen" in [experience.md](experience.md). | `Secure`, `HttpOnly`, `SameSite=Lax`, `Path=/`, kept for one year |
| `__Host-ecnanib-said` | What a form leaves for the page that the browser is sent to after it, to be said once in a notice at the foot of that page: how it is to be taken, and its words, which are words of the application. The page takes it back as it writes them. A page that is asked for to show a part of it leaves it for the page that is shown, and what is no notice of the application says nothing. | `Secure`, `HttpOnly`, `SameSite=Strict`, `Path=/`, kept for one minute |
| `__Host-ecnanib-time-zone` | The time zone that a device said as its user signed in, by its name, such as `Europe/Berlin`. It is set by the page of the sign-in when the password was right, and by the page of the appearance, says nothing of who the user is, and is read by the server alone, which writes the times of a page in it. What names no time zone is not kept. See "The device" in [times.md](times.md). | `Secure`, `HttpOnly`, `SameSite=Lax`, `Path=/`, kept for one year |

The `__Host-` prefix makes a browser refuse a cookie unless it was set over TLS, for the whole host, and without a domain. So a site on another subdomain of the same domain cannot plant any of these cookies.

Because the cookies are `Secure`, a browser does not send them over plain HTTP. The tests speak TLS to the application for that reason.

## Defenses of a web application

The application defends against injection, cross-site scripting, request forgery, and clickjacking (NFR-SEC-4). Each defense below names the test or the rule that holds it in place.

### What every answer tells the browser

`BrowserDefenses` in `Platform/Security` sets four headers on every answer: a page, an answer of the API, a static file, the error page, and the redirect of plain HTTP. It is the first step of the pipeline, and it sets them as the answer starts, so that handling an error does not lose them.

| Header | Value | What a browser does with it |
|---|---|---|
| `Content-Security-Policy` | The policy below. | Runs no script and applies no style that is not the application's own, and shows the application in no frame. |
| `X-Frame-Options` | `DENY` | The same about frames, for a browser that does not know `frame-ancestors`. |
| `X-Content-Type-Options` | `nosniff` | Takes a file for what its content type says it is, and never guesses it to be a script. |
| `Referrer-Policy` | `same-origin` | Tells no other site the address of a page. The address of a link from an email holds its token. |

The policy, with the nonce of the answer:

```
default-src 'self'; script-src 'self' 'nonce-<nonce>'; style-src 'self'; connect-src 'self';
object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'
```

- **Scripts, styles, and fonts are files of the application.** A page carries no `<style>` element, no `style` attribute, no event handler such as `onclick`, and no script of its own: a browser would refuse each. What a page needs of them goes into a file under `wwwroot`, or beside its component. A size that follows a figure, such as how far a meter is filled, is written by a script from the figure that the page says: a script may set a style, and a page may not carry one. The fonts are files of this site too, which `default-src 'self'` lets a stylesheet load: see [dependencies.md](dependencies.md).
- **The scripts are listed, and every one is held to the same rules.** `ScriptRules` in `tests/Ecnanib.Tests/Scripts` lists them: `motion.js`, `session.js`, `times.js`, `shell.js`, `overlays.js`, `charts.js`, and `desk.js` in `wwwroot`, and the script of the dialog that rejoins the server, beside its component. Every page names each as a module, by an address of this site, after the script of the framework, and the application serves no script that is not listed. See "The scripts of a page".
- **The one script that is written into a page is the framework's import map.** It carries the nonce: 16 random bytes, new for every answer, so text that reaches a page cannot know it. `App.razor` reads it with `BrowserDefenses.NonceOf`.
- **One place says it.** By itself the framework says `X-Frame-Options: SAMEORIGIN` on a page with a form, and `frame-ancestors 'self'` on a page. Both are turned off, in `TransportSecurity` and in `WebUiModule`, and the headers above are the last word on every answer.
- **The connection of a page that follows what changes is to this host,** which `connect-src 'self'` allows: see "The connection of a page". What is written over it is text of the application's own components, encoded as every page is, and the styles of it are in `wwwroot/app.css`.
- **In the Development environment** `connect-src` also names `ws://localhost:*` and `wss://localhost:*`, which `dotnet watch` connects to when it reloads a page.

`BrowserDefenseTests` holds each kind of answer to the four headers. It also opens every page of the application, as a visitor and as a user, and fails for one that carries what the policy refuses. The pages are found by their routes, so a page that is added later is among them.

### The scripts of a page

A page works without its scripts: the server writes every page whole, and its forms and links do what they say. The scripts do in the browser what the reference design does there, from what the page wrote. `ScriptRuleTests` reads each as it is written and as the application serves it, and holds it to `ScriptRules`.

| Rule | How |
|---|---|
| A script runs no text as code. | No `eval`, and no `new Function`: the policy of the answer refuses both, and no script asks for them. |
| A script writes no markup from text. | No `innerHTML`, `outerHTML`, `insertAdjacentHTML`, and no `document.write`: text that reached a script would become elements. A script writes text as text, sets attributes, and moves elements that are there. |
| The one markup that a script brings into a page is a page of this application. | `overlays.js` shows a dialog over the page that a link to it is on: it asks for the page of the dialog, at the address of the link, and shows the part of it that the server marked as the dialog. What it shows is markup that the server wrote for that page, encoded as every page is, and the policy of the answer holds for it as for the page around it. |
| A page has one connection to the server. | No script opens a `WebSocket` or an `EventSource`, sends a beacon, starts a worker, or loads another script with `import()` or `require()` (NFR-ARC-6). The connection of a page that follows what changes is the framework's: see "The connection of a page". |
| No script polls. | None calls `setInterval`. What is done after a wait is done once. |
| Only the scripts that are listed send something. | `ScriptRules.Sending`: `session.js` asks how long the session has left and says that its user is still there, `shell.js` sends the form of the theme and the form that marks the notifications as read, and `overlays.js` asks for the page of a dialog and sends its form. Each sends to where the page says, in a form, a link, or an attribute, and with the token of the page where it changes something. No other script calls `fetch`. |
| No script holds an address. | Neither a path of this site nor an address with a host: so a script cannot be made to send anywhere but where a page of the application says. |
| A script keeps nothing on the device, and reads no cookie. | No `localStorage`, `sessionStorage`, or `indexedDB`, and every cookie is `HttpOnly`. What is kept is kept by the server. |
| A script holds no words. | See "The scripts and the stylesheets" in [texts.md](texts.md). |

A planted script in `ScriptRuleTests` breaks each of these once, and is found.

### Injection

| Rule | How |
|---|---|
| What a request brings reaches the database as a value, and never as part of a statement. | Every component asks through `EcnanibDbContext`. A query is written in LINQ. The few statements that are written as SQL use `ExecuteSqlAsync` and `SqlQuery`, which take an interpolated string and send each value in it as a parameter. |
| No code sends SQL that was put together as text. | `ExecuteSqlRaw`, `SqlQueryRaw`, and `FromSqlRaw` are among the methods that no code may call, in [`ComponentRules.cs`](../tests/Ecnanib.Tests/Architecture/ComponentRules.cs). |
| No component writes a database command of its own. | `System.Data` and the driver are reserved for `Platform`, in the same file. The statements that `Platform` sends itself, for its two locks, are fixed text with parameters. |
| Nothing a request brings becomes a line of an email. | An email address with a space or a control character in it is not one, for registration, sign-in, and password reset alike. See "Registering" in [accounts.md](accounts.md). |
| Nothing that a person typed, or a model wrote, becomes a formula of a spreadsheet. | A cell of a CSV file that would start as a formula does is given an apostrophe before it, and a cell that holds a comma, a quote, or the end of a line stands in quotes. See "The files" in [export.md](export.md). |

The application starts no process, and builds no file path from a request. `InjectionTests` registers, signs in, and asks for a reset link with SQL in the address, in the password, and in the token of a link: each is the text it is.

### Cross-site scripting

| Rule | How |
|---|---|
| A page writes what a person typed as text. | Razor encodes everything a page writes. The one way around it is a `MarkupString`, and every member of it is among the methods that no code may call, in `ComponentRules.cs`. |
| A script that reaches a page all the same is not run. | The policy: no script in a page without the nonce, none from another site, no event handler, and no text run as code. |
| A script could not read a cookie. | Every cookie is `HttpOnly`. See "Cookies". |
| A link cannot lead a user from the application to another site. | `returnUrl` is followed only when it is a path of this application. See "Signing in" in [accounts.md](accounts.md). The two buttons of the frame, which say which page they were pressed on, are answered the same way: anything but a path of this application leads to the start page. |
| What the application serves is not taken for a page. | `nosniff`, and the export of a user's data, and their trades and decisions as CSV, are sent as files to keep. |

`BrowserDefenseTests` types markup into the sign-in form, and registers an address that holds markup: an address may. Both come back as text, on the form and in the bar that names the user.

### Request forgery

| Rule | How |
|---|---|
| A form is taken only with the token of a page that the application served to the same browser. | Every form carries `<AntiforgeryToken />`. The token is in two halves, one in the form and one in the cookie `__Host-ecnanib-antiforgery`, and it is made for the user the page showed. The framework refuses a form that is posted to a page without it, with status 400, before the page sees the form. |
| An endpoint that is not a page has the check, or says why it need not. | [`ForgeryRules.cs`](../tests/Ecnanib.Tests/Security/ForgeryRules.cs) lists the endpoints that take more than a read without the framework's check, each with why: see "The endpoints that are no pages". |
| A request that another site makes does not carry the session. | The session cookie is `SameSite=Lax`. A browser sends it when the user follows a link from another site, and not with a form that another site posts or a connection that it opens. |
| Opening a link does nothing that a user would have to ask for. | The link of an email shows a page with a button, and the button is a form. See "Verifying the address" in [accounts.md](accounts.md). |

`RequestForgeryTests` posts each form that a visitor can post, without the token and with a wrong one, and with the token of another browser: nothing is stored and nothing is sent. The forms of signed-in users have such a test beside what they do. A test holds the endpoints to `ForgeryRules`: an endpoint that is added later, and takes a post without the check, fails it until it is listed.

#### The endpoints that are no pages

A page has the check by the framework. An endpoint that is no page has it only when it says so, and each of these checks the token itself:

| Endpoint | What posts to it | The check |
|---|---|---|
| `/sign-out` | The button that signs out, in the frame of every page of a user. | For a request that is signed in. One that is not has nothing to protect, and its page may be older than its session. |
| `/session/stay` | The button of the notice before a session ends, by `session.js`. | For a request that is signed in, as signing out. One that is not has no session to keep, and is told that nothing is left. |
| `/theme` | The button of the bar that changes the theme, in the frame of every page: by the browser, or by `shell.js` without leaving the page. | For every request, a visitor's too. See "The button of the bar" in [themes.md](themes.md). |
| `/live` | The button of the strip that pauses the pages and has them follow again, in the frame of every page of a user. | For every request. See "Pausing" in [live-updates.md](live-updates.md). |
| `/notifications/seen` | `shell.js`, when a user opens the notifications in the bar: the form that the frame holds for it, with the newest notification that the bar listed. | For a request that is signed in. One that is not has nothing to mark, and is answered with nothing. |
| `/_blazor` and what is under it | The connection of a page that follows what changes, which the framework makes. | None: see "The connection of a page". |

`RequestForgeryTests` posts to `/theme`, to `/live`, and to `/notifications/seen` without the token and with a wrong one, as a user and, for the first two, as a visitor: each answers with status 400, the theme of the account is as it was, the device is sent no cookie, and no notification is read. With the token of its page the same request is taken. `ThemeButtonTests`, `PauseButtonTests`, and `NotificationsSeenTests` hold what the three do, and `SignInPageTests` and `SessionNoticeTests` what signing out and staying signed in do.

### The connection of a page

A page of a user makes a connection to the application, under `/_blazor`, over which the application writes to it: see [live-updates.md](live-updates.md). It is the one thing of a page that is not a request and its answer. Every page of a user has parts that are written over it, in its frame: what the bar shows of the notifications, and the prices of the strip. A page that follows what changes has its own beside them. A page of a visitor makes none, and neither does a page of a device whose pages are paused: see "The strip" in [layout.md](layout.md).

| Rule | How |
|---|---|
| A connection is made only for what the application put into a page. | The framework seals the part that a page is to connect for into the page, with what the part is to show, and takes a connection for nothing else: not for a part that a script made up, and not with other values than the page was written with. |
| Another site cannot make one for a user. | The session cookie is `SameSite=Lax`, and a browser does not send it with a connection that another site opens. And a site that could not read a page of this application has no sealed part to connect for. |
| Nothing is changed over it. | No form is sent over the connection: every form of a page is posted to the server, with the token of the page, as before. What a part with a connection takes from its user is what to show, and nothing that is stored: the list of the markets is searched as its user types into its one field, which is the field of a form that the address answers where no connection is made. The buttons of the bell open and close what it lists, which the browser does by itself, and what marks the notifications as read is a form of the frame. |
| What is written over it for everyone holds nothing of a user. | The prices of the strip, the list of the markets, and the market of an agent's pair are public market data of Binance, which the market watch shares among every page that is open. What is of a user on such a part is read by its page, for each request, and handed to it: see [markets.md](markets.md). |
| What is written over it is the user's own. | It is asked for by owner, for the user that the connection was signed in as: see [ownership.md](ownership.md). |
| A connection does not outlive its session. | What writes over it asks whether the session still stands, and stops when it does not: see "The session of a connection" in [accounts.md](accounts.md). |
| An error of it is recorded as every other. | Under a reference, which the page says: see "Unhandled errors" in [logging.md](logging.md). |

`LivePageTests` holds which pages have such a part, and `PauseButtonTests` and `MarketsPageTests` that a page of a visitor and a page of a paused device make no connection. `LiveFeedTests` and `ConnectedSessionTests` hold what is written, and when it stops.

### Clickjacking

| Rule | How |
|---|---|
| No site may show the application in a frame, this one included. | `frame-ancestors 'none'` in the policy and `X-Frame-Options: DENY`, on every answer. The application shows none of its own pages in a frame. |

`BrowserDefenseTests` asks for each kind of answer, a page with a form among them, and finds each header once.

## Stored secrets

A secret that the application must be able to read again is stored encrypted (NFR-SEC-5). `StoredSecrets` in `Platform/Security` does it, for every component, with the master keys of the configuration file. The master key can be changed: several keys may be listed, one of them is active, and every stored value is moved to it (FR-KEY-7). A secret that only needs to be recognised, such as a password or the token of a session, is not encrypted but hashed: see [accounts.md](accounts.md).

| Rule | How |
|---|---|
| Authenticated encryption with a 256-bit key (FR-KEY-6). | AES-256-GCM. A value that was changed, in any bit, does not decrypt. |
| A nonce for every value (FR-KEY-6). | 12 random bytes, new each time. The same secret is stored differently every time it is stored. |
| A value names the master key that encrypted it (FR-KEY-6). | `EncryptedSecret` is the value and the id of the key. A component stores both: the id in a column of its own, beside the value. |
| New values use the active key, and earlier values still read (FR-KEY-7). | `Security:ActiveKeyId` names the key that encrypts. A value is decrypted with the key it names, so it reads for as long as `Security:MasterKeys` lists that key. Ids ignore case. |
| A value belongs to one thing. | Whoever encrypts says what the value is bound to, such as `two-factor:<user id>`, and must say the same to decrypt. A value that is copied to another row does not decrypt there. |
| Decrypted only for the call that needs it (FR-KEY-9). | `Decrypt` hands the secret to its caller, who uses it and clears it. Nothing keeps it. |
| Every stored value follows the active key (FR-KEY-7). | When the application starts, it encrypts every value that names another key again, with the active one. See "Changing the master key". |

A stored value is the nonce, the ciphertext, and the tag of 16 bytes, in that order.

What is encrypted this way is the key of two-factor authentication, in `users.two_factor_secret`, and the keys that users bring for the AI providers and for Binance, in `ai_credentials.encrypted_value` and `exchange_credentials.encrypted_value`. See "The key" in [accounts.md](accounts.md), and [credentials.md](credentials.md).

### Changing the master key

1. Add a key to `Security:MasterKeys` under a new id, name it in `Security:ActiveKeyId`, and **keep the earlier key listed**. `openssl rand -base64 32` prints a key.
2. Start the application. Before it serves a request, it encrypts every stored value again with the new key, and says so:

   ```
   Encrypted 212 stored secrets of users.two_factor_secret again, with the active master key key-2
   Every stored secret is encrypted with the active master key key-2
   No stored secret is encrypted with the master keys ["key-1"], so they can be taken out of the configuration file
   ```

3. Take the earlier key out of the file, now or at any later start. Keep it somewhere safe for as long as a backup of the database from its time may be restored: the values in that backup name it. The application keeps a backup for `Backup:KeepDays`, and a copy of one is kept for as long as the deployment keeps it: see [backups.md](backups.md).

The routine runs at every start, after the migrations and before anything is served or scheduled, because the active key changes only with a start. With nothing to do, it asks each declared column for the values of other keys, finds none, and writes nothing. It logs under the area `Ecnanib.Platform.Security.StoredSecretReencryptor`.

| Rule | How |
|---|---|
| A value is encrypted again inside `StoredSecrets`. | `Reencrypt` reads the value with the key it names, encrypts it with the active key under a new nonce, and clears the secret. It is handed to nobody (FR-KEY-9). The value stays bound to what it was bound to. |
| A row that changed meanwhile keeps what it holds. | A value is written only where the row still holds the value that was read. So a user who turns two-factor authentication off at that moment does not get the key back, and two instances that start together do not undo each other's work. |
| A value that cannot be read is left as it is. | It is not made to look like a value of the active key. The log has an `Error` for each column and key, with how many: values that name a key the file does not list, and values that do not decrypt with the key they name, because they were changed or because the file lists another key under that id. |
| It does not keep the application from starting. | Whatever goes wrong is logged as `Error`. What was not encrypted again is still read with the key it names, and is tried again at the next start. |

**Take a key out of the file only after the log has said that no stored secret is encrypted with it.** While values are left, the log says instead, as a `Warning`, how many are still encrypted with another key. A value whose key is gone cannot be read: a user whose two-factor key is one of them cannot sign in, and the request ends in an error. Listing the key again makes the value readable again.

Every instance reads the same file. One that still runs with the earlier file while another starts with the new key cannot read what the new one writes. Where two instances overlap during a deployment, first deploy the file with the new key listed and the earlier one still active, and mark the new one active with the following deployment.

A page that is open while the application restarts may hold a value of the earlier key: the key of a two-factor setup that is not confirmed yet travels in its form, for at most 30 minutes. Once the earlier key is gone, that page offers a new key.

### Adding a stored secret

1. Store two columns: the value, as bytes, and the id of its master key, as text, in a column of its own whose name ends in `_key_id`. Both are empty together, or both required.
2. Encrypt with `StoredSecrets.Encrypt`, and say what the value is bound to: a purpose and the id of the row or of its owner, such as `two-factor:<user id>`.
3. Declare the column in the component's `Add<Name>()`, so that the values follow the active key:

   ```csharp
   services.AddStoredSecret<User>(
       user => user.TwoFactorSecret,
       user => user.TwoFactorSecretKeyId,
       user => TwoFactorCodes.BoundTo(user.Id));
   ```

4. Decrypt where the secret is used, and clear it there: `CryptographicOperations.ZeroMemory`.

[`StoredSecretRules.cs`](../tests/Ecnanib.Tests/Security/StoredSecretRules.cs) holds the model to the third step. The rule cannot tell what a column holds, so it goes by the name: a column whose name ends in `_key_id` belongs to a declared secret, or is listed there with what it holds instead. `StoredSecretRuleTests` also pins which columns are declared, so that a new one shows in a review.

## The request pipeline

The order, in `Program.cs`:

1. What the browser is told to refuse: the headers of every answer. See "What every answer tells the browser".
2. The cookie policy.
3. Request correlation: the `RequestId` of every log event of the request. See [logging.md](logging.md).
4. Authentication: who is signed in, from the session cookie.
5. User correlation: the `UserId` of every log event of the request.
6. Error handling.
7. The redirect of plain HTTP.
8. Authorization: a page for signed-in users sends a visitor to sign in, and a page for operators refuses a user who is not one. See [ownership.md](ownership.md).
9. The check of the token against request forgery.
10. The endpoints.

Authentication is ahead of the error handling so that an error is logged with the user it happened to. It therefore must not fail a request itself. See "How a request is signed in" in [accounts.md](accounts.md).
