# Motion

Changing figures (price, profit and loss, equity) animate from the old value to the new one, and charts animate when they load and when new data arrives (FR-ANI-2). Agent state changes, navigation, dialogs, and list changes use short transitions, and content areas show skeleton placeholders while loading (FR-ANI-3). When the device asks for reduced motion, non-essential animation is replaced by instant changes, and the user can also reduce animation in settings (FR-ANI-4). Animation never blocks input, interface transitions last 150 to 400 ms, continuous animation is used only for states that are live, and nothing flashes more than three times per second (FR-ANI-5). Animations cause no layout shift, and pause when off screen or in a background tab (FR-ANI-6). The team at work, which is the desk of the agent screen (FR-ANI-1), is in [agent-screen.md](agent-screen.md) and follows the same rules. The public landing page presents the four-provider team with an animated illustration (FR-ANI-7): see "The start page".

What moves and for how long is the reference design's, and is in `src/Ecnanib/wwwroot/app.css`, and nowhere else. When something moves is said by the scripts of the application, in `src/Ecnanib/wwwroot`: `motion.js` for a figure, a state, an item of a list, a page that is on its way, and what rests while nobody sees it, `shell.js` for the theme that spreads, `overlays.js` for a dialog and a notice, and `desk.js` and `charts.js` for the desk and the charts of an agent. What a page holds is marked by the server, by an attribute on its element: a figure that changes, a state, an item of a list, and a part that moves. A number that is to count is marked by `PageFigure` and `FigureText.razor` in `src/Ecnanib/WebUi/Animation`, which no page of the reference design's look writes today: see "Not built yet". How much moves for a user is `Motion`, `IMotionChoice`, and the `motion` column of `users`, in `src/Ecnanib/Accounts`, with `PageMotion` in `src/Ecnanib/WebUi/Animation`. What moves is held to `MotionRules.cs` in `tests/Ecnanib.Tests/Animation` by `MotionStyleTests`, the scripts to `ScriptRules.cs` in `tests/Ecnanib.Tests/Scripts` by `ScriptRuleTests`, and the marks and the choice by `MotionMarkupTests` and `MotionPageTests`.

How a page changes without a reload is in [live-updates.md](live-updates.md), the theme and the stylesheet of the reference are in [themes.md](themes.md), and how a page is kept from carrying a script or a style of its own is in [security.md](security.md). What a page does for a keyboard and a screen reader is in [accessibility.md](accessibility.md).

"Animation" is read as the specification assumes it (A4): motion that shows live state, which is the team at work, changing values, and transitions. Whether that reading is right is an open question of the specification (Q2).

## What moves

| What | How | For how long |
|---|---|---|
| A page | The content fades in and settles from a little below, as the browser goes to it. | 260 milliseconds. |
| A dialog, and a part that pops up | It fades in and settles, over a page that dims. | 240 and 200 milliseconds, and the page under a dialog 180. |
| A notice at the foot of a page | It comes from a little below, stays, and goes to the side. | 300 milliseconds to come, 250 to go. It stays for 4.3 seconds. |
| A control | A choice of a segmented control and a switch change their colours, and the knob of a switch slides. | 180 and 200 milliseconds. |
| A figure that changed: a price, a profit or a loss, an equity | The number counts from its old value to its new one, fast at first and slower towards the end. Where the page says so, its background flashes once as well, in the colour of a rise or of a fall. | 300 milliseconds to count. The flash 700 milliseconds. |
| The state of an agent, a step of the setup, the line of the desk, the number on the bell | A label that changed pops, as the state of an agent, the count of the setup, and the number on the bell: it has a ground of its own, which a highlight would take away while it fades. A text that changed is highlighted once, as the line that says what the desk is at. | 350 milliseconds, and 1.6 seconds. |
| An item that entered a list | It is highlighted once. An item that left is gone at once. | 1.6 seconds. |
| The desk of an agent's team | A ticket travels from one station to the next, hops as it lands, is stamped, and leaves. The wire between two stations flows while work is handed over, and the ring of a station turns while its role works. | The ticket 600 milliseconds to travel, 450 to hop, 420 to be stamped, 500 to leave. The wire and the ring for as long as their state lasts. |
| A chart | Its line draws itself as the chart is shown, a bar grows to its value, and the ring that counts down to the next cycle moves with the second. | 1 second, 500 milliseconds, and 1 second. |
| The placeholder of the content, and of a value | It shimmers for as long as the page or the value is on its way. | Once in 1.1 seconds. |
| An agent that runs, the scheduler that is healthy, something that is worked on | The dot of a pill and the dot of the scheduler pulse, and a spinner turns. | Once in 1.8, 1.4, and 0.7 seconds. |
| The theme | It spreads over the page from the button that chose it. | 520 milliseconds. |

