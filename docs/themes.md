# Themes

The user can choose Dark, Light, or System, and System is the default for new users and for visitors (FR-THM-1). System follows the color-scheme preference of the device and switches live when that preference changes (FR-THM-2). The choice is saved to the account of a user and applied on every device that they sign in on, and for a visitor it is saved on the device (FR-THM-3). The correct theme is applied before the first paint, with no flash of the other theme (FR-THM-4). Every screen and chart works in both themes, with a text contrast that meets WCAG 2.1 AA, and a profit and a loss are told apart by their sign (FR-THM-5).

The look of the pages is the one of the reference design: its stylesheet is the first part of `src/Ecnanib/wwwroot/app.css`, and its colours are the colours of both themes. The theme of an account is `Theme`, `IThemeChoice`, and the `theme` column of `users`, in `src/Ecnanib/Accounts`. What decides the theme of a page, and the cookie of a visitor, are `PageTheme` and `DeviceTheme` in `src/Ecnanib/WebUi/Themes`. The button of the bar that changes the theme is `ThemeButton.razor` in `src/Ecnanib/WebUi/Layout`, and what it posts to is `WebUiModule.ThemePath`. The two pages are `Appearance.razor` in `src/Ecnanib/WebUi/Pages/Account` and `DeviceAppearance.razor` in `src/Ecnanib/WebUi/Pages`, with their texts in `AppearancePages.cs`. What the colours are held to is listed in `ThemeRules.cs` in `tests/Ecnanib.Tests/Themes`, and the rules below are enforced by `ThemeStyleTests` and `ThemePageTests` there.

The frame that every page is written in is in [layout.md](layout.md), how a page is kept from carrying a script or a style of its own is in [security.md](security.md), and what is stored about a person is in [accounts.md](accounts.md). How much of the pages moves is in [motion.md](motion.md). The fonts of the reference design, and whose work they are, are in [dependencies.md](dependencies.md).

## The stylesheet of the reference

The reference design is one page with its own stylesheet. The pages have that stylesheet as it is, and add to it around it.

| Rule | Detail |
|---|---|
| **The first part of `app.css` is the stylesheet of the reference, line for line.** | A copy of it is kept with the tests, `tests/Ecnanib.Tests/Themes/Reference/terminal.css`: 569 lines, as they were taken from the reference. `ThemeStyleTests` finds them in `app.css` as one piece, in their order, with nothing between two of them, and names the first line that differs. |
| **One value is another: `--muted` on a light page.** | The reference has `#6B7790` for text that is set back, which reads with 3.94 to 1 on the page and 4.38 on a panel. The pages have `#606B82`, darkened just enough: 4.68 on the page, 5.21 on a panel, and 4.86 on a station of the desk (FR-THM-5). It is in the two rules of the reference that give a light page its colours, and the test holds that those two lines differ by this value and by nothing else. |
| **What the application adds stands before it and after it.** | Before it: the notice of the fonts and the six rules that declare them. After it, under "Beyond the reference": a class for each style that the reference wrote on one element, which a page may not carry (NFR-SEC-4), the frame, the forms and the pages that the reference has not, what rests while nobody sees it, and the times that the scripts read. |
| **What is added writes no colour of its own.** | Every colour of it is one of the themes, by its name: `var(--surface)`. A colour by its number, by its parts, or by a name such as `white` fails `ThemeStyleTests`: it would be the colour of one theme on the pages of both. |
| **What is added gives no colour of the themes another value.** | The colours have their values in the rules of the themes alone: see "How a page gets its theme". |

When the reference design changes, its stylesheet is taken again: into the copy with the tests, and into the first part of `app.css`, with `--muted` as above. A change to one of the two alone fails the test.

## How a page gets its theme

**No script has a part in it.** The server decides the theme of every page that it answers with, and writes it into the page. The stylesheet does the rest.

