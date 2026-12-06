// What opens over a page (FR-ANI-3): a dialog that asks once more, and a notice that pops up at
// the foot of the page and goes by itself.
//
// A page works without this script. Each question that a dialog asks is a page of its own, with
// its form: a link that is marked data-modal leads there, and without this script the browser
// goes there. With it, the page is asked for, and the part of it that is the dialog
// (data-dialog) is shown over the page that the link is on, in a dialog of the browser, so the
// keyboard stays inside it and Escape puts it away (NFR-USA-1). Its form is sent as the browser
// would send it. An answer that is another dialog — the same one with what was wrong, or the
// next step, such as the page that asks for the password again (FR-ACC-4) — takes its place.
// Any other answer is a page, and the browser goes to it.
//
// A notice is written by the page where nobody sees it (data-toasts): what a form left for the
// page, and what the service told its user while the page is open (FR-NTF-1). This script shows
// each once, three at a time at the most, for as long as the stylesheet says.
//
// It holds no word and no look of its own, and asks the server for nothing but the pages that
// its links and forms name. See docs/layout.md.

const root = document.documentElement;
const framework = globalThis.Blazor;

/** The header by which a request says that a part of the page is shown, and not the page. */
const part = { "X-Ecnanib-Part": "dialog" };

/** The time that the stylesheet gives under a name, in milliseconds, or none. */
function timeOf(name) {
    const said = getComputedStyle(root).getPropertyValue(name).trim();
    const time = /^(\d*\.?\d+)(ms|s)$/.exec(said);

    return time ? Number(time[1]) * (time[2] === "s" ? 1000 : 1) : 0;
}

/** Has the browser go to an address, without leaving the page where the framework can. */
function go(address) {
    if (framework?.navigateTo) {
        framework.navigateTo(address);
    } else {
        location.assign(address);
    }
}

// Dialogs.

/** The dialog of the browser that the dialogs of the pages are shown in, or none before the first. */
let shown = null;

/** The address that the dialog which is shown was asked for at: its form is sent there. */
let asked = "";

/** What had the focus when the dialog opened: it takes the focus back. */
let before = null;

/** The part of a page that is a dialog, out of the text of the page, or none. */
function dialogOf(text) {
    return new DOMParser().parseFromString(text, "text/html").querySelector("[data-dialog]");
}

/** Shows a part of a page as the dialog, in place of what the dialog showed. */
function show(found, address, wrong) {
    const host = document.getElementById("modal-root");

    if (!host) {
        return false;
    }

    if (!shown) {
        shown = document.createElement("dialog");
        shown.className = "modal";
        shown.addEventListener("close", put);
        shown.addEventListener("click", event => {
            // A click beside the dialog, on what dims the page, puts it away.
            if (event.target === shown) {
                shown.close();
            }
        });
        host.replaceChildren(shown);
    }

    asked = address;
    shown.replaceChildren(...[...document.adoptNode(found).childNodes]);

    for (const name of ["aria-labelledby", "aria-describedby"]) {
        if (found.hasAttribute(name)) {
            shown.setAttribute(name, found.getAttribute(name));
        } else {
            shown.removeAttribute(name);
        }
    }

    // The heading of a page is the heading of its dialog: a page has one first heading.
    const heading = shown.querySelector("h1");

    if (heading) {
        const second = document.createElement("h2");

        for (const attribute of heading.attributes) {
            second.setAttribute(attribute.name, attribute.value);
        }

        second.replaceChildren(...heading.childNodes);
        heading.replaceWith(second);
    }

    if (!shown.open) {
        before = document.activeElement;
        shown.showModal();
    }

    if (wrong) {
        // What was sent was not taken: the dialog says so, and shakes once.
        shown.classList.remove("jolt");
        shown.getBoundingClientRect();
        shown.classList.add("jolt");
    }

    // To what was refused, then to the first field, and in a dialog that only asks, to its
    // first button, which leaves things as they are.
    const first = shown.querySelector("[autofocus]") ?? shown.querySelector(".form-error, .field-error + *, .in, .btn-primary, .btn");

    if (first instanceof HTMLElement) {
        // A message is no stop of the keyboard: it takes the focus once, so that it is read out
        // and the next press of the tab key leads to the first field after it.
        if (first.tabIndex < 0) {
            first.tabIndex = -1;
        }

        first.focus();
    }

    return true;
}

/** Puts the dialog away: nothing of it stays on the page. */
function put() {
    shown?.remove();
    shown = null;
    asked = "";

    if (before instanceof HTMLElement && before.isConnected) {
        before.focus({ preventScroll: true });
    }

    before = null;
}

