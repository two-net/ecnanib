# Layout and screens

The UI is a responsive web application, usable at desktop and mobile widths (FR-UI-1). There is a route and navigation for each screen: landing, registration and sign-in, dashboard, markets, agent list, agent editor, agent detail, experience, model catalog, settings (profile, security, API keys, appearance, notifications), and operator status (FR-UI-2). The UI works in the current and previous major versions of Chrome, Edge, Firefox, and Safari (SRS 2.3).

This is the frame that every page is written in, and the map of the screens. The look is the one of the reference design, `demo.html` at the root of the repository: a bar at the top, a strip with the prices under it, and dense panels. What a screen shows is delivered by the feature that it belongs to, and is in the document of that feature.

The frame is `MainLayout.razor` in `src/Ecnanib/WebUi/Layout`, with `ScreenLink.razor`, `Brand.razor`, `ThemeButton.razor`, `StripPrices.razor`, `Notices.razor`, `MaintenanceNotice.razor`, and the drawings of `Icon.razor`. What each screen is called and where it is, is `Screens.cs` there, and the paths are in `WebUiModule`. What a page is made of is there too: `PageHead.razor` for the head of a page, `EntryLayout.razor` for a page on the way in, `DialogPage.razor` for a page that asks once more, and `Flash.cs` for what a form leaves for the next page. What the bar shows of the notifications is `LiveBell.razor` in `src/Ecnanib/WebUi/Live`, and the head of the preferences is `PreferencesHead.razor` in `src/Ecnanib/WebUi/Pages/Account`. The start page is `Home.razor` in `src/Ecnanib/WebUi/Pages`, with its texts in `HomePages.cs`. The look is in `src/Ecnanib/wwwroot/app.css`, and the two scripts of the frame are `shell.js` and `overlays.js` beside it. The rules below are enforced by `ScreenRuleTests`, `LayoutPageTests`, `FlashTests`, and `PauseButtonTests` in `tests/Ecnanib.Tests/Layout`, with the map in `ScreenRules.cs` there, by `ThemeButtonTests` in `tests/Ecnanib.Tests/Themes`, and by `AuditRulesTests` in `tests/Ecnanib.Tests/Accounts`.

How a page is kept from carrying a script or a style of its own is in [security.md](security.md), how a page follows what changes in [live-updates.md](live-updates.md), how a page gets its theme and what the stylesheet of the reference is held to in [themes.md](themes.md), what moves on a page in [motion.md](motion.md), and who is an operator in [ownership.md](ownership.md). What the frame and the pages do for a keyboard and for a screen reader, and how every screen is checked for it, is in [accessibility.md](accessibility.md).

## The screens

| Screen (FR-UI-2) | Page | For | What leads to it |
|---|---|---|---|
| Landing | `/` | Everyone | The name of the service in the bar, from every page. |
| Registration and sign-in | `/register`, `/sign-in` | Visitors | The bar of a visitor, and the start page. See [accounts.md](accounts.md). |
| Dashboard | `/dashboard` | Users | The bar, and the start page. See [dashboard.md](dashboard.md). |
| Markets | `/markets` | Users | The bar, the prices of the strip, and the start page. See [markets.md](markets.md). |
| Agent list | `/agents` | Users | The bar. See [agents.md](agents.md). |
| Agent editor | `/agents/new`, `/agents/<id>` | Users | The list of the agents: "New agent", and "Edit" in the row of each agent. A row of the markets leads to the form of a new agent too. |
| Agent detail | `/agents/<id>/state` | Users | The list of the agents, by the name of each agent, and the cards of the dashboard. See [agent-screen.md](agent-screen.md). |
| Experience | `/experience` | Users | The bar. See [experience.md](experience.md). |
| Model catalog | `/catalog` | Users | The bar, and the start page. See [catalog.md](catalog.md). |
| Settings: appearance | `/account/appearance` | Users | "Preferences" in the bar, and "Appearance" among the sections of the preferences. See [themes.md](themes.md), and [motion.md](motion.md) and [times.md](times.md) for how much of the pages moves and which time zone they write a time in, which are chosen there too. |
| Settings: API keys | `/account/keys` | Users | The sections of the preferences. See [credentials.md](credentials.md). |
| Settings: notifications | `/account/notifications` | Users | The sections of the preferences, as "Notifications": the categories of what the service tells a user on its pages, and the choice of email for critical events. See [notifications.md](notifications.md). |
| Settings: profile | `/account` | Users | The sections of the preferences, and "Profile" behind the button of the account in the bar. |
| Settings: security | `/account/two-factor` | Users | The sections of the preferences. |
| Operator status | `/operator` | Operators | The bar of an operator. See "Operators" in [ownership.md](ownership.md). |

