// The frame of the pages, as far as a stylesheet and the browser cannot do it alone (FR-UI-1).
//
// The server writes every page whole, and a page works without this script: its forms are
// sent and answered, its links lead where they say, and what pops up opens and closes by the
// browser itself. This script takes nothing of that over. It does a few small things, each with
// what the page wrote for it:
//
//   the theme          a form that names a theme (data-theme-form) is sent without leaving the
//                      page, and the theme is on the page at once, spreading from the button
//                      (FR-THM-1, FR-ANI-3)
//   the notifications  when their user opens them in the bar, the form that marks them as read
//                      is sent (FR-NTF-1)
//   widths             an element that says a figure (data-w, data-d, data-basis) is as wide as
//                      the figure says: a page may carry no style of its own (NFR-SEC-4)
//   filters            a form that only chooses what its page shows (data-auto) is sent when a
//                      choice in it changes, and a field that others follow from (data-follows)
//                      sends its form by the button that the page names for it
//                      A form that is answered in place is sent again only once its answer
//                      is there: a field that changes meanwhile waits for it
//   sliders            the figure beside a slider (output) says what the slider is at
//   opened parts       what its user opened (details with an id) stays open when the page is
//                      written again, as a page that follows what changes is (FR-NTF-2)
//   the focus          what holds the focus when its part of the page is written anew, as
//                      the heading of a page is whose part is given a connection, hands the
//                      focus to what took its place (NFR-USA-1)
//
// It holds no word and no time of its own, writes no markup, and asks the server for nothing
// but what a form of the page would be sent to. See docs/layout.md.

const root = document.documentElement;

/** Whether the pages may move: what their user chose, and otherwise what the device asks. */
function moves() {
    const said = root.getAttribute("data-motion");

    return said === "full" || (said !== "reduce" && !matchMedia("(prefers-reduced-motion: reduce)").matches);
}

/** The header by which a request says that nobody is shown the page that it is answered with. */
const part = { "X-Ecnanib-Part": "frame" };

// The theme.

/** Whether the pages are dark with a theme: the theme itself, or what the device is set to. */
function dark(theme) {
    return theme === "dark" || (theme !== "light" && matchMedia("(prefers-color-scheme: dark)").matches);
}

/** The theme that the page is in, as its first element says it. */
function themeNow() {
    return root.getAttribute("data-theme") ?? "system";
}

/** Writes a theme on the page, and on every control that shows which theme it is in. */
function writeTheme(theme) {
    if (theme === "system") {
        root.removeAttribute("data-theme");
    } else {
        root.setAttribute("data-theme", theme);
    }

    // What the browser paints by itself follows: its fields, its scroll bars.
    const scheme = document.querySelector("meta[name=color-scheme]");

    if (scheme) {
        scheme.content = theme === "system" ? "light dark" : theme;
    }

    for (const form of document.querySelectorAll("form[data-theme-form]")) {
        const drawings = [...form.querySelectorAll("[data-of]")];

        if (drawings.length > 0) {
            // The button of the bar: it shows the theme of now, and names the next one.
            const button = form.querySelector("button[name]");
            const round = drawings.map(drawing => drawing.getAttribute("data-of"));
            const shown = drawings.find(drawing => drawing.getAttribute("data-of") === theme);

            for (const drawing of drawings) {
                drawing.hidden = drawing !== shown;
            }

            if (button && shown) {
                button.value = round[(round.indexOf(theme) + 1) % round.length];
                button.setAttribute("data-now", theme);
                button.setAttribute("aria-label", shown.getAttribute("data-name") ?? "");
            }
        } else {
            // The choice among the preferences: the button of the theme of now is the pressed one.
            for (const button of form.querySelectorAll("button[name][aria-pressed]")) {
                button.setAttribute("aria-pressed", String(button.value === theme));
            }
        }
    }

    says();
}

/** What a page says of the theme and of what moves, where it says it for each case: the sentence of now. */
function says() {
    const theme = themeNow();
    const motion = root.getAttribute("data-motion") ?? "system";
    const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;

    for (const note of document.querySelectorAll("[data-says]")) {
        const cases = note.getAttribute("data-says") === "theme"
            ? [theme === "system" ? (dark(theme) ? "system-dark" : "system-light") : theme]
            : [motion === "system" ? (reduced ? "system-reduce" : "system-full") : motion];

        for (const sentence of note.children) {
            sentence.hidden = !cases.includes(sentence.getAttribute("data-case"));
        }
    }
}