| Step | What happens |
|---|---|
| 1. The server decides. | `PageTheme.Of`: for a user who is signed in, the theme of their account. For a visitor, the theme that their device saved. Whoever has chosen nothing has System. |
| 2. The page says it, first of all. | `App.razor` writes `<html lang="en" data-theme="dark">` or `data-theme="light"`, with the language of the pages from `Screens.Language`, and no attribute for System. Ahead of the stylesheets it also writes `<meta name="color-scheme">` with `dark`, `light`, or `light dark`, which tells the browser what it may paint before a stylesheet is there. |
| 3. The stylesheet follows. | Three rules of the reference give the colours their values: see the table below. |

| Rule of `app.css` | Holds for | Gives |
|---|---|---|
| `:root` | Every page. | The light values. |
| `@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) }` | A page that does not say "light", on a device that is set to dark. | The dark values, and `color-scheme: dark` for what the browser paints itself. |
| `:root[data-theme="dark"]` | A page that says "dark", whatever the device is set to. | The same dark values, to the letter. |

| Rule | Detail |
|---|---|
| **The right theme is there before the first paint (FR-THM-4).** | It is in the first element of the page as the server sends it, and the stylesheets are named in the head, so a browser paints nothing before it has them. There is no moment at which a script would have to change the page, and so nothing to flash. |
| **System follows the device, live (FR-THM-2).** | A page that says nothing has the light values, and the dark ones on a device that is set to dark. When the setting of the device changes while a page is open, the browser paints the page anew by itself. |
| **The theme that a user chose wins over the device.** | A page that says "light" is not held by the rule for a dark device, and a page that says "dark" has a rule of its own, which is stronger than the one of every page. `ThemeStyleTests` holds the three rules by their selectors, and that the two dark ones give the same values. |
| **The device is asked in one place.** | `prefers-color-scheme` is in the stylesheets once. A second rule that asked the device would hold for a user who chose the other theme, and fails `ThemeStyleTests`. |
| **A page that is asked for without leaving it follows too.** | The framework changes what differs between two pages, the first element included. So a theme that was changed on another device is on this one with the next page, however it is opened. |
| **Every page has it.** | A page of a user, a page of a visitor, the page of an error, and the page that says that there is no page at an address: each is written by `App.razor`. |
| **The content security policy is as it was.** | No script and no style is written into a page for a theme: an attribute, and a `<meta>` element. `BrowserDefenseTests` opens every page as before. |

The reference has two rules more, `:root[data-app-theme="light"]` and `:root[data-app-theme="dark"]`, for an attribute that its own script writes when its user chooses a theme. They are in `app.css` because the reference is there as it is. They give the same values as the rules above, and no page and no script of the application writes that attribute, which `ThemeStyleTests` holds: here the server says the theme, as `data-theme`.

## Choosing a theme

### The button of the bar

Every page has it, for a visitor and for a user: a button that shows the theme of now, as a drawing, and says it in words to a screen reader. Pressing it goes round: as the device is set, light, dark, and again.

| Rule | Detail |
|---|---|
| **It is a form with one button.** | Posted to `/theme`, which is no page, with the token of its page, the theme that comes next, and the address of the page that it is on. So it works on a page whose scripts have not run. |
| **The theme is saved where the choice of its user is kept.** | To the account of a user, by `IThemeChoice.SetAsync`, and on the device of a visitor, by `DeviceTheme.Set` (FR-THM-3). |
| **The answer is the page that the button was pressed on.** | By a request that changes nothing, and that page is in the new theme. Only a page of this application is led to, whatever the form says: anything else leads to the start page. |
| **A form without the token of its page is refused, and one that names no theme saves nothing.** | The endpoint checks the token itself, for a visitor too: see "Request forgery" in [security.md](security.md). |
| **With the script of the frame, the theme is on the page at once.** | `shell.js` sends the form without leaving the page, writes `data-theme` and the `<meta>` as the server would, and has the new theme spread from the button, for as long as `--theme-spread` says: see [motion.md](motion.md). Where nothing is to move, and in a browser that cannot do it, the theme is there at once. The server answers such a request with nothing, and the next page is written in the theme as every page is. |

### The pages

There are two pages, one for each of the two places that a choice is saved in. Both offer System, Light, and Dark, side by side, each a button of one form, `ThemeChoices.razor` in `src/Ecnanib/WebUi/Themes`. The button of the theme that holds now is the pressed one, and says so to a screen reader (`aria-pressed`), and under the buttons the page says what that theme means.

