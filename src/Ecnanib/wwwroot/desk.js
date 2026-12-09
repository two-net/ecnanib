// The desk of an agent's team (FR-ANI-1): six stations joined by a wire, and one ticket that
// travels from the Strategist to the exchange, with the stamp of each station that it passed.
//
// The page writes the desk whole: each station with its state and with what it says, the state
// of each wire, and the ticket with the station that it is at. The server writes that with the
// page, and again over the connection of the page as the cycle goes on (FR-NTF-2). So a page
// whose scripts have not run says everything of the cycle in words. This script does what only
// a browser can know, and nothing else:
//
//   the wires    it draws each wire between its two stations, where they are on this screen,
//                and draws them again when the desk changes its size
//   the ticket   it sets the ticket on the tray of the station that the page names, so the
//                stylesheet moves it there, and has it leave when the page names none
//   what is said it shows what a station says letter by letter as it arrives, for as long as
//                the stylesheet says, where the pages may move (FR-ANI-4)
//
// It holds no word and no time of its own, asks the server for nothing, and decides nothing of
// the cycle. See docs/agent-screen.md and docs/motion.md.

const root = document.documentElement;
const space = "http://www.w3.org/2000/svg";
const pairs = [["MA", "ST"], ["SA", "ST"], ["ST", "RM"], ["RM", "RG"], ["RG", "EX"]];
const one = value => value.toFixed(1);
const clamp = (value, least, most) => Math.max(least, Math.min(most, value));

/** Whether the pages may move: what their user chose, and otherwise what the device asks. */
function moves() {
    const said = root.getAttribute("data-motion");

    return said === "full" || (said !== "reduce" && !matchMedia("(prefers-reduced-motion: reduce)").matches);
}

/** The time that the stylesheet gives under a name, in milliseconds, or none. */
function timeOf(name) {
    const said = getComputedStyle(root).getPropertyValue(name).trim();
    const time = /^(\d*\.?\d+)(ms|s)$/.exec(said);

    return time ? Number(time[1]) * (time[2] === "s" ? 1000 : 1) : 0;
}

class Desk {
    constructor(element) {
        this.element = element;
        this.ticket = element.querySelector(".tkw");
        this.shown = false;
        this.at = "";
        this.of = "";
        this.bad = false;
        this.docked = false;
        this.where = "";
        this.leaving = 0;
        this.sizes = new ResizeObserver(() => this.resized());
        this.sizes.observe(element);
        this.layout();
        this.follow();
    }

    /** Where a part of the desk is, measured from the corner of the desk. */
    box(part) {
        const desk = this.element.getBoundingClientRect();
        const its = part.getBoundingClientRect();

        return { x: its.left - desk.left, y: its.top - desk.top, w: its.width, h: its.height };
    }

    station(code) {
        return this.element.querySelector(`.st[data-r="${code}"]`);
    }

    /** Draws each wire between its two stations, as they stand on this screen. */
    layout() {
        const desk = this.element.getBoundingClientRect();
        const wires = this.element.querySelector(".wires");

        if (!desk.width || !wires) {
            return;
        }

        // Where two stations overlap, the wire runs straight through the middle of the overlap.
        const span = (a1, a2, b1, b2) => {
            const low = Math.max(a1, b1);
            const high = Math.min(a2, b2);
            const middle = (a1 + a2) / 2;

            return low <= high ? [(low + high) / 2, (low + high) / 2] : [middle, clamp(middle, Math.min(b1, b2), Math.max(b1, b2))];
        };

        const drawn = [];

        for (const [from, to] of pairs) {
            const first = this.station(from);
            const second = this.station(to);

            if (!first || !second) {
                continue;
            }

            const a = this.box(first);
            const b = this.box(second);
            let path;

            if (b.x >= a.x + a.w - 2) {
                const [y1, y2] = span(a.y + 16, a.y + a.h - 16, b.y + 16, b.y + b.h - 16);
                const x1 = a.x + a.w;
                const x2 = b.x;
                const middle = (x1 + x2) / 2;

                path = `M${one(x1)} ${one(y1)}C${one(middle)} ${one(y1)} ${one(middle)} ${one(y2)} ${one(x2)} ${one(y2)}`;
            } else {
                const [xa, xb] = span(a.x + 20, a.x + a.w - 20, b.x + 20, b.x + b.w - 20);
                const ya = a.y + a.h;
                const yb = b.y;
                const middle = (ya + yb) / 2;

                path = `M${one(xa)} ${one(ya)}C${one(xa)} ${one(middle)} ${one(xb)} ${one(middle)} ${one(xb)} ${one(yb)}`;
            }

            const wire = document.createElementNS(space, "path");
            const flow = document.createElementNS(space, "path");

            wire.setAttribute("data-w", `${from}-${to}`);
            wire.setAttribute("d", path);
            flow.setAttribute("data-f", `${from}-${to}`);
            flow.setAttribute("pathLength", "100");
            flow.setAttribute("d", path);
            drawn.push(wire, flow);
        }

        wires.setAttribute("viewBox", `0 0 ${one(desk.width)} ${one(desk.height)}`);
        wires.replaceChildren(...drawn);
        this.wire();
    }