/** Takes what a request for a dialog was answered with: another dialog, or a page to go to. */
async function take(answer, address) {
    const text = await answer.text();
    const found = (answer.headers.get("content-type") ?? "").includes("text/html") ? dialogOf(text) : null;

    if (found) {
        return show(found, answer.url || address, found.querySelector(".form-error, .field-error") !== null);
    }

    // No dialog: what was asked is done, or cannot be shown here. The browser goes where the
    // answer came from, and the dialog goes.
    shown?.close();
    go(answer.redirected ? answer.url : address);

    return true;
}

document.addEventListener("click", event => {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
        return;
    }

    const target = event.target instanceof Element ? event.target : null;
    const closes = target?.closest("[data-close]");

    if (closes && shown?.contains(closes)) {
        // "Cancel" leads back to the page that the dialog is over: it is there already.
        event.preventDefault();
        shown.close();

        return;
    }

    const link = target?.closest("a[data-modal]");

    if (!(link instanceof HTMLAnchorElement) || link.origin !== location.origin) {
        return;
    }

    event.preventDefault();

    fetch(link.href, { headers: part, credentials: "same-origin" })
        .then(answer => take(answer, link.href))
        .catch(() => location.assign(link.href));

    // Heard on the way down to the link, as what a dialog sends is: the navigation of the
    // framework hears a click on its way up, and leaves alone one whose default was refused.
}, true);

// A switch that asks once more before it switches: it stays as the page wrote it, and the
// dialog that it names does what it stands for.
document.addEventListener("change", event => {
    const box = event.target;

    if (!(box instanceof HTMLInputElement) || box.type !== "checkbox" || !box.hasAttribute("data-modal")) {
        return;
    }

    const address = new URL(box.getAttribute("data-modal"), location.href);

    box.checked = box.defaultChecked;

    if (address.origin !== location.origin) {
        return;
    }

    fetch(address.href, { headers: part, credentials: "same-origin" })
        .then(answer => take(answer, address.href))
        .catch(() => location.assign(address.href));
});

document.addEventListener("submit", event => {
    const form = event.target;

    if (!(form instanceof HTMLFormElement) || !shown?.contains(form) || event.defaultPrevented) {
        return;
    }

    // Sent where the page of the dialog would send it: to itself, unless the form names an address.
    const address = form.getAttribute("action") ? form.action : asked;
    const sends = (form.getAttribute("method") ?? "get").toLowerCase() === "post";

    event.preventDefault();

    for (const button of shown.querySelectorAll("button, .btn")) {
        button.setAttribute("aria-disabled", "true");
    }

    const body = new FormData(form, event.submitter instanceof HTMLElement ? event.submitter : undefined);
    const request = sends
        ? fetch(address, { method: "POST", body, headers: part, credentials: "same-origin" })
        : fetch(`${address.split("?")[0]}?${new URLSearchParams(body)}`, { headers: part, credentials: "same-origin" });

    request
        .then(answer => take(answer, address))
        .catch(() => {
            // Not sent: the dialog stays as it is, to be sent again.
            for (const button of shown?.querySelectorAll("[aria-disabled]") ?? []) {
                button.removeAttribute("aria-disabled");
            }
        });
}, true);

// Notices.

// The notices that were shown, by what tells each apart, and those that a part of the page held
// when it was first looked at: what the service said before the page was opened is not said again.
const said = new Set();
const known = new WeakSet();

/** Shows a notice at the foot of the page, for its moment. */
function pop(written) {
    const foot = document.getElementById("toasts");

    if (!foot) {
        return;
    }

    const notice = written.cloneNode(true);

    notice.removeAttribute("data-toast");
    foot.append(notice);

    while (foot.children.length > 3) {
        foot.firstElementChild.remove();
    }

    setTimeout(() => {
        notice.classList.add("out");
        notice.addEventListener("animationend", () => notice.remove(), { once: true });

        // Where nothing moves, nothing ends: it goes after the same while.
        setTimeout(() => notice.remove(), timeOf("--notice-leaves"));
    }, timeOf("--notice-stays"));
}

/** Looks at the notices that the page wrote, and shows those that are new. */
function notices() {
    for (const held of document.querySelectorAll("[data-toasts]")) {
        const first = !known.has(held);
        const waits = held.closest(".live-parts") !== null;

        known.add(held);

        for (const written of held.querySelectorAll("[data-toast]")) {
            const key = written.getAttribute("data-toast");

            if (said.has(key)) {
                continue;
            }

            said.add(key);

            // What the bar holds as the page is opened was raised before: only what comes after is said.
            if (!(first && waits)) {
                pop(written);
            }
        }
    }
}

notices();

new MutationObserver(notices).observe(root, { subtree: true, childList: true });

framework?.addEventListener("enhancedload", notices);