| | A user | A visitor |
|---|---|---|
| Page | `/account/appearance`, the appearance among the preferences (FR-UI-2) | `/appearance` |
| Where the choice is saved | The `theme` column of the row of the account. | The cookie `__Host-ecnanib-theme`, on the device. |
| Where it holds | On every device that the user signs in on, from the next page on. | In that browser. |

| Rule | Detail |
|---|---|
| **A new user and a visitor have System (FR-THM-1).** | A new row of `users` says `System`, and so does every account that there was before the themes: the migration `AddTheme` gives them that. A device with no cookie is System. |
| **The form is posted to `/theme`, with the token of its page.** | As the button of the bar is, with the theme that the button names and the address of the page that it is on: see "The button of the bar" above, and "Request forgery" in [security.md](security.md). The answer leads back to the page, by a request that changes nothing, and that page is already in the theme that was chosen. With the script of the frame the theme is on the page at once, and the button of that theme is the pressed one. |
| **What System means is said for the device.** | The server knows which theme is chosen, and not what the device is set to. For System the page says what holds on every device, and the script of the frame shows in its place which of the two the device is set to now: the page writes a sentence for each case, and all but one is hidden. |
| **The form names no user.** | The choice is of whoever is signed in: `IThemeChoice.SetAsync` takes the user from the session (NFR-SEC-3). |
| **A form that names no theme saves nothing.** | The page comes back as it was. |
| **The choice asks for no proof of identity, and is in no event of the audit trail.** | It exposes no key and moves no money, as the choice of email for critical events. |
| **A user who opens `/appearance` is sent to `/account/appearance`.** | The pages of a user follow their account, so that is where their choice counts. A visitor who opens `/account/appearance` is sent to sign in, as on every page of the preferences. |
| **Nothing of the frame leads a visitor to `/appearance`.** | The button of the bar chooses the theme of the device on every page, and the page of a visitor is reached by its address: see "Not built yet" in [layout.md](layout.md). A user is led to the appearance by "Preferences" in the bar. |

## The account and the device

| Rule | Detail |
|---|---|
| **While a user is signed in, the theme of their account counts.** | Whatever the device has saved. |
| **Signed out, the device has its own choice again.** | Signing in and signing out neither set the cookie of the device nor take it back. So a shared device does not keep the theme of whoever was signed in last. |
| **A request is told the theme of its user as it is signed in.** | The session of a request is looked up on every request, and the theme of the account is read in that same query: no page asks the database again for it. It is a claim of the user of the request, `SessionAuthentication.ThemeClaimType`, which `SignedInUser.ThemeOf` reads. See "How a request is signed in" in [accounts.md](accounts.md). |
| **The theme is a preference, and personal data of an allowed kind (NFR-SEC-9).** | It is one of three names, and cannot say who someone is. It is in the export of the user's data, under `account`, and goes with the account when it is deleted. |

### The cookie of a visitor

| | |
|---|---|
| Name | `__Host-ecnanib-theme` |
| Value | `dark` or `light`. A device that looks as it is set has no cookie: choosing System takes it back. |
| Attributes | `Secure`, `HttpOnly`, `SameSite=Lax`, `Path=/`, and `Max-Age` of one year, which starts anew when a choice is saved. |
| Who reads it | The server alone, to write the theme into a page. So it is hidden from scripts, as every cookie is. |
| What it says | Nothing of who the visitor is, and nothing is stored about a visitor for it. |

A cookie that says anything but `dark` or `light` is no choice: the page is as the device is set, and what the cookie says is written into no page.

## Colours

**A colour is a name of the themes.** The reference names every colour once, in the rules that give a page its theme, with a light value and a dark one, and every other rule uses the name: `color: var(--ink)`. So a rule is written once for both themes.