The figures that count are, on the screen of an agent, the price that its pair last traded at, what its position would make, and its equity; on the dashboard the total equity and the profit and loss of the day, where the agents of the mode are priced in one asset, and the equity of each card; the equity of each row of the list of the agents; and what each pair last traded at, on the list of the markets and in the strip of every page. Each is written by `FigureText`, from a figure that `Amounts.MoneyFigure` or `MarketFigures.PriceFigure` makes, so a figure that counts says what the same figure says anywhere else, to the character: the digits in threes, the sign before the sign of the dollar, and the minus of arithmetic. The script counts as the page writes: it groups the digits where the page does, and writes the minus that the page wrote.

The figures that flash as well are the equity of an agent on its card of the dashboard and in its row of the list of the agents, and on the screen of an agent its equity and what its position would make: each says its value to the script, `data-change`, and that a change of it is marked with the way that it went, `data-flash`. The price of a pair says by its colour which way it last went, on the list of the markets and on the screen of an agent. The other figures of a page are written again with their page: the high and the low of a day, a volume, a share.

| Rule | Detail |
|---|---|
| **When the device asks for reduced motion, everything ends at once** (FR-ANI-4). | One rule of the reference, inside `@media (prefers-reduced-motion: reduce)`: every animation and every change of every element takes a hundredth of a millisecond, and an animation is played once. So a state is there at once, and nothing goes on by itself. The rule is for a page that does not say `data-motion="full"`: see "Choosing how much moves". |
| **When the account reduced it, everything ends at once too.** | The same rule again, for a page that says `data-motion="reduce"`, under no condition: whatever the device asks. |
| **Nothing takes that back.** | The two rules say it over every other rule, with `!important`. No other rule says anything of an animation or of a change that way, none says a time apart from where the animation is given, and nothing waits before it moves: a wait is what the two rules do not end. Each animation and each part of a change says one time. |
| **A figure counts for no time where what moves is reduced.** | The count is a script's, which the two rules do not reach. Its time is `--figure-change`, which is 300 milliseconds in `:root`, and none in two rules of their own: for a page that says "reduce", and for a device that asks for reduced motion and a page that does not say "full". |
| **A change of the interface takes between 150 and 400 milliseconds** (FR-ANI-5). | Whatever ends and is not listed as something else: going to a page, a dialog and what dims the page under it, a notice, the controls, the lines of a card and of a station, a meter. `MotionRules.OfTheInterface` names the first of these by their steps, `viewin`, `modalin`, `fade`, `toastin`, and `toastout`, and none of the controls is listed as taking longer. |
| **What takes longer is listed, as what it is.** | `MotionRules.Longer`, by the selector of each rule: a ticket that travels, hops, is stamped, and leaves, a figure whose background flashes, what is highlighted once, a chart that draws itself, a bar that grows, and the ring that counts down. Each ends, within 2 seconds. An entry whose rule moves nothing any more, or takes no longer than a change, fails `MotionStyleTests`. |
| **What goes on by itself is of a state that is live** (FR-ANI-5). | `MotionRules.Lasting`, each with its state: a spinner, the dot of an agent that runs, the dot of the scheduler, the bar in the place of a value that is on its way, the wire and the ring of the desk, and the placeholder of the content. One round of each takes a third of a second or longer, so nothing flashes more than three times per second. Anything else that goes on fails the test. |
| **What nobody sees rests** (FR-ANI-6). | Each of those is paused under `:root[data-hidden]`, which the script of what moves says of a page whose tab is in the background, and under `[data-offscreen]`, which it says of a part that is off the screen. And under `[data-live="paused"]`, which the server writes on a part of a page whose user paused what follows: such a part is written once, so nothing would say when the state that it shows ended (NFR-USA-1). The placeholder of the content rests in the background alone: it is at the top of the content for the seconds that a page is on its way, and the content is no part that is marked. A figure that is off the screen or in such a tab is not counted: it shows its new value at once. |
| **A change moves nothing around it** (FR-ANI-6). | A change and the steps of an animation name what they change, and never everything, and what they name is painted: `opacity`, `transform`, `background`, `background-position`, `color`, `border-color`, `stroke`, and `stroke-dashoffset`. Three bars change how wide they are, each inside a track of a size of its own: the bar of a meter, of the chart of the strengths, and of the order book. `MotionRules.Changed` and `MotionRules.Bars` are the lists. A figure is as wide as its digits at every step of its count (`font-variant-numeric: tabular-nums`). |
| **An animation has its steps, and no steps are left over.** | Every `animation` names `@keyframes` that are there, and every `@keyframes` is used. |
| **Nothing that moves takes a click or a key.** | What moves is the element itself, never a layer over it, and it can be clicked and reached by keyboard at every step. |
| **Nothing relies on what moves** (FR-THM-5). | A value, a state, and an item are said as text, and are the same text on a page where nothing moves. |
| **`MotionStyleTests` holds `app.css` to all of this,** and the other stylesheet to having nothing that moves. | It reads the rules as the application serves them: see "Testing". |