    /** Gives each wire the state that the page says of it: idle, on, or with something flowing. */
    wire() {
        const said = new Map((this.element.getAttribute("data-wires") ?? "").split(" ").filter(Boolean).map(entry => entry.split(":")));

        for (const [from, to] of pairs) {
            const key = `${from}-${to}`;
            const state = said.get(key) ?? "idle";

            this.element.querySelector(`[data-w="${key}"]`)?.setAttribute("class", state === "idle" ? "w" : "w on");
            this.element.querySelector(`[data-f="${key}"]`)?.setAttribute("class", state === "flow" ? "wf flow" : "wf");
        }
    }

    /** Sets the ticket on the tray of a station, or on the one tray of a narrow desk. */
    placeAt(code) {
        let tray = this.station(code)?.querySelector(".tray");

        if (!tray || !this.ticket) {
            return;
        }

        // On a narrow desk the stations have no trays of their own: the ticket waits in one that they share.
        this.docked = !tray.offsetWidth;

        if (this.docked) {
            tray = this.element.querySelector(".dock .tray");
        }

        if (!tray) {
            return;
        }

        const its = this.box(tray);

        this.ticket.style.width = `${one(its.w)}px`;

        const height = this.ticket.offsetHeight || its.h;

        this.where = `translate(${one(its.x)}px,${one(its.y + (its.h - height) / 2)}px)`;
        this.ticket.style.transform = this.where;

        for (const other of this.element.querySelectorAll(".tray")) {
            other.classList.toggle("has", other === tray);
        }
    }

    /** What the page says of the ticket now: where it is, or that there is none. */
    follow() {
        const ticket = this.ticket;

        if (!ticket) {
            return;
        }

        const at = ticket.getAttribute("data-at") ?? "";
        const of = ticket.getAttribute("data-ticket") ?? "";

        if (!at) {
            if (this.shown) {
                // The ticket leaves: dropped when it was refused, lifted off when it went through.
                this.shown = false;
                ticket.className = "tkw gone";
                ticket.style.transform = this.where + (this.bad ? " translateY(34px) rotate(5deg)" : " translateY(-16px) scale(.94)");
                clearTimeout(this.leaving);
                this.leaving = setTimeout(() => {
                    if (!this.shown) {
                        ticket.className = "tkw pre";

                        for (const tray of this.element.querySelectorAll(".tray.has")) {
                            tray.classList.remove("has");
                        }
                    }
                }, timeOf("--ticket-leaves"));
            }

            this.at = "";

            return;
        }

        this.bad = ticket.hasAttribute("data-bad");

        if (!this.shown || this.of !== of) {
            // A new ticket appears where it is, and is not moved there from where the last one was.
            clearTimeout(this.leaving);
            this.shown = true;
            this.of = of;
            ticket.className = "tkw pre";
            this.placeAt(at);
            ticket.getBoundingClientRect();
            ticket.className = "tkw";
        } else if (this.at !== at) {
            this.placeAt(at);

            if (this.docked) {
                const paper = ticket.querySelector(".ticket");

                paper?.classList.remove("hop");
                paper?.getBoundingClientRect();
                paper?.classList.add("hop");
            }
        }

        this.at = at;
    }