| Rule | Detail |
|---|---|
| **The map is in one place, twice.** | `Screens.cs` is what the navigation is written from: the name of each link, its path, the paths that are a part of its screen, and the drawing that stands beside its name at the foot of a narrow screen. `ScreenRules.cs` is what the tests hold the application to: each screen of the specification with its route, whom it opens for, and the page and the link that lead to it. A screen that is moved shows in both. |
| **Every screen has a page that says whom it opens for.** | A page of a user carries `[Authorize]`, and the operator status screen the operator policy. A visitor who asks for either is sent to sign in, and from there back. |
| **Every screen is led to by a link that whoever it opens for is shown.** | And by none that anyone else is: a visitor is not shown the way to a page of a user, and a user who is not an operator is not shown the operator status screen. |
| **The settings of the specification are the preferences.** | The bar says "Preferences", and their sections are the five settings. The addresses are as they were, under `/account`, and an email leads to `/account/notifications`. No page was moved for the map. |
| **The profile is the page of the account,** | which says who is signed in, how the account stands, what is stored about them, the downloads of their data, their trades, and their decisions, and where the account is deleted. **The security is the page of two-factor authentication,** which is what there is of it. |
| **The frame leads to more than the specification names:** | the AI usage of a user, `/usage`, and their notifications, `/notifications`, both behind the button of the account, and the notifications behind the bell of the bar as well. |
| **One page more is for a visitor, and nothing leads to it:** | `/appearance`, where a visitor chooses the theme of their device among all three. The button of the bar chooses it on every page. A user who opens it is sent to the appearance among the preferences. See [themes.md](themes.md). |

## The frame

Every page is written in the same frame, for a visitor and for a user, also the page of an error and the page that says that there is no page.

| Part | What it is |
|---|---|
| The link past the bar | "Skip to the content", the first link of every page. It is out of sight until it has the focus. |
| The bar, `<header class="bar">` | The name of the service with its drawing, which leads to the start page, the navigation, and at its end the button of the theme, the notifications, and the button of the account: see "The bar". It stays at the top of the screen as the page scrolls. |
| The strip, `<div class="strip">` | For a user, the button that pauses the pages. For everyone, where the prices beside it are from and when they were read, and the prices of the Spot market: see "The strip". |
| The notice of the global halt, `<div class="banner" id="halt-banner">` | What every page says while the global halt is on (FR-OPS-3): that no agent opens a new position, and that open positions stay managed and protected. For an operator it has a link to the operator status screen, where the halt is switched. A page has none otherwise. |
| The banner of maintenance, `<section class="banner warn">` | What every page says of maintenance that is announced, from when to when, while any is announced and not over (NFR-REL-6). A page has none otherwise. See "Announced maintenance" in [reliability.md](reliability.md). |
| The content, `<main id="view">` | The page itself, which starts with its head and its one `<h1>`: see "The head of a page". |
| The foot, `<footer class="foot">` | The Terms of Service, the Privacy Policy, and the risk disclosure, for a visitor and for a user. Under them, what is at stake in one sentence (NFR-LEG-1), `Screens.RiskInShort`. Last, the sentence that says whose service this is: that it is independent of Binance and of the AI providers, whose names only say which services it works with (NFR-LEG-4). It is `Screens.Independence`, a sentence with no link. See "Names and logos" in [legal.md](legal.md). |
| The navigation at the foot of a narrow screen, `<nav class="bnav">` | For a user: the first four screens of the bar, and "More". See "Narrow and wide". |
| What pops up | For a user: the further pages behind "More", what the account leads to, and the notifications. Each is a part of the page that the browser opens over it and puts away: see "What opens over a page". |
| Where a notice shows, and where a dialog opens | `<div class="toasts" id="toasts">` and `<div id="modal-root">`, which are empty as the page is written. See "What opens over a page". |