## How a page says what may move

The server marks what a page holds. The marks are attributes and one element, so the content security policy is as it was: no style and no script is written into a page.

| Mark | Where | What it says |
|---|---|---|
| `<data class="figure" value="…">` | Around the number of a figure, inside the sentence that says it. | The number as a script reads it: digits and a decimal point, with a minus for what is less than nothing and no plus. |
| `data-change="…"` | On what says a state, by the name of the state, and on what shows something that is written anew, by what it shows now: a figure by its value, written plain. | What the element shows now. |
| `data-flash` | Beside `data-change`, on a figure. | That a change of it is marked with the way that it went, up or down. |
| `data-key="…"` | On each item of a list that changes. | Which item the element is: the id of the row that it shows. |
| `data-moves` | On a part in which something moves by itself. | That the part is to be marked while it is off the screen. |
| `data-motion="reduce"` or `"full"` | On the first element of the page, beside the theme. | What the account of the user chose. A page that moves as the device asks says nothing. |

| Rule | Detail |
|---|---|
| **A figure is its number as the page writes it.** | `PageFigure.Of` works the value out from the number that is written, and from nothing else, so the two cannot disagree. |
| **A figure that is not known has no number.** | The page says so as plain text, and nothing counts to it or from it. |
| **A loss that is said around the number has a value less than nothing.** | "would lose 5.995" is written without a sign, and its value is `-5.995`. So is `−$5.99`, whose sign stands before the sign of the dollar and outside the number. A number does not count across a profit and a loss whose words or sign change at once. A figure that writes its sign itself, `+12.4` or `−5.99`, counts through nothing. |
| **The value is the number without its grouping.** | `1,234.50` has the value `1234.50`, and `−5.99` the value `-5.99`: digits and a point, with the minus of a keyboard, as a script reads a number. |
| **What an element shows is told apart by its key, and never by the element.** | The browser changes a page in its place and gives an element that is there to whatever comes at its place: a row that entered at the top of a list is, to the browser, a new last row and every row above it changed. So an item entered a list when its key is new to the list, and a figure or a state inside an element whose key changed did not change: it is another's. |
| **The number is written where it is.** | On the connection of a page the framework changes the value and the text of a figure in their place and replaces neither, which `MotionMarkupTests` holds. So the script can count in the text that is there, and the connection writes to the same text next time. |

## The scripts