| Names | What they are |
|---|---|
| `--page`, `--surface`, `--surface-2`, `--surface-3` | What something stands on: the page, a panel, a part inside a panel, and a control that is set into one. |
| `--ink`, `--ink-2`, `--muted` | Text: what is said, what explains it, and what is set back. |
| `--line`, `--line-2` | The lines between parts, and around a control. |
| `--accent`, `--accent-fill`, `--on-accent`, `--accent-soft` | A link and what shows where the keyboard is, the button that a form is sent by with the text on it, and the tint of what is marked. |
| `--good`, `--good-text`, `--good-soft`, and the same of `--warn` and `--bad`; `--serious` | What went well, what to look at, and what went wrong: each as a sign that is drawn, as text, and as the tint behind that text. |
| `--paper`, `--paper-ink`, `--stamp` | A ticket of the desk, what it says, and the stamp on it. |
| `--tip-bg`, `--tip-ink` | What a chart says of a point. |
| `--s1`, `--s2`, `--p-claude`, `--p-gemini`, `--p-gpt`, `--p-grok` | The two lines of a chart, and the colour that the pages give each provider for the mark of its models: see "Names and logos" in [legal.md](legal.md). |
| `--grid`, `--shadow-c`, `--scrim` | The grid of a chart, a shadow, and what dims the page under a dialog. |

| Rule | Detail |
|---|---|
| **Every colour has a light value and a dark one, and no other rule gives it a value.** | The same names in both themes, in the same order. `ThemeStyleTests` reads them from the stylesheet, and fails for a rule outside those of the themes that gives one of the names a value. |
| **Text reads on what it is written on, in both themes (FR-THM-5).** | With a contrast of 4.5 to 1 or more (WCAG 2.1, 1.4.3). `ThemeRules.Text` lists every colour that a rule writes text in with every colour that a rule writes it on, each with where a page has it, and `ThemeStyleTests` computes the contrast of each pair from the values of the stylesheet, for a light page and for a dark one: see "The text of the pages". |
| **What is drawn and tells something reads too.** | With 3 to 1 or more (1.4.11): the tick of a station whose role is done, and of a rule of the Risk Guard that passed, which is `--on-accent` on `--good` at 3.35 to 1, and the cross of one that failed. And the outline of what has the focus of the keyboard, which is `--accent`, on the page, on a panel, and on a part inside a panel: at 5.62 to 1 at the least on a light page, and 7.48 on a dark one. `AccessibilityStyleTests` holds the outline: see [accessibility.md](accessibility.md). |
| **The mark of a model reads on the colour of every provider.** | Its two letters are `--ink`, on the surface of a panel with 22 percent of the colour of the provider mixed in. `ThemeStyleTests` reads the share and the colours from the stylesheet, and computes each: 9.22 to 1 at the least. |
| **What shows only in part is listed.** | A rule with an `opacity` between none and all thins the text under it, which the pairs above do not see. `ThemeRules.InPart` lists each such rule, with the text that it thins, which is then held to 4.5 to 1 as it is thinned, or with why nothing holds it: see "What shows only in part". A rule that is not listed fails `ThemeStyleTests`. |
| **Nothing relies on a colour (FR-THM-5).** | A profit and a loss have a colour each, and are told apart by their sign or by an arrow all the same: see [dashboard.md](dashboard.md) and [agent-screen.md](agent-screen.md). A state, an outcome, and a mode are said as words, beside their colour. |
| **What must not change with the theme does not.** | The QR code of two-factor authentication is black on white whatever the theme is, so an authenticator app reads it. The dialog that rejoins the server is no exception: it looks as every dialog of the pages does, in the theme of its page, and the stylesheet beside its component says only which sentence and which button of it shows, and brings no colour of its own, which `ThemeStyleTests` holds. |

### The text of the pages

What `ThemeRules.Text` holds today, each pair with what it reads with on a light page and on a dark one:

| Text | Written on | Light | Dark |
|---|---|---|---|
| `--ink` | `--page`, `--surface`, `--surface-2`, `--surface-3`, `--accent-soft`, `--good-soft`, `--bad-soft` | 14.20 to 17.00 | 11.98 to 16.23 |
| `--ink-2` | `--page`, `--surface`, `--surface-2`, `--surface-3` | 6.39 to 7.64 | 7.74 to 10.20 |
| `--muted` | `--page`, `--surface`, `--surface-2`, `--paper` | 4.68 to 5.35 | 4.73 to 6.01 |
| `--accent` | `--page`, `--surface`, `--surface-2`, `--accent-soft` | 5.37 to 6.26 | 6.47 to 8.76 |
| `--good-text` | `--page`, `--surface`, `--surface-2`, `--good-soft`, `--accent-soft`, `--paper` | 6.30 to 7.54 | 5.93 to 8.03 |
| `--bad-text` | `--page`, `--surface`, `--surface-2`, `--bad-soft`, `--accent-soft`, `--paper` | 5.23 to 6.35 | 5.09 to 6.90 |
| `--warn-text` | `--warn-soft` | 6.05 | 7.41 |
| `--on-accent` | `--accent-fill`, `--bad` | 4.80 to 6.43 | 4.80 to 5.12 |
| `--paper-ink`, `--stamp` | `--paper` | 15.72, 7.79 | 12.76, 6.41 |
| `--tip-ink` | `--tip-bg` | 16.13 | 14.99 |

Three pairs of the reference's colours read with less than text needs, and no rule writes text of the one on the other today. `ThemeRules.NotHeld` writes them down, and nothing asserts them: `--muted` on `--surface-3`, at 4.36 to 1 on a light page, `--muted` on `--accent-soft`, at 4.47 and 4.44, and `--on-accent` on `--good`, at 3.35, which is enough for the tick that is drawn on it and not for text.

**The list is kept by hand,** as the stylesheet is read: nothing works out from a stylesheet which text ends up on which surface. A pair that a screen shows and that is not listed is found by the run that drives a browser, which measures what is on the screen: see "Testing".

### What shows only in part

| Rule of `app.css` | What it is | Held to |
|---|---|---|
| `.stamp` | The stamp on a ticket, at 92 percent. | 4.5 to 1 as it is thinned: 4.81 at the least, for a veto on a dark page. |
| `.tip .th` | The time at the head of what a chart says of a point, at 75 percent. | 4.5 to 1 as it is thinned: 7.10 at the least. |
| `.btn[disabled]`, `.seg button:disabled`, `.btn[aria-disabled="true"]` | A control that cannot be used, at 50 percent. | Nothing: WCAG 2.1 asks no contrast of a control that is inactive. |
| `.st.is-skip` | A station of the desk whose role was not asked in this cycle, at 62 percent. | Nothing, and it reads with less: see "Not built yet". |
| `.syncing .mrow` | The rows of the model catalog while it is being synced, at 50 percent. | Nothing, and it reads with less: see "Not built yet". |

### Adding a colour

1. Use a name of the themes: `var(--ink-2)`, `var(--surface-2)`. What the application adds to the reference writes no colour of its own.
2. Where a rule writes text of one name on another that `ThemeRules.Text` does not list, list the pair, with where a page has it. `ThemeStyleTests` then holds it to the contrast in both themes.
3. Where a rule shows something only in part, list it in `ThemeRules.InPart`, with the text that it thins.
4. A new name is a change to the reference design, and comes with it: see "The stylesheet of the reference".

## Browsers

The stylesheet of the reference keeps to what the current and the previous major versions of Chrome, Edge, Firefox, and Safari have (SRS 2.3). `prefers-color-scheme`, `color-scheme`, and `<meta name="color-scheme">` are older than that. The mark of a model mixes its background with `color-mix()`, which is in Chrome and Edge since version 111, in Firefox since 113, and in Safari since 16.2, all of 2023 or before: a browser from before it shows the mark on `--surface-2`, which the rule says first. The theme spreads from its button by a view transition, and a browser that has none changes the theme at once.

## Testing