| Rule | Detail |
|---|---|
| **It is rendered on the server for each request.** | A page works on a browser whose scripts have not run: its forms are sent and answered, its links lead where they say, and what pops up is opened and closed by the browser itself. |
| **Three parts of it follow what changes, over the one connection of the page** (FR-NTF-2). | What the bar shows of the notifications, the prices of the strip, and the notices that pop up at the foot. They are the same parts on every page, so they stay as the browser goes from one page to the next, and none of them asks its page for anything: a page with a field loses nothing that was typed into it. A visitor has no connection. See [live-updates.md](live-updates.md). |
| **What the frame reads fails no page.** | With each request the frame reads whether the global halt is on, how many agents its user has, and what maintenance is announced. The frame is on the page of an error as well: what cannot be read is a warning in the log, and the frame is written without it. |
| **Four forms are on every page of a user, and one on a page of a visitor.** | The button of the theme, which a visitor has too, the button that pauses the pages, the button that signs out, and a form that is not shown, by which the script of the frame marks the notifications as read. Each is posted to an endpoint of its own with the token of the page, so each works on every page: see [security.md](security.md). A page that offers no way to change anything has these and no other. |
| **The link past the bar names its page.** | The pages share one base address, so a link to a part of a page says the address of the page too, with what follows its question mark. The browser follows it by itself, and not the framework: what a keyboard reaches next is then in the content. The content takes the focus for that, and is no stop of the keyboard otherwise. |
| **A page that opens takes the focus at its heading,** | by `FocusOnNavigate` in `Routes.razor`, for a page that is opened by a link and for one that is loaded anew. So the next stop of a keyboard is in the content, and every page has an `<h1>`, also the page that says there is none at an address. The link past the bar is for whoever goes back to the top of a page, or reads it from the top. A heading that stands in a part which is given a connection keeps the focus when that part is written anew: `shell.js` hands it on. See "When a page opens" in [accessibility.md](accessibility.md). |
| **A page that answers a form takes the focus at what it answers with.** | What a form is told takes the focus in place of the heading, so a screen reader says first what became of what was sent: `Screens.FocusOnLoad` is the selector that says which. A form that names a field as wrong and says nothing else gives the focus to that field. See "After a form" in [accessibility.md](accessibility.md). |
| **What the frame says while nothing shows is said to a screen reader.** | A line that is not shown, after the content, says that a page is on its way while the placeholder shows: see [motion.md](motion.md). What the page says of an error that nothing handled is an alert, and what puts it away is a button. |
| **Its texts are in one place.** | `Screens` (NFR-USA-4): the names of the links and of the buttons, of the navigations and of what pops up as a screen reader says them, what the strip says, the sentences of the foot, what a page says of an error that nothing handled, and the language of the pages, which `App.razor` writes as `lang`. The dialog that rejoins the server has its texts in `ConnectionPages`, the notice before a session ends in `SessionPages`, and the banner of maintenance in `MaintenanceTexts`. No page holds a word of its own: see [texts.md](texts.md). |
| **A page carries no style of its own.** | The look of the frame is in `app.css`, with the look of every page. Where the reference design wrote a style on one element, the stylesheet has a class for it, and where a width follows a figure, the page says the figure and the script of the frame sets the width (NFR-SEC-4). |
| **The banner of maintenance asks for itself.** | `MaintenanceNotice` reads what is announced with each request. It is a part of the page with a name of its own, "Maintenance", above the content, with the drawing of a warning beside one sentence, no link, and no form. The page that says that there is no page is written without it: see "Not built yet" in [reliability.md](reliability.md). |

## The bar

| Rule | Detail |
|---|---|
| **A visitor is shown the button of the theme and two ways in:** | "Sign in", and "Register" while registration is open. The bar of a visitor has no navigation and nothing that pops up. |
| **A user is shown their screens,** in this order: | Dashboard, Markets, Agents, Experience, Model catalog, and Preferences: `Screens.Bar`. The link to the agents says how many its user has. |
| **An operator is shown the operator status screen** as the last of them, "Operator". | The bar asks the policy that the screen itself requires, with `AuthorizeView`: the link is shown to whom the screen opens for, and the Web UI does not ask who is an operator in a way of its own. See "Operators" in [ownership.md](ownership.md). |
| **The link to the screen that is open says so.** | `aria-current="page"` on the link to the very page that is open, and `aria-current="true"` on the link to a screen that the page is a part of: "Agents" on every page of an agent, "Experience" on the lessons, "Preferences" on every page under `/account`. A screen reader says it, and in the bar the link has a line under it in the colour of the accent and darker text: it is told by more than a colour. `Screens.CurrentOf` says which, from the address of the page. The link of the foot to a legal document that is open says so to a screen reader in the same way. |
| **The name of the service says where it leads.** | "Ecnanib, welcome page" to a screen reader, which begins with the name as the bar writes it. The drawing beside the name is the service's own, a ticket with four dots, and is hidden from a screen reader: see "Names and logos" in [legal.md](legal.md). |
| **The button of the theme goes round the three themes.** | As the device is set, light, dark, and again. It shows the theme of now as a drawing, and its name says it in words: "Theme: system. Change theme". It is a form with one button, posted to `/theme`: see "The button of the bar" in [themes.md](themes.md). |
| **The bell opens the notifications.** | See "The notifications of the bar". |
| **The button of the account opens what the account leads to.** | "Your account": who is signed in, by their email address, and under it the profile, the AI usage, the notifications, and the button that signs out. It is a part that pops up, with the name "Your account". |
| **The button that signs out is a form of its own.** | It is posted to `/sign-out` with the token of the page, so it works on every page: see [accounts.md](accounts.md). The notice before a session ends sends the same form, by its id, so a page has no second one. |
| **A button that shows a drawing alone has a name.** | The theme, the bell, the account, and the button that pauses the pages each say what they do in `aria-label`, and their drawing is hidden from a screen reader (NFR-USA-1). |

## The strip