Each is one module with no dependency, which `App.razor` names on every page after the script of the framework, so it starts once the page is read and holds up nothing. Each is a file of this site, which the content security policy lets a browser run: see "The scripts of a page" in [security.md](security.md). What every script is held to, whatever it is for, is `ScriptRules`: see "The scripts and the stylesheets" in [texts.md](texts.md).

| `motion.js` watches | And does |
|---|---|
| The value of a figure | Counts the number in the text that is there from the old value to the new one, by the frames of the browser, for as long as `--figure-change` says. It ends at the text that the server wrote, to the character. |
| `data-change` | Marks the element `data-changed`, which the stylesheet plays once: with the way that a figure went, `up` or `down`, where the page asks for it with `data-flash`, and with `swap` for anything else, as the state of an agent. |
| `data-key` | Keeps the keys of each list, and marks an item whose key is new to its list `data-entered`. |
| The browser going to a page without leaving the one that it is | For another address: takes in what the page holds without moving anything, has the page fade in again, and marks the content `aria-busy="true"` when the page is not there after `--loading-after`. For the same address, which is a page that asks for itself again: none of that, and what changed moves. |
| What is on the screen, and whether the tab shows | Marks a part that says `data-moves` with `data-offscreen` while it is off the screen, and the first element of the page with `data-hidden` while the tab is in the background. |

| Rule | Detail |
|---|---|
| **A page works without its scripts.** | Every value then shows at once. Nothing in the stylesheet waits for a script to be seen: a page fades in and a chart draws itself by the stylesheet alone, and no element starts out hidden. |
| **A script holds no time of what moves.** | It reads its times from the stylesheet, by their names: `--figure-change`, `--loading-after`, `--loading-longest`, `--theme-spread`, `--typing-rest`, `--notice-stays`, and `--notice-leaves`. Each is said once, in `:root`, with the least and the most that it may be in `MotionRules.Times`. `MotionStyleTests` holds that these are the times which the scripts read, and that none is said which no script reads. |
| **It asks the server for nothing that moves, and polls nothing** (NFR-ARC-6). | No script opens a connection or runs a clock again and again: `ScriptRuleTests`. `motion.js` waits twice, before the placeholder and before it takes the placeholder away. |
| **What a page that the browser went to holds did not change.** | The browser reuses the elements of the page before for the next one, so a figure of the dashboard would count to a figure of an agent. The browser says that it changed the page before the script is told what changed, and the address is another by then: so the script reads what changed at that moment and only takes it in. |
| **The marks that are to last are put back.** | The browser takes every attribute away that the server did not write when it changes a page. `data-offscreen`, `data-hidden`, and `aria-busy` are states that still hold, so the script sets them again. A mark that is played once is taken away when it was played. |
| **What had the focus keeps it on a page that asks for itself again** (NFR-USA-1). | The heading of a page, and what a form was answered with, take the focus by a mark that the framework sets, `tabindex`, which is such an attribute: without it they lose the focus, though they are still there. The script notes what has the focus as the browser begins to change the page, and where that lost it, puts the mark back and the focus with it, without scrolling. |

## The placeholder

A page is complete when it arrives: the server reads everything before it answers. So the one wait that a user sees is between asking for a page and its arrival, and that is when the content shows its placeholder.

| Rule | Detail |
|---|---|
| **It shows when a page is on its way for longer than 250 milliseconds.** | `--loading-after`, which holds for every device: it is a time, and nothing that moves. A page that arrives sooner shows none, so a fast page does not flash one. |
| **It is a bar at the top of the content, in the shimmer of the reference.** | Drawn by the stylesheet in the room of the content. What the content held keeps its room and is not shown, so nothing shifts when the placeholder comes and when the page does. The bar, the strip, and the foot stay as they are, and can be used. |
| **The content says that it is busy.** | `aria-busy="true"` on `<main>`, for as long as the placeholder shows. |
| **A screen reader is told that the page is on its way** (NFR-USA-1). | The frame has a line after the content that is not shown, `<p class="visually-hidden" role="status">`, which is empty but for that time. The script writes the sentence into it when the placeholder shows, and takes it out when the page is there. The sentence is `Screens.Loading`, which the page brings in `data-loading`, so the script holds no text. |
| **A page that asks for itself again shows none.** | It is there already, and what changed on it moves. |
| **It goes when the page is there, and when it will not come.** | With the page, and when a page is shown again from the memory of the browser. The framework says nothing of a page that does not come, as when the device is offline: the script hears the request that failed, and gives the content back. It gives it back in any case after 8 seconds, `--loading-longest`, so no page keeps its placeholder. |
| **The pages are not sent in parts.** | A page that is sent as a placeholder first and filled in afterwards would show its placeholder each time it asks for itself again, which a page that follows does about once a second. |