    resized() {
        this.layout();

        if (this.shown && this.at) {
            this.placeAt(this.at);
        }
    }

    gone() {
        this.sizes.disconnect();
        clearTimeout(this.leaving);
    }
}

// What a station says, shown letter by letter as it arrives.

// The texts that this script shows, or has shown, each by the node that it is written in, with
// what the page wrote there and what this script wrote last: so a write of the page is told
// apart from its own. A text that has been shown whole stays here: the observer hears of a
// write after it was made, so the last write of a text that were forgotten at once would be
// taken for one of the page, and the text shown from its start again, without end. A node
// that the page takes away is forgotten with it.
const typing = new WeakMap();

function type(node) {
    const full = node.data;
    const takes = timeOf("--typing");

    if (!full || !takes || !moves() || document.hidden) {
        typing.delete(node);

        return;
    }

    const began = performance.now();
    const run = { full, wrote: "" };

    typing.set(node, run);

    const step = now => {
        if (typing.get(node) !== run || !node.isConnected) {
            return;
        }

        const part = clamp((now - began) / takes, 0, 1);

        run.wrote = part >= 1 ? full : full.slice(0, Math.max(1, Math.ceil(full.length * part)));
        node.data = run.wrote;

        if (part < 1) {
            requestAnimationFrame(step);
        }
    };

    // Nothing of it at first, before the browser paints what the page wrote.
    run.wrote = "";
    node.data = "";
    requestAnimationFrame(step);
}

// The desks of the page.

/**
 * Shows the marks of the rules of the Risk Guard one after the other, as they came to a desk
 * together: each says what its rule came to a step after the one before. Where nothing moves,
 * they are as the page wrote them, at once.
 */
function reveal(rules) {
    if (!moves()) {
        return;
    }

    const step = timeOf("--rule-step");

    rules.forEach((rule, index) => {
        const said = rule.className;

        if (index === 0 || said === "rule") {
            return;
        }

        rule.className = "rule";
        setTimeout(() => {
            if (rule.isConnected && rule.className === "rule") {
                rule.className = said;
            }
        }, index * step);
    });
}

const desks = new Map();

function find() {
    for (const [element, desk] of desks) {
        if (!element.isConnected) {
            desk.gone();
            desks.delete(element);
        }
    }

    for (const element of document.querySelectorAll(".desk[data-desk]")) {
        if (!desks.has(element)) {
            desks.set(element, new Desk(element));
        }
    }
}

new MutationObserver(records => {
    let looks = false;

    for (const record of records) {
        const target = record.target;

        if (record.type === "characterData") {
            const run = typing.get(target);

            // A write of the page, to a station of a desk: what it says now is shown from its start.
            if (target.parentElement?.matches(".st-out[data-type]") && !(run && target.data === run.wrote)) {
                type(target);
            }
        } else if (record.type === "attributes") {
            const desk = desks.get(target.closest?.(".desk[data-desk]"));

            if (record.attributeName === "data-wires") {
                desk?.wire();
            } else {
                desk?.follow();
            }
        } else {
            // The marks of the rules that the page wrote to a desk that is there already.
            const marks = [];

            for (const node of record.addedNodes) {
                if (node instanceof Text && node.parentElement?.matches(".st-out[data-type]") && desks.has(node.parentElement.closest(".desk[data-desk]"))) {
                    type(node);
                } else if (node instanceof Element && node.matches(".rules > .rule") && desks.has(node.closest(".desk[data-desk]"))) {
                    marks.push(node);
                } else if (node instanceof Element && !node.closest("svg")) {
                    looks = true;
                }
            }

            if (marks.length > 0) {
                reveal(marks);
            }

            looks ||= record.removedNodes.length > 0 && !(target instanceof Element && target.closest("svg"));
        }
    }

    if (looks) {
        find();
    }
}).observe(root, {
    subtree: true,
    childList: true,
    characterData: true,
    attributes: true,
    attributeFilter: ["data-wires", "data-at", "data-ticket", "data-bad"],
});

find();