| Rule | Detail |
|---|---|
| **For a user it starts with the button that pauses the pages** (NFR-USA-1). | "Pause live updates", and on pages that are paused "Resume live updates", in a group with the name "Live updates". It is a form with one button, posted to `/live`, which is no page, with the token of its page and the address of the page that it is on. The answer is that page, by a request that changes nothing. So it works on a page whose scripts have not run. |
| **The choice is of the device, and of every page on it.** | The cookie `__Host-ecnanib-live`, which the server alone reads: `DeviceLive`. A device whose pages follow has none. A page that is opened afterwards is paused too, and signing in or out neither sets the cookie nor takes it back. See "Pausing" in [live-updates.md](live-updates.md). |
| **The answer leads back only to a page of this application.** | Whatever the form says: anything else leads to the start page. A form that says neither "paused" nor "following" changes nothing, and one without the token of its page is refused. |
| **A visitor has no such button.** | A page of a visitor makes no connection, so there is nothing to pause. |
| **Beside it the strip says where its prices are from, and when they were read.** | "Prices are from Binance’s public market data, as of 10:20:07 UTC+1.", in the time zone of the page, with how far that is from UTC (NFR-USA-3). Where no price is known it says so, where nothing has come from Binance for a while it says since when, and on pages that are paused it says since when the pages are as they are. On a screen of 1180 pixels or less the sentence is not shown: see "Not built yet". |
| **Then the prices.** | Each pair of the Spot market that an agent can trade, with what it last traded at and how far it moved in 24 hours, each leading to the markets. As many whole pairs as fit are shown, and the others are out of sight. They are reference prices, of the Live environment of Binance: see [markets.md](markets.md). |
| **The prices follow the market watch for a user.** | Over the connection of the page, unless the pages of the device are paused: `StripPrices` says when the part is given a connection, and `TickerPrices` what it shows. For a visitor they are as they were when the page was written. |

## The notifications of the bar

The bell is `LiveBell`, which the frame writes through `LiveUpdates` as a part with a name of its own, so it is the same part on every page.

| Rule | Detail |
|---|---|
| **The button says how many notifications are not read.** | As a mark on the bell, the number, and `9+` for more than nine, and in its name: "Notifications, 3 new" (FR-NTF-1). The name says the number as the mark shows it, so "Notifications, more than 9 new" above nine: the name of a control holds what the control shows (WCAG 2.1, 2.5.3). |
| **It opens the newest of them, read and not read.** | 14 at the most (`NotificationGlance.Shown`), newest first: each with a drawing that says how it is to be taken, what it is about in a few words with the agent that it is about, what the notification says, and the time of day that it was raised at. One about an agent that its user still has is a link to the screen of that agent. Under them is the link to all of them, `/notifications`. |
| **It is written again as a notification is raised or read** (FR-NTF-2). | Over the connection of the page, so the number is of now without a manual refresh. On pages that are paused it is as it was written. |
| **Opening it marks what it lists as read.** | When its user opens the list while something is not read, the script of the frame sends the form that the frame holds for it, to `/notifications/seen`, with the newest notification that was listed: `INotifications.MarkAllReadAsync` marks those that were raised no later. One that was raised since is not marked by a user who has not seen it. The answer says nothing: the bell is written again by itself. On a browser whose scripts have not run, a notification is marked as read on the page of the notifications. |
| **What is raised while a page is open pops up once.** | As a notice at the foot of the page: see "What opens over a page". What was raised before the page was opened is not said again. |
| **A category that its user turned off is not announced.** | Its notifications are stored as read: see "Muting a category" in [notifications.md](notifications.md). |

## The head of a page

Every page starts with `PageHead`, as the reference design has it.

| Rule | Detail |
|---|---|
| **It holds the one first heading of the page.** | The `<h1>`, which takes the focus when the page opens. A page whose heading stands in a row with something else, as the name of an agent stands with its badge and its state, writes that row itself. |
| **Above the heading a page of a part of a screen says where it is.** | The links that lead back from it: "Agents" above the name of an agent, "Operator" above a page of an operator. |
| **Under the heading it says what the page is for,** | in a sentence. |
| **Beside them is what its user does with the page as a whole.** | Links and buttons, as "New agent" on the list of the agents, and the choice of a mode on the dashboard. |
| **The sections of the preferences share one head.** | `PreferencesHead`: the heading "Preferences", what they are in a sentence, and the sections side by side, each a link to its page, in the order of `Screens.OfSettings`: Appearance, API keys, Notifications, Profile, and Security. The section that is open is marked, also to a screen reader, and so is the section of a page under it, as "API keys" on the page that stores a key. The title of the page in the browser tells the sections apart: each says its own. |
| **A page on the way in stands in the middle of the page.** | To register, to sign in, to choose a new password, and what a visitor is told after each, as that an email was sent or that the account was deleted. Such a page is its heading over one panel, and the two are one column of 480 pixels in the middle, with the foot of the page centred under them. The page says that it is written in `EntryLayout`, which is the frame with one part around the content. At 760 pixels and below the column is as wide as the page and the foot is where every page has it. |
| **A choice that leads to another view of its page is a link.** | The mode of the dashboard, the market of the list of the markets, a tab of the screen of an agent, and a section of the preferences: each has an address, and the one that is open says so with `aria-current`. |

## What opens over a page