## The start page

The public landing page presents the four-provider team with an animated illustration (FR-ANI-7): the desk of the reference design, as the screen of an agent has it, with its stations, its wire, and its ticket. What moves of it is what moves of every desk, by the same rules of the stylesheet and of `MotionRules`: nothing of it is listed for the start page alone. The page itself, and what its desk shows to a visitor and to a user, are in [layout.md](layout.md) and in [agent-screen.md](agent-screen.md). A provider is named there to say which it is, and by nothing else: see "Names and logos" in [legal.md](legal.md).

## Choosing how much moves

How much of the pages moves is chosen among the preferences, on the page of the appearance, `/account/appearance`, beside the theme.

| | |
|---|---|
| System | The pages move as they change, unless the device asks for reduced motion. It is what a new account has. |
| Reduced | A change shows at once and nothing moves by itself, whatever the device asks for. |
| Full | The pages move, also on a device that asks for reduced motion. |

| Rule | Detail |
|---|---|
| **It is stored with the account, beside the theme.** | The `motion` column of `users`, by the name of the choice. It holds on every device that the user signs in on, from the next page on. A new account has `System`, and so has every account that there was before: the migration `AddMotion` gives them that. |
| **A device that asks for reduced motion is overruled by its own user alone.** | Full is a choice of the account, made by whoever wants the pages to move although their device asks for less. Nothing else says "full" of a page. |
| **Nothing is stored for a visitor.** | The pages of a visitor move as their device asks. Signed out, a device is one of a visitor again. |
| **The server writes it into every page, ahead of the stylesheets.** | `PageMotion.Of` reads it from the user of the request, and `App.razor` writes `data-motion="reduce"` or `data-motion="full"` beside `data-theme`, as the stylesheet of the reference names them, and no attribute for System. So nothing of a page moves while a stylesheet or a script is on its way. The server is never told what the device asks: that is for the stylesheet to see. |
| **A request is told it as it is signed in.** | It is read in the query that looks up the session, with the theme, and is a claim of the user of the request: `SessionAuthentication.MotionClaimType`, which `SignedInUser.MotionOf` reads. |
| **It is three buttons of one form, side by side.** | System, Reduced, and Full, in the panel "Motion" of the appearance. The button of the choice that holds now is the pressed one, and says so to a screen reader (`aria-pressed`), and under the buttons the page says what that choice means. For System the script of the frame shows in its place what the device asks now, as it does for the theme. |
| **The form is posted to its page, with the token of the page.** | It names no user, asks for no proof of identity, and is in no event of the audit trail. A form that names no choice saves nothing, and the page says "Choose System, Reduced, or Full." |
| **Under the choice stands an example ticket, with a button that stamps it.** | So that its user sees what the choice does: the stamp lands as the pages move. The button sends nothing. `wwwroot/prefs.js` sets the stamps that the button holds, one after another, and holds no word of its own. |
| **It is a preference, and personal data of an allowed kind** (NFR-SEC-9). | One of three names. It is in the export of the user's data, under `account`, and goes with the account when it is deleted. |

## Browsers

The stylesheet and the scripts keep to what the current and the previous major versions of Chrome, Edge, Firefox, and Safari have. A browser that lacks something of it shows a change at once: every rule of what moves is one that a page reads well without. The theme spreads by a view transition, and a browser that has none changes the theme at once.

## Testing