| Test class | What it holds |
|---|---|
| `ThemeStyleTests` | That `app.css` holds the stylesheet of the reference line for line, but for `--muted` on a light page. The three rules that give a page its theme, that the two dark ones give the same values, and that the device is asked in one place. That every colour has a light value and a dark one, that no other rule gives one a value, and that nothing writes the attribute of the reference's two further rules. The contrast of every pair of `ThemeRules.Text` and of what is drawn, in both themes, of the mark of a model on the colour of every provider, and of text that a rule thins. That every rule which shows something only in part is listed. That what the application added writes no colour of its own. That the dialog that rejoins the server brings no colour of its own. That no stylesheet writes a word. |
| `ThemePageTests` | That a visitor and a new user have System, and an account from before the themes too. That a user chooses each theme and every page is written in it, ahead of its stylesheets and without a script. That the theme of an account holds on every device and is not saved on the device, is on the page of the account and in the export, and is not the choice of another user. That a visitor chooses on a page of their own, with the cookie and its attributes, and that System takes the cookie back. That a cookie which names no theme is no choice. That the account counts while its user is signed in and the device otherwise. That a form which names no theme, or has no token, saves nothing. That the bar of every page changes the theme, and what the address of the theme does for a user, for a visitor, and for a script. |
| `ThemeButtonTests` | The button of the bar and what it posts to: that it goes round the three themes, that the choice of a visitor is saved on the device, with the cookie and its attributes, and that of a user to their account and in no cookie, that every page is written in it from then on, that a form which names no theme saves nothing, that the answer leads back only to a page of this application, and that a script which sent the form is answered with nothing. |
| `AccessibilityStyleTests` | That what has the focus of the keyboard is outlined in `--accent`, and that the outline reads on what a control stands on in both themes. |
| `RequestForgeryTests` | That `/theme` refuses a form without the token of its page, for a visitor and for a user, and saves the theme with it. |
| `DataExportTests` | That the theme is in the export, under `account`. |
| `BrowserDefenseTests`, `LivePageTests` | That the pages carry no script and no style of their own, and which of them keep a connection: each finds the pages by their routes. |

No test of these drives a browser. `AccessibilityBrowserTests` does, when a run is told to: it opens every screen in a browser and has axe measure the contrast of what the screen shows, on a light page and on a dark one. See [accessibility.md](accessibility.md). By hand:

1. `docker compose up -d`, and run the application.
2. As a visitor, open `/` with the device set to light, and set the device to dark while the page is open: the page follows at once. The same on a page of a user who has System.
3. Press the button of the bar: the page is light, also with the device set to dark, and the theme spreads from the button. Press it again: dark. Reload a page with the network slowed down and the cache off: nothing of it is in the other theme at any moment. Press it a third time: the page is as the device is set, and the cookie is gone. Do the same with scripts switched off: the page comes back in each theme.
4. Register, sign in, and choose Dark. Sign in on another browser: the first page there is dark. Sign out: the page is as that device chose.
5. Walk the screens of [layout.md](layout.md) in both themes, at the width of a phone and of a desk: the text, the lines, the pills and the chips, the errors and warnings of a form, the desk with its tickets and stamps, the charts and what they say of a point, the QR code, and the dialog that rejoins the server.
6. Do the same in Chrome or Edge, in Firefox, and in Safari. The console of the browser shows no report of the content security policy.

## Not built yet

- **Text that reads on a station of the desk that was skipped.** The reference shows such a station at 62 percent: its name reads with 4.65 to 1 on a light page and 6.13 on a dark one, the model under it with 2.88 and 4.19, and what it says, in `--muted`, with 2.39 and 2.80. `ThemeRules.InPart` lists the rule as reported, and nothing holds it.
- **Text that reads in the model catalog while it is being synced.** The reference shows the rows at 50 percent for that time: the name of a model reads with 3.34 to 1 on a light page and 4.64 on a dark one, and what is written in `--ink-2` with 2.35 and 3.33. Listed as reported, likewise.
- **A line around a field that reads with 3 to 1 (WCAG 2.1, 1.4.11).** A field, a button, and a switch are bounded by `--line-2`, which reads with 1.61 to 1 on a panel of a light page and 1.73 on a dark one. No test holds the line of a control: the one that the frame had before the reference is gone with it.
- A check that finds, from the pages, which text ends up on which surface. `ThemeRules.Text` is kept by hand, and the run that drives a browser measures what a screen shows.
- Taking the theme that a visitor chose on their device into the account that they then register. A new account has System.