| Rule | Detail |
|---|---|
| **A part that pops up is the browser's own.** | The notifications, what the account leads to, and the further pages of a narrow screen are elements with `popover`, each opened by a button that names it with `popovertarget`. The browser opens and closes them, also by keyboard, and puts them away with Escape and with a click beside them: no script has a part in it. Each has a name for a screen reader. A page that the browser goes to has them closed. A page that asked for itself again is the same page, and what its user opened over it stays open: the notifications stay while the page follows that they were read (FR-NTF-1, FR-NTF-2). `shell.js` tells the two apart by the address. |
| **Whatever asks once more is a page of its own, written as a dialog.** | To delete an agent, a key, a lesson or all lessons of an agent, or the account, to stop an agent, to close a position, to start, pause, or resume an agent in Live, to switch an agent to Live or back to Demo, to store a key, to turn off two-factor authentication, to prove again who one is, and to switch the global halt (FR-UI-3). `DialogPage` writes it: a heading, what is asked in a part of class `modal-b`, and the buttons that answer in a part of class `modal-f`. It has its own address and its own form, which one handler answers, on the server. |
| **Opened by its address, it stands in the middle of the page.** | That is how a browser whose scripts have not run reaches it, and a link that is opened in a new tab. |
| **Opened from a link that is marked for it, it opens over the page that the link is on.** | A link with `data-modal`. `overlays.js` asks for the page, takes the part of it that is the dialog (`data-dialog`), and shows it in a `<dialog>` of the browser, in `#modal-root`. So the keyboard stays inside it, Escape puts it away, and the focus goes back to where it was (NFR-USA-1). The heading of the page becomes an `<h2>` there: a page has one first heading. A click beside the dialog puts it away too. |
| **Its form is sent as the browser would send it.** | To the address of its page, with its token. An answer that is another dialog takes its place: the same one with what was wrong, which shakes once, or the next step, such as the page that asks for the password again (FR-ACC-4). Any other answer is a page, and the browser goes to it. While a form is on its way, the buttons of the dialog say that they cannot be used. |
| **What leads back without doing anything is a link.** | "Cancel", marked `data-close`, which leads to the page that the question belongs to: the list of the agents, the keys, the screen of the agent. In a dialog it puts the dialog away, and the page under it is there already. |
| **A switch can ask once more as well.** | The switch of the global halt on the operator status screen is in no form and has no name: a change of it is put back as the page wrote it, and the page of the halt opens as a dialog. Without scripts a link beside it leads there. |
| **A request for a part of a page says so.** | With the header `X-Ecnanib-Part`. The endpoints of the frame answer such a request with nothing, and a page that is asked for so leaves the notice of a form for the page that the browser is shown. |
| **What a form leaves for the next page is a notice.** | `Flash.Say(request, tone, title, body)` before the redirect, with words of a text class: "Swing is running", and under it "The team reviews at each candle close." It travels in the cookie `__Host-ecnanib-said`, for a minute at the most, hidden from scripts and sent with requests of this site alone. The page that follows takes it back as it writes it, so it is said once. A cookie that the application did not write says nothing. |
| **A notice pops up at the foot of the page, and goes by itself.** | `Notices` writes what a form left where nobody sees it, and the bell does so for what was raised, three of them at the most. `overlays.js` shows each once, three at a time at the most, for as long as the stylesheet says. The part that they show in is `role="status"`: a screen reader reads each out when it is done with what it was reading. |
| **A notice is for a form that leads to another page.** | A page whose form is answered in place says what was done in the form itself, as `<p class="form-done" role="status">`: see "After a form" in [accessibility.md](accessibility.md). Nothing pops up on a page whose scripts have not run. |
| **A notice says how it is to be taken.** | `Tone`: something to know, something that went well, something to look at, or something that went wrong, each with a drawing and a colour beside the words that say it themselves (FR-THM-5). `Tones.Of` says it for each kind of notification. |

## How a figure is written

`Amounts` in `src/Ecnanib/WebUi/Pages` writes the figures of the terminal, so that every screen writes them the same way: see "How an amount is written" in [dashboard.md](dashboard.md).

| Rule | Detail |
|---|---|
| **Digits are grouped in threes, and a figure has a fixed number of places.** | `1,234.50`. So a column of figures lines up. A price or a quantity that stands alone has the places that it has, and no more: `Amounts.Natural`. |
| **An amount in an asset that is a dollar each has the dollar sign.** | `$1,234.50`, and `0.513 ETH` in any other asset. |
| **A profit and a loss are told apart by their sign and by an arrow, as well as by their colour** (FR-THM-5). | `+$6.50`, `−$263.96`, `▲ +1.24%`, `▼ −5.3%`. The minus is the sign of arithmetic, which is as wide as a plus. |
| **A large figure is cut short.** | `9.64B`, `129.6M`, `37.8K`, as a volume is said. |
| **A figure that a script reads is written plain.** | `Amounts.Plain`: with a point, no grouping, and no zeros after its last place, for a chart, for a width, and for what tells a figure that changed from one that did not. |
| **Signs and digits are no words.** | What a figure is, the page says beside it, from a text class (NFR-USA-4). |

A small line that shows where a figure has been going is `Sparkline`, drawn by the server and named in words. The mark of a model, `ProviderChip`, is two letters of its provider in the colour that the pages give it, and says its model by name. The state of an agent is `StatePill` and the badge of its mode `ModeBadge`, each a word beside its colour.