| Test class | What it holds |
|---|---|
| `MotionStyleTests` | What moves, in `app.css`: the two rules that end it for a device that asks for reduced motion and for an account that reduced it, that nothing takes them back and nothing waits, nothing in the other stylesheet, a change of the interface of 150 to 400 milliseconds, what takes longer by `MotionRules.Longer` and that it ends, what goes on by itself by `MotionRules.Lasting`, how long a round of it takes, and that each rests in a tab that nobody sees and off the screen, what a change and the steps of an animation may change, the steps of every animation, the time of a figure with and without what moves, and the times that the scripts read. |
| `ScriptRuleTests` | Every script as it is written and served: that every page names the scripts of `ScriptRules` and no other, that none polls or opens a connection, and what else no script does. See [texts.md](texts.md) and [security.md](security.md). |
| `MotionMarkupTests` | What the server writes for a figure: its value from its number, the sentences as they were, no number for what is not known, a loss that words say, the element as a page writes it, and that a figure which changes on the connection of a page is changed in its place. |
| `MotionPageTests` | The choice: its names and the default, an account from before it, a choice that every page says ahead of its stylesheets, on every device and on none once signed out, the export, each form by itself, another user, a form that names no choice, and a form without its token. |
| The page tests of the screens | The marks as the pages write them: the figures with their elements, the keys of the lists, and the state of an agent by its name. |

No test of these drives a browser, and none runs a script: `AccessibilityBrowserTests`, which a run starts when it is told to, opens every screen with what moves reduced, so what it measures stands still (see [accessibility.md](accessibility.md)). A figure that is below the first screen of a page is not counted until it is scrolled to, which is as it should be: look at one that shows. By hand:

1. `docker compose up -d`, and run the application. Sign in, create an agent in Demo, start it, and open the dashboard and the screen of the agent in two windows.
2. Follow a cycle on the desk: the ring of a station turns while its role works, the wire flows as the work is handed on, and the ticket travels, is stamped, and leaves. With an open position whose price is followed, what the position would make and the equity count to their new values and flash as they change, in the colour of the way that they went. Pause the agent: the label of its state pops.
3. Go from the dashboard to the agent and back by the links: the content fades in, and no figure counts from or flashes for a number of the other page. Open the list of the markets: the prices count as they change, in the list and in the strip. A new notification pops up at the foot of the page, and goes by itself.
4. Slow the network down in the developer tools and follow a link: after a moment the content shows its placeholder, nothing shifts, and the page comes. Go offline and follow a link: the content is back at once. Follow one link and then another before the first page is there: the second page shows, with no placeholder left.
5. Ask the browser to emulate reduced motion, in the rendering panel of its developer tools: nothing moves, and every value changes at once. Turn that off, choose Reduced among the preferences, and the same holds. Choose Full with reduced motion emulated: the pages move. Choose System again.
6. Hide the tab while a figure counts, and come back: it says its new value. Scroll the desk of a running cycle off the screen: the ring of a role that works is paused, as the animations panel of the developer tools shows.
7. Press the button of the theme: the new theme spreads from it, and with reduced motion it is there at once.
8. Do the same in Chrome or Edge, in Firefox, and in Safari, on a light and on a dark screen, and at the width of a phone. The console of the browser shows no report of the content security policy.

## Not built yet

- **The totals of the dashboard counting where the agents of a mode are priced in several assets.** Each asset is then said on its own in one text, which is written again with its page.
- **The reference's mark of the bell.** The stylesheet holds the reference's `.bell.ping .dot`, which nothing sets: the number on the bell pops by `.bell .dot[data-changed]`, which the script marks as any other change.
- **The placeholder of the content resting while it is off the screen.** It rests in a tab in the background: see "What moves".
- An item that leaves a list moving as it goes. It is gone at once.
- A placeholder on a page that is loaded whole: after a form, and on the first page of a visit. The browser shows the page before until the next one is there.
- A placeholder in the shape of the page that is on its way. It is the same bar for every page.
- A choice for a visitor, saved on the device as the theme is. A visitor has what their device asks.
- A check that what moves holds 60 frames per second on a mid-range device (FR-ANI-6). What a change changes is painted, and a figure writes the text of one number at a time.
- A test that runs a script. What a script does in a browser is seen by hand, and by the run that drives one.