document.addEventListener("submit", event => {
    const form = event.target;

    if (!(form instanceof HTMLFormElement) || !form.matches("form[data-theme-form]")) {
        return;
    }

    const button = event.submitter;

    if (!(button instanceof HTMLButtonElement) || !button.value) {
        return;
    }

    event.preventDefault();

    const theme = button.value;
    const body = new FormData(form, button);
    const was = dark(themeNow());
    const will = dark(theme);

    // Saved as the form would save it: to the account of a user, on the device of a visitor.
    fetch(form.action, { method: "POST", body, headers: part, credentials: "same-origin" }).catch(() => {
        // The theme is on the page all the same, and the next page is as the server knows it.
    });

    if (was !== will && document.startViewTransition && moves()) {
        // The new theme spreads from where the button is.
        const box = button.getBoundingClientRect();
        const x = box.left + box.width / 2;
        const y = box.top + box.height / 2;
        const reach = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
        const turn = document.startViewTransition(() => writeTheme(theme));

        turn.ready
            .then(() => root.animate(
                { clipPath: [`circle(0px at ${x}px ${y}px)`, `circle(${reach}px at ${x}px ${y}px)`] },
                { duration: timeOf("--theme-spread"), easing: "cubic-bezier(.3,.7,.2,1)", pseudoElement: "::view-transition-new(root)" }))
            .catch(() => { });
    } else {
        writeTheme(theme);
    }
});

/** The time that the stylesheet gives under a name, in milliseconds, or none. */
function timeOf(name) {
    const said = getComputedStyle(root).getPropertyValue(name).trim();
    const time = /^(\d*\.?\d+)(ms|s)$/.exec(said);

    return time ? Number(time[1]) * (time[2] === "s" ? 1000 : 1) : 0;
}

// A device that changes what it is set to changes what a page says of it.
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", says);
matchMedia("(prefers-reduced-motion: reduce)").addEventListener("change", says);

// The notifications: opened in the bar, those that were listed are read.

document.addEventListener("toggle", event => {
    const opened = event.target;

    if (!(opened instanceof HTMLElement) || event.newState !== "open") {
        return;
    }

    const through = opened.getAttribute("data-seen");
    const form = document.getElementById("seen");

    if (!through || !(form instanceof HTMLFormElement) || !opened.parentElement?.querySelector(".dot")) {
        return;
    }

    const field = form.querySelector("input[type=hidden]:not([name^=__])");

    if (field instanceof HTMLInputElement) {
        field.value = through;
        fetch(form.action, { method: "POST", body: new FormData(form), headers: part, credentials: "same-origin" }).catch(() => { });
    }
}, true);

// Widths that follow a figure.

/** Gives an element the width, the share, or the depth that it says. */
function size(element) {
    if (element.hasAttribute("data-w")) {
        element.style.width = `${Number(element.getAttribute("data-w")) || 0}%`;
    }

    if (element.hasAttribute("data-basis")) {
        element.style.flexBasis = `${Number(element.getAttribute("data-basis")) || 0}%`;
    }

    if (element.hasAttribute("data-d")) {
        element.style.setProperty("--d", `${Number(element.getAttribute("data-d")) || 0}%`);
    }
}

const sized = "[data-w], [data-basis], [data-d]";

function sizeAll(within) {
    if (within.matches?.(sized)) {
        size(within);
    }

    for (const element of within.querySelectorAll?.(sized) ?? []) {
        size(element);
    }
}

new MutationObserver(records => {
    for (const record of records) {
        if (record.type === "attributes") {
            size(record.target);
        } else {
            for (const node of record.addedNodes) {
                if (node instanceof Element) {
                    sizeAll(node);
                }
            }
        }
    }
}).observe(root, { subtree: true, childList: true, attributes: true, attributeFilter: ["data-w", "data-basis", "data-d"] });

// Filters, and fields that others follow from.

// The forms that are answered in place and whose answer is on its way, each with the field
// that changed meanwhile. A form of that kind holds a choice in what the server answers with:
// sending it again before the answer is there would send it without that choice. So a field
// that changes meanwhile waits for the answer, and is sent then.
const answering = new Map();

/** Sends a form by the button that a field names for it, or by itself. */
function send(form, field) {
    if (answering.has(form)) {
        answering.set(form, field);

        return;
    }

    const named = field.getAttribute("data-follows");
    const button = named ? form.querySelector(`button[name="${CSS.escape(named.split("=")[0])}"][value="${CSS.escape(named.split("=")[1] ?? "")}"]`) : null;

    form.requestSubmit(button instanceof HTMLButtonElement ? button : undefined);
}

/** Lets the forms be sent again, and sends those in which a field changed while they waited. */
function answered() {
    const waited = [...answering];

    answering.clear();

    for (const [form, field] of waited) {
        if (field instanceof HTMLElement && form.isConnected && field.isConnected) {
            send(form, field);
        }
    }
}

document.addEventListener("submit", event => {
    const form = event.target;

    // Only a form that the framework answers in place: any other leaves the page.
    if (form instanceof HTMLFormElement && form.hasAttribute("data-enhance") && !event.defaultPrevented && !answering.has(form)) {
        answering.set(form, null);

        // An answer that never comes does not hold the form for good.
        setTimeout(() => {
            if (answering.has(form)) {
                answered();
            }
        }, timeOf("--loading-longest"));
    }
});