## Narrow and wide

The frame moves its navigation at one width, 1024 pixels. Below it a screen is narrow, as of a phone or of a tablet that stands upright. From it on a screen is wide.

| Rule | Detail |
|---|---|
| **On a wide screen the navigation is in the bar.** | Beside the name of the service, with the buttons of the bar at its end. |
| **On a narrow screen it is at the foot of the screen.** | The bar keeps the name and its buttons. A navigation that stays at the bottom of the screen has the first four screens of the bar, Dashboard, Markets, Agents, and Experience, each with its drawing over its name, and "More" (`Screens.AtTheFoot`). It has a name of its own, "Main, at the foot of the screen": no two navigations of a page share one. |
| **"More" opens the pages that it has no room for.** | The model catalog, the preferences, the operator status screen for an operator, and the start page, each with its drawing. It is a part that pops up, which the browser opens and closes: it needs no script. |
| **The screen that is open is marked at the foot too.** | With `aria-current`, as in the bar, and in the colour of the accent. |
| **The page leaves room for it.** | The content ends above the navigation, the notices show above it, and what pops up from it opens above it. The sides and the foot keep clear of what a phone cuts off its screen: `env(safe-area-inset-…)`, with `viewport-fit=cover`. |
| **At 760 pixels and below the strip scrolls away with the page.** | On a wider screen it stays under the bar. The four figures of a page stand two by two, a form has one column, and a table has less room around its cells. |
| **Two panels that stand side by side on a wide screen stand one under another on a narrow one.** | And cards stand side by side as far as they fit. |
| **A table that is wider than its panel scrolls sideways by itself,** | also by keyboard, so the page itself never does. A part that scrolls so has a name and is a stop of the keyboard: see [accessibility.md](accessibility.md). |
| **The page is as wide as the device, and no wider than 1680 pixels.** | `<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">` in `App.razor`. Nothing keeps a browser from enlarging the page. A sentence that explains is no wider than reads well, between 60 and 96 characters. |
| **The page is dark, light, or as the device is set.** | Its first element says which: see [themes.md](themes.md). |
| **The typefaces are files of this site.** | Barlow and Barlow Semi Condensed for the text and the headings, and JetBrains Mono for figures that line up, with the typefaces of the device behind each: see [dependencies.md](dependencies.md). A control is in the typeface and at the size of the text around it. |

## Browsers

The UI works in the current and previous major versions of Chrome, Edge, Firefox, and Safari. A page works without its scripts, and the stylesheet of the reference keeps to what those versions have.

| What the frame uses | Detail |
|---|---|
| `popover`, with `popovertarget` | The notifications, what the account leads to, and the further pages of a narrow screen. Chrome and Edge have it since version 114, Safari since 17, and Firefox since 125. |
| `<dialog>` | A dialog over a page, the notice before a session ends, and the dialog that rejoins the server. |
| Flexible boxes with `gap`, and grids | The bar, the strip, the navigations, the panels, and the foot. |
| Custom properties | Every colour, by its name: see "Colours" in [themes.md](themes.md). |
| `position: sticky` | The bar and the strip. |
| `env(safe-area-inset-…)`, `min()`, and `max()` | The sides of the frame on a phone. |
| `color-mix()` | The background of the mark of a model, and of a stamp, each after a colour that an older browser keeps: see "Browsers" in [themes.md](themes.md). |
| A container query | The desk of an agent's team, which is laid out by the room that it has: see [agent-screen.md](agent-screen.md). |
| A view transition | The theme that spreads from its button, by `shell.js`. A browser that has none changes the theme at once. |
| `:has()`, in a selector that the browser is handed | `Screens.FocusOnLoad`. The stylesheet has none. |

It uses no nesting.

## The start page

`/` is the landing page of a visitor, and the page that a user arrives at after signing in.

| Rule | Detail |
|---|---|
| **It says what the service is.** | A heading, "Four AI models. One trading desk.", and under it who decides and what holds the decisions: a team of two analysts, a strategist, and a risk manager, each filled by a model that its user picks, and fixed rules that size every order. The AI providers and the exchange are named only to say which they are (NFR-LEG-4): see "Names and logos" in [legal.md](legal.md). |
| **A visitor is led to register and to sign in.** | "Create an account" and "Sign in". While registration is closed, the page says so, and does not lead to it. |
| **A user is led to their dashboard, and to an agent.** | "Open the dashboard", and "Follow this agent", which leads to the screen of the first of their agents by name. A user who has none is led to create one. |
| **It presents the team at its desk** (FR-ANI-7). | The desk of the reference design, as the screen of an agent has it: six stations joined by a wire, the four roles, the Risk Guard, and the exchange. For a visitor, and for a user who has no agent, it is "The team of a new agent", as an illustration: each role with the provider that the configuration file gives it on a new agent (FR-TEAM-2, FR-TEAM-3), by the name that the catalog has for the provider, and each station with what it is there for. A provider is named as text, with the mark of the pages, which is no logo of anyone. See "The start page" in [motion.md](motion.md). |
| **A user who has an agent is shown that agent at work.** | The desk of an agent of theirs that runs, where they have one, and otherwise of their first, under the heading "Swing is at work": a cycle as it goes, and at rest the last cycle that was recorded, also a test cycle. It is the part that the screen of the agent has, written through `LiveUpdates`, and follows over the connection of the page unless the pages of the device are paused. See [agent-screen.md](agent-screen.md). |
| **Under the desk it says in words how a cycle goes.** | From the close of a candle to the order at the exchange, so nothing relies on what moves (FR-THM-5). |
| **It has four ways on.** | To the screen of an agent, or to the agents for whoever has none, to the markets, to the experience, and to the model catalog, each with what is there. A visitor who follows one is sent to sign in. |
| **It says what is at stake.** | That Demo uses no real funds and that Live can lose money, with a link to the risk disclosure. |
| **It has no form, and stores nothing.** | Its texts are in `HomePages`. For a visitor it reads the names of the providers and whether registration is open, and nothing of anyone. For a user it reads their agents, and the last cycle of the one that it shows, by owner (NFR-SEC-3). |

