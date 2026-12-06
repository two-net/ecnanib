// The preferences, as far as a page cannot do it alone (FR-ANI-4).
//
// The server writes the page whole, and it works without this script: every choice of it is a
// button of a form. This script does one small thing, with what the page wrote for it:
//
//   the stamp   the button under the choice of how much moves (data-stamps) stamps the example
//               ticket that it names, once for each press, so that its user sees how a stamp
//               lands with what is chosen. The stamps are the page's: the button holds them, in
//               their order, and each press sets the next one in the place of the one before.
//
// It holds no word and no look of its own, writes no markup, and asks the server for nothing.
// See docs/motion.md.

/** How often each button was pressed: its next press sets the stamp after the last one. */
const presses = new WeakMap();

document.addEventListener("click", event => {
    const button = event.target instanceof Element ? event.target.closest("button[data-stamps]") : null;

    if (!(button instanceof HTMLButtonElement)) {
        return;
    }

    const ticket = document.getElementById(button.getAttribute("data-stamps") ?? "");
    const held = button.querySelector("template");
    const stamps = held instanceof HTMLTemplateElement ? held.content.children : [];

    if (!ticket || stamps.length === 0) {
        return;
    }

    const press = presses.get(button) ?? 0;

    presses.set(button, press + 1);

    // One stamp at a time: the one before goes as the next one lands.
    for (const stamp of ticket.querySelectorAll(".stamp")) {
        stamp.remove();
    }

    ticket.append(stamps[press % stamps.length].cloneNode(true));
});