globalThis.Blazor?.addEventListener("enhancedload", answered);

document.addEventListener("change", event => {
    const field = event.target;

    if (!(field instanceof HTMLElement) || !("form" in field) || !(field.form instanceof HTMLFormElement)) {
        return;
    }

    if (field.hasAttribute("data-follows") || (field.form.hasAttribute("data-auto") && !field.matches("input[type=search]"))) {
        send(field.form, field);
    }
});

// What is typed into a search field is sent when its user rests, as long as the stylesheet says.
let resting = 0;

document.addEventListener("input", event => {
    const field = event.target;

    if (field instanceof HTMLInputElement && field.type === "search" && field.form?.hasAttribute("data-auto")) {
        clearTimeout(resting);
        resting = setTimeout(() => field.form?.requestSubmit(), timeOf("--typing-rest"));
    } else if (field instanceof HTMLInputElement && field.type === "range") {
        slide(field);
    }
});

// Sliders.

/** Writes what a slider is at into the figure beside it, with as many places as the page says. */
function slide(slider) {
    const figure = slider.id ? document.querySelector(`output[for="${CSS.escape(slider.id)}"]`) : null;

    if (figure instanceof HTMLOutputElement) {
        const places = Number(figure.getAttribute("data-places")) || 0;

        figure.value = (figure.getAttribute("data-before") ?? "") + Number(slider.value).toFixed(places) + (figure.getAttribute("data-after") ?? "");
    }
}

// The page as it is when this script starts, and as it is after the browser changed it.

function settle() {
    sizeAll(root);
    says();

    for (const slider of document.querySelectorAll("input[type=range]")) {
        slide(slider);
    }
}

settle();

/** The address of the page that is shown, without the place in it that the browser is at. */
function address() {
    return location.pathname + location.search;
}

// The page that was shown last, to tell another page from the same one written again.
let shownAt = address();

globalThis.Blazor?.addEventListener("enhancedload", () => {
    // What popped up on the page before belongs to that page. A page that asked for itself
    // again is the same page: what its user opened over it stays open, as the notifications
    // do while the page follows that they were read (FR-NTF-1, FR-NTF-2).
    if (address() !== shownAt) {
        for (const open of document.querySelectorAll("[popover]:popover-open")) {
            open.hidePopover();
        }
    }

    shownAt = address();
    settle();
});

// What its user opened stays open when the page is written again: a page that follows what
// changes asks for itself again, and the server writes every part that opens as closed. A part
// is told apart by its id, so one of another page is not opened by it.
const opened = new Set();
let openedOn = "";

globalThis.Blazor?.addEventListener("enhancednavigationstart", () => {
    opened.clear();
    openedOn = location.pathname;

    for (const part of document.querySelectorAll("details[open][id]")) {
        opened.add(part.id);
    }
});

globalThis.Blazor?.addEventListener("enhancedload", () => {
    if (location.pathname !== openedOn) {
        return;
    }

    for (const id of opened) {
        const part = document.getElementById(id);

        if (part instanceof HTMLDetailsElement) {
            part.open = true;
        }
    }
});

// The focus.

// What holds the focus, for as long as it is on the page. A part of a page that follows what
// changes is written anew once, when its connection is made: what stood there is taken away,
// and with it what held the focus, as the heading of a page that has its list in such a part.
// The browser then leaves the focus at nothing. So the focus goes to what took the place of
// what held it: the element with the same id, and for a heading of a page the heading that is
// there now (NFR-USA-1). A user who moved the focus away meanwhile keeps it where they put it.
let held = document.activeElement;

document.addEventListener("focusin", event => {
    held = event.target;
});

document.addEventListener("focusout", event => {
    const left = event.target;

    if (left !== held || event.relatedTarget !== null) {
        return;
    }

    // The focus left for nothing. An element that is taken off the page loses the focus first,
    // so whether this one stays is known only once what took the focus is done. One that stays
    // was left by its user, and not because the window lost the focus: there is nothing to
    // hand on then.
    queueMicrotask(() => {
        if (held === left && left.isConnected && document.activeElement !== left) {
            held = null;
        }
    });
});

new MutationObserver(() => {
    if (!(held instanceof HTMLElement) || held.isConnected) {
        return;
    }

    const lost = held;

    held = null;

    if (document.activeElement !== null && document.activeElement !== document.body) {
        return;
    }

    const now = lost.id ? document.getElementById(lost.id) : lost.localName === "h1" ? document.querySelector("main h1") : null;

    if (now instanceof HTMLElement) {
        // A heading takes the focus only when it is told that it may, as the one before it was.
        if (lost.hasAttribute("tabindex") && !now.hasAttribute("tabindex")) {
            now.tabIndex = lost.tabIndex;
        }

        now.focus({ preventScroll: true });
    }
}).observe(root, { subtree: true, childList: true });