**An address that has no page** is answered with "Page not found", with the frame around it, so there is a way on. A page that is not for the user who asked for it, such as the operator status screen, is answered with the same page and the status 403. The address of the browser stays the one that was asked for, and the link past the bar names that one.

## The operator status screen and its parts

Every screen of the specification is built. The operator status screen, `/operator`, shows how the service stands (FR-OPS-2, NFR-REL-4). First whether the global halt is on, with its switch (FR-OPS-3). Then the readings that matter first, each as a tile: the health of the scheduler, the cycles that run, the use of the request limits of Binance, the drift of the clock, and the share of the calls of the roles that failed. Then each reading in full, under a heading of its own and as a table: the last catalog sync of each provider, the sizes of the tables, the availability and the response times of the screens, each held against a target (NFR-REL-1, NFR-PRF-1), the jobs of the scheduler, the queue of the cycles, where the calls to the AI providers are paused, the request limits and the clocks of Binance, where Binance is out, and the rates of errors. It says of when it is, and reads itself again every 15 seconds while it is open, unless the pages of the device are paused: how the service stands is of no row that says its change, so the page asks for itself again by the clock, and says each time of when it is. See "The operator status screen" in [ownership.md](ownership.md).

**What an operator does is a part of that screen, on a page of its own,** which the screen leads to, and which leads back. None of them is a screen of the specification, as the page that deletes an account is none: the bar marks "Operator" on each, as a part of that screen. Each is for operators alone, and is an operator function: see "Operators" in [ownership.md](ownership.md).

| Page | What an operator does there | What leads to it |
|---|---|---|
| `/operator/global-halt` | Switches the global halt on or off (FR-OPS-3). It is a page that asks once more, written as a dialog, and leads back to the screen with a notice of what was switched. | The switch of the screen, and a link beside it on a browser whose scripts have not run. |
| `/operator/accounts`, and `/operator/accounts/<id>` | Finds the account of a user by its email address, and disables or enables it (FR-OPS-4). | "Disable or enable an account", beside the heading of the screen. |
| `/operator/catalog-sync` | Has the model catalog synced, outside its schedule, and waits for what came of it (FR-OPS-4). | "Sync the model catalog", beside the heading. |
| `/operator/maintenance` | Announces maintenance, cancels it before it starts, and ends it while it is under way (NFR-REL-6). | "Maintenance", beside the heading. |

**One operator function is on a screen of every user.** The model catalog, `/catalog`, has a button beside its heading that an operator is shown and nobody else, "Sync now": a form of that page, which has the catalog synced without waiting for it, and says what came of the request in a notice. The page asks the operator policy for the button, and what starts the sync asks again whether the user of its request is an operator, and records that it was asked for. See "Syncing the catalog on demand" in [ownership.md](ownership.md).

**The operator status screen is no operator function.** It requires the operator policy, as an operator function does, and does nothing that the audit trail could record or that the Risk Guard would have to be told. It has no form of its own: its switch of the halt sends nothing, and the page that it opens switches and records. `AuditRules.OperatorScreensThatOnlyShow` lists the screen with why, and `AuditRulesTests` holds it to that. Anything else that requires the policy counts as an operator function as before. See "Operators" in [ownership.md](ownership.md).

**A table of the screen that is wider than its panel scrolls sideways by itself,** as every table of the pages does, and the page around it does not: `.tblw` around `.tbl` in `app.css`. The table of the sizes scrolls down by itself as well, under headings that stay.

## Testing

| Test class | What it holds |
|---|---|
| `ScreenRuleTests` | The map: that its screens are the ones of the specification, that each has a page at its route which says whom it opens for, that each is led to from the page and by the link that the map says, and opens there, and that nobody is led to a screen that does not open for them. |
| `LayoutPageTests` | The frame as a page is sent: the link past the bar and the page that it names, the bar with its navigation and which link it marks on each screen, what a visitor is shown, the start page with registration open and closed, the foot, the sections of the preferences and the pages that have them, the navigation of a narrow screen with what "More" holds, the operator status screen for an operator, a user, and a visitor, and the page of an address that has none. |
| `PauseButtonTests` | The button of the strip and what it posts to: that it pauses the pages of the device and has them follow again, that the choice is of the device and not of the account, that the answer leads back only to a page of this application, that a form which says neither changes nothing, that a script which sent the form is answered with nothing, that a cookie which says anything else pauses nothing, and that a visitor has no button and no connection. |
| `ThemeButtonTests` | The button of the theme and what it posts to: see "Testing" in [themes.md](themes.md). |
| `FlashTests` | What a form leaves for the next page: that the page which follows says it, and no page after that, how a notice is to be taken, the cookie and its attributes, that a page which is asked for to show a part of it leaves the notice, that what it says is written as text, and that a cookie which the application did not write says nothing and is taken back. |
| `StartPageDeskTests` | The desk of the start page: the team of a new agent with the providers of the configuration file, by their names as the catalog has them, the mark of the pages and no logo, that the page carries no style, no script, and nothing to click for it, and what a user is shown. |
| `MarketsPageTests` | The prices of the strip: for a visitor without a connection, for a user on every page, paused, and with nothing known. See [markets.md](markets.md). |
| `AuditRulesTests` | That a screen of an operator that only shows is listed, requires the policy, and has no form of its own, and that an operator function beside it is still seen. |
| `ScriptRuleTests` | That every page names `shell.js` and `overlays.js`, and what every script is held to: see "The scripts and the stylesheets" in [texts.md](texts.md). |
| `BrowserDefenseTests`, `RequestForgeryTests`, `LivePageTests` | That the pages carry no script and no style of their own, check the token of a form, and which of them keep a connection: each finds the pages by their routes. |

No test of these drives a browser, and none runs a script. `AccessibilityBrowserTests` does, when a run is told to: it opens every screen in a browser, walks it with the keyboard, and looks for a page that scrolls sideways at the width of a phone. See [accessibility.md](accessibility.md). By hand:

1. `docker compose up -d`, and run the application.
2. Open `/` at the width of a phone and at the width of a desk, on a light and on a dark screen: the bar of a visitor with the button of the theme, the strip with its prices, the start page with the desk of a new agent, and the foot. The page does not scroll sideways at either width.
3. Register, sign in, and open each screen of the map at both widths. On the phone the navigation is at the foot of the screen, and "More" opens and closes the further pages, by a pointer and by the keyboard. The link of the open screen is marked.
4. Open the bell and the button of the account, by a pointer and by the keyboard: each opens, Escape puts it away, and so does a click beside it. With a notification that is not read, opening the bell takes its number away.
5. On the list of the agents, follow "Delete" of an agent: the question opens over the list, the keyboard stays inside it, and Escape puts it away with the focus back on the link. Open the same link in a new tab: the question is a page of its own. Do it with scripts switched off: the browser goes to that page, and "Cancel" leads back.
6. Start a Demo agent from its row of the list: the list says so in a notice at the foot of the page, which goes by itself, and a reload does not say it again.
7. Press the button of the strip that pauses the pages: the prices stand still, and the strip says since when. Press it again: they move.
8. With the keyboard alone: a page that opens has the focus at its heading, so the first Tab is in the content. Shift and Tab from there go back through the strip and the bar to "Skip to the content", which shows while it has the focus. Enter follows it, and the next Tab is in the content again. In Safari, a link is a stop of the keyboard with Option and Tab.
9. Do the same in Chrome or Edge, in Firefox, and in Safari. The console of the browser shows no report of the content security policy.
10. List your address under `Application:Operators` in the configuration file, start again, and the bar has "Operator". The screen shows the halt, its five tiles, and its readings, at both widths. Its switch opens the question of the halt, where one button switches the halt on: every page then says so under the strip. It leads to "Disable or enable an account", where the address of a second account finds it, and one button disables it and then enables it, to "Sync the model catalog", and to "Maintenance".

## Not built yet

- The dashboard as the page that a user arrives at after signing in. A user arrives at the start page, which leads to the dashboard: `SessionAuthentication.LocalPathOrHome`.
- Confirming the Operator role itself (SRS 2.2). Its screen and its functions are built.
- A page of the security that holds more than two-factor authentication: a change of the password by a user who is signed in, and the devices that they are signed in on. A password is changed by the link of "Forgot your password?".
- A link to `/appearance` for a visitor. The button of the bar chooses the theme of the device, and the page is reached by its address.
- The sentence of the strip on a screen of 1180 pixels or less. The times of a dense list say no distance from UTC themselves, and that sentence is where a page says it: see "Short times" in [times.md](times.md).
- A mark of the open screen at the foot of a narrow screen that is more than a colour. A screen reader is told with `aria-current`, and the heading of the page says where its user is.
- The text of a field at 16 pixels on a phone. It is as the text of the page, 14.5 pixels, and Safari on a phone enlarges the page while such a field is typed in.
- A notice on a page whose scripts have not run: what a form that led to another page did is then said nowhere, and shows in what that page lists.
