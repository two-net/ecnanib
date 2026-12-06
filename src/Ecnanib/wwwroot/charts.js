// The charts of the terminal (FR-RPT-2, FR-ANI-2): the candles of an agent's pair, with their
// volume, two moving averages, the lines of an open position, and the marks of its trades, and
// the equity of an agent after each closed trade.
//
// A page writes a chart as an element that says what it shows: data-chart names the kind, and
// the other data-* attributes hold the figures, the names of what is drawn, and the times as
// the page writes them (NFR-USA-3). The server writes them with the page and again over the
// connection of the page as they change (FR-NTF-2), and this script draws what they say, and
// draws it again when they change or the element changes its size. It asks the server for
// nothing, holds no figure and no word of its own, and computes nothing that the page does not
// say: a moving average is what the page was given, never worked out here.
//
// What it draws is the reference design's, in the colours of the theme (FR-THM-5): the
// stylesheet names every colour, and a chart is drawn anew when the theme changes. A pointer
// that rests on a chart, and the left and right arrow keys once the chart has the focus, read
// the values of one candle or of one trade (NFR-USA-1). See docs/agent-screen.md.

const root = document.documentElement;
const space = "http://www.w3.org/2000/svg";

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

const clamp = (value, least, most) => Math.max(least, Math.min(most, value));
const one = value => value.toFixed(1);

/** A step of a scale that reads well: 1, 2, 5, or 10 times a power of ten. */
function niceStep(raw) {
    const power = 10 ** Math.floor(Math.log10(raw));
    const part = raw / power;

    return (part < 1.5 ? 1 : part < 3.5 ? 2 : part < 7.5 ? 5 : 10) * power;
}

// Numbers as the pages write them: grouped, with a fixed number of places, and a true minus sign.
const formats = new Map();

function number(value, places) {
    const key = clamp(places, 0, 8);

    if (!formats.has(key)) {
        formats.set(key, new Intl.NumberFormat(root.lang || undefined, { minimumFractionDigits: key, maximumFractionDigits: key }));
    }

    return (value < 0 ? "−" : "") + formats.get(key).format(Math.abs(value));
}

function signed(value, places) {
    return (value > 0 ? "+" : "") + number(value, places);
}

const compact = new Intl.NumberFormat(root.lang || undefined, { notation: "compact", maximumFractionDigits: 2 });

/** What an attribute of an element holds, read as the page wrote it, or a fallback. */
function read(element, name, fallback) {
    const written = element.getAttribute(name);

    if (written === null || written === "") {
        return fallback;
    }

    try {
        return JSON.parse(written);
    } catch {
        return fallback;
    }
}

/** An element of a drawing, with its attributes. */
function draw(name, attributes, text) {
    const element = document.createElementNS(space, name);

    for (const [key, value] of Object.entries(attributes)) {
        element.setAttribute(key, String(value));
    }

    if (text !== undefined) {
        element.textContent = text;
    }

    return element;
}

/** A line of the list that shows beside a pointer: what a value is, and the value. */
function row(tip, label, value, key) {
    const line = document.createElement("div");
    const what = document.createElement("span");
    const figure = document.createElement("b");

    line.className = "tr";

    if (key) {
        const mark = document.createElement("i");

        mark.className = key === 2 ? "lk s2" : "lk";
        what.append(mark);
    }

    what.append(label);
    figure.textContent = value;
    line.append(what, figure);
    tip.append(line);
}

function head(tip, text) {
    const line = document.createElement("div");

    line.className = "th";
    line.textContent = text;
    tip.replaceChildren(line);
}

function place(tip, at, limit) {
    tip.hidden = false;

    const width = tip.offsetWidth;
    let left = at + 12;

    if (left + width > limit) {
        left = Math.max(0, at - 12 - width);
    }

    tip.style.left = `${left}px`;
    tip.style.top = "12px";
}

// What every chart has: a drawing that takes the focus, a list beside the pointer, and the
// candle or the trade that is read at the moment.

let charts = 0;

class Chart {
    constructor(element) {
        this.element = element;
        this.read = null;
        this.id = `chart-${++charts}`;
        this.svg = draw("svg", { role: "img", tabindex: "0" });
        this.tip = document.createElement("div");
        this.tip.className = "tip";
        this.tip.hidden = true;
        element.replaceChildren(this.svg, this.tip);

        element.addEventListener("pointermove", event => {
            this.point(this.indexAt(event.clientX - element.getBoundingClientRect().left));
        });
        element.addEventListener("pointerleave", () => this.point(null));
        this.svg.addEventListener("keydown", event => {
            if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") {
                return;
            }

            event.preventDefault();

            const last = this.last();

            this.point(clamp((this.read ?? last) + (event.key === "ArrowLeft" ? -1 : 1), 0, last));
        });
        this.svg.addEventListener("blur", () => this.point(null));
    }

    point(index) {
        if (index !== this.read) {
            this.read = index;
            this.paint();
        }
    }

    name() {
        const label = this.element.getAttribute("data-label");

        if (label) {
            this.svg.setAttribute("aria-label", label);
        }
    }
}

// The candles.

class Candles extends Chart {
    constructor(element) {
        super(element);
        this.shown = 0;
        this.shift = 0;
        this.step = 1;
        this.count = -1;
        this.slid = 0;
    }

    indexAt(x) {
        return clamp(Math.round((x - 4) / this.step - 0.5), 0, this.shown);
    }

    last() {
        return this.shown;
    }

    /** What the page says now: a new candle has the others slide to make room for it. */
    changed() {
        const closed = read(this.element, "data-candles", []).length;

        if (this.count >= 0 && closed !== this.count && moves()) {
            this.slid = performance.now();
            this.slide();
        }

        this.count = closed;
        this.paint();
    }

    slide() {
        const takes = timeOf("--candle-slide");

        if (this.slid && performance.now() - this.slid < takes && this.element.isConnected) {
            this.paint();
            requestAnimationFrame(() => this.slide());
        } else if (this.slid) {
            this.slid = 0;
            this.paint();
        }
    }

    paint() {
        const element = this.element;
        const width = element.clientWidth;
        const height = element.clientHeight;

        if (!width || !height) {
            return;
        }

        this.name();

        const places = Number(element.getAttribute("data-dp")) || 0;
        const names = read(element, "data-names", {});
        const first = Number(element.getAttribute("data-first")) || 0;
        const all = read(element, "data-candles", []);
        const live = read(element, "data-live", null);
        const lines = read(element, "data-lines", null);
        const marks = read(element, "data-marks", []);
        const most = width < 520 ? 34 : width < 820 ? 52 : 72;
        const cut = Math.max(0, all.length - most);

        // Each candle: where it is on the page's own count, its two times, and its figures.
        const candles = all.slice(cut).map((candle, index) => ({ n: first + cut + index, candle }));

        if (live) {
            candles.push({ n: first + all.length, candle: live, forming: true });
        }

        if (candles.length === 0) {
            this.svg.replaceChildren();
            this.tip.hidden = true;

            return;
        }

        this.shown = most;

        // The last 48px of the plot stay empty, so the names of the lines never sit on a candle.
        const left = 4;
        const right = 62;
        const top = 10;
        const bottom = 22;
        const rest = 48;
        const inner = width - left - right;
        const step = (inner - rest) / (most + 1);
        const body = clamp(step * 0.62, 3, 12);
        const shift = most + 1 - candles.length;

        // The bottom sixth of the plot is the volume; the scale of the price ends above it.
        const volumes = Math.round((height - top - bottom) * 0.16);
        const tall = height - top - bottom - volumes - 10;
        const base = height - bottom;

        this.step = step;
        this.shift = shift;

        let low = Infinity;
        let high = -Infinity;
        let busiest = 0;

        for (const { candle } of candles) {
            low = Math.min(low, candle[4]);
            high = Math.max(high, candle[3]);
            busiest = Math.max(busiest, candle[6]);
        }

        for (const level of lines ? [lines.stop, lines.target] : []) {
            if (typeof level === "number") {
                low = Math.min(low, level);
                high = Math.max(high, level);
            }
        }

        const pad = (high - low) * 0.07 || Math.abs(high) * 0.001 || 1;

        low -= pad;
        high += pad;

        const y = value => top + (high - value) / (high - low) * tall;
        const x = index => left + step * (index + shift + 0.5);
        const edge = width - right;
        const zone = edge - rest;
        const every = Math.max(2, Math.round(most / 5));

        const arrow = (at, level, side) => draw("path", {
            d: side > 0
                ? `M${one(at - 5)} ${one(level + 10)}L${one(at + 5)} ${one(level + 10)}L${one(at)} ${one(level + 2)}Z`
                : `M${one(at - 5)} ${one(level - 10)}L${one(at + 5)} ${one(level - 10)}L${one(at)} ${one(level - 2)}Z`,
            fill: "var(--ink)", stroke: "var(--surface)", "stroke-width": 1.5, "stroke-linejoin": "round",
        });

        const moving = draw("g", {});
        let fast = "";
        let slow = "";
        let fastBefore = null;
        let slowBefore = null;

        candles.forEach(({ n, candle }, index) => {
            const [label, , open, top_, bottom_, close, volume] = candle;
            const at = x(index);
            const rises = close >= open;
            const colour = rises ? "var(--good)" : "var(--bad)";

            if (n % every === 0 && label) {
                moving.append(draw("text", { x: one(Math.max(at, left + (label.length > 5 ? 32 : 16))), y: height - 6, "text-anchor": "middle" }, label));
            }

            const bar = Math.max(1, busiest > 0 ? volume / busiest * volumes : 1);

            moving.append(
                draw("rect", { x: one(at - body / 2), y: one(base - bar), width: one(body), height: one(bar), rx: 1, fill: colour, opacity: ".42" }),
                draw("line", { x1: one(at), x2: one(at), y1: one(y(top_)), y2: one(y(bottom_)), stroke: colour, "stroke-width": 1.2 }),
                draw("rect", {
                    x: one(at - body / 2), y: one(Math.min(y(open), y(close))), width: one(body),
                    height: one(Math.max(1.2, Math.abs(y(close) - y(open)))), rx: 1,
                    fill: rises ? "var(--surface)" : "var(--bad)", stroke: colour, "stroke-width": 1.2,
                }));

            // A moving average that the page gives is drawn; where it gives none, the line has a gap.
            if (typeof candle[7] === "number") {
                fast += `${fastBefore === null ? "M" : "L"}${one(at)} ${one(y(candle[7]))}`;
                fastBefore = index;
            }

            if (typeof candle[8] === "number") {
                slow += `${slowBefore === null ? "M" : "L"}${one(at)} ${one(y(candle[8]))}`;
                slowBefore = index;
            }
        });

        if (slow) {
            moving.append(draw("path", { d: slow, fill: "none", stroke: "var(--s2)", "stroke-width": 2, "stroke-linejoin": "round", "stroke-linecap": "round" }));
        }

        if (fast) {
            moving.append(draw("path", { d: fast, fill: "none", stroke: "var(--s1)", "stroke-width": 2, "stroke-linejoin": "round", "stroke-linecap": "round" }));
        }

        // The trades that closed: where each was entered, and where it ended.
        const firstShown = candles[0].n;

        for (const [openedAt, entry, side, closedAt, exit, won] of marks) {
            const ended = Math.min(closedAt - firstShown, candles.length - 1);

            if (ended < 0) {
                continue;
            }

            if (openedAt - firstShown >= 0) {
                moving.append(arrow(x(openedAt - firstShown), y(entry), side));
            }

            moving.append(draw("circle", { cx: one(x(ended)), cy: one(y(exit)), r: 4.5, fill: won ? "var(--good)" : "var(--bad)", stroke: "var(--surface)", "stroke-width": 2 }));
        }

        // The lines of the price: each ends in its name and in a tag with its value. Tags that
        // would lie on one another are spread apart.
        const over = [];
        const tags = [];
        const level = (from, at, colour, dash) => {
            const line = draw("line", { x1: one(from), x2: edge, y1: one(at), y2: one(at), stroke: colour, "stroke-width": 1.5 });

            if (dash) {
                line.setAttribute("stroke-dasharray", dash);
            }

            return line;
        };

        if (lines && typeof lines.entry === "number") {
            const from = clamp(x((lines.from ?? firstShown) - firstShown), left, zone - 12);

            over.push(level(from, y(lines.entry), "var(--ink-2)", ""));
            tags.push({ y: y(lines.entry), name: names.entry, value: number(lines.entry, places), fill: "var(--ink-2)", ink: "tg e" });

            if (typeof lines.stop === "number") {
                over.push(level(from, y(lines.stop), "var(--bad)", "5 4"));
                tags.push({ y: y(lines.stop), name: names.stop, value: number(lines.stop, places), fill: "var(--bad)", ink: "tg" });
            }

            if (typeof lines.target === "number") {
                over.push(level(from, y(lines.target), "var(--good)", "5 4"));
                tags.push({ y: y(lines.target), name: names.target, value: number(lines.target, places), fill: "var(--good)", ink: "tg" });
            }

            moving.append(arrow(from, y(lines.entry), lines.side ?? 1));
        }

        const lastPrice = Number(element.getAttribute("data-last")) || candles[candles.length - 1].candle[5];
        const lastAt = y(lastPrice);

        over.push(draw("line", { x1: left, x2: edge, y1: one(lastAt), y2: one(lastAt), stroke: "var(--accent)", opacity: ".5" }));
        tags.push({ y: lastAt, name: names.last, value: number(lastPrice, places), fill: "var(--accent-fill)", ink: "tg" });

        const least = top + 8;
        const most_ = top + tall + 4;

        tags.sort((a, b) => a.y - b.y);

        tags.forEach((tag, index) => {
            tag.y = clamp(tag.y, least, most_);

            if (index && tag.y - tags[index - 1].y < 17) {
                tag.y = tags[index - 1].y + 17;
            }
        });

        for (let index = tags.length - 1; index >= 0; index--) {
            const cap = index === tags.length - 1 ? most_ : tags[index + 1].y - 17;

            if (tags[index].y > cap) {
                tags[index].y = cap;
            }
        }

        for (const tag of tags) {
            over.push(
                draw("text", { class: "ll", x: edge - 4, y: one(tag.y + 3.8), "text-anchor": "end" }, tag.name ?? ""),
                draw("rect", { x: edge + 3, y: one(tag.y - 8), width: right - 4, height: 16, rx: 3, fill: tag.fill }),
                draw("text", { class: tag.ink, x: edge + 8, y: one(tag.y + 3.8) }, tag.value));
        }

        // The scale: a value of it is left out where a tag already sits.
        const under = [];
        const scale = niceStep((high - low) / 4.2);
        const scalePlaces = scale >= 1 ? 0 : places;

        for (let value = Math.ceil(low / scale) * scale; value < high; value += scale) {
            const at = y(value);

            under.push(draw("line", { x1: left, x2: edge, y1: one(at), y2: one(at), stroke: "var(--line)" }));

            if (tags.every(tag => Math.abs(tag.y - at) >= 13)) {
                under.push(draw("text", { x: edge + 8, y: one(at + 3.5) }, number(value, scalePlaces)));
            }
        }

        // What is read: a line through its candle, and its values beside it.
        const clipped = draw("g", { "clip-path": `url(#${this.id})` });
        const picked = this.read === null ? -1 : this.read - shift;

        if (picked >= 0 && picked < candles.length) {
            const { candle, forming } = candles[picked];
            const at = x(picked);

            head(this.tip, forming && names.forming ? `${candle[1]}, ${names.forming}` : candle[1]);
            row(this.tip, names.open ?? "", number(candle[2], places));
            row(this.tip, names.high ?? "", number(candle[3], places));
            row(this.tip, names.low ?? "", number(candle[4], places));
            row(this.tip, names.close ?? "", number(candle[5], places));
            row(this.tip, names.volume ?? "", `${compact.format(candle[6])} ${element.getAttribute("data-unit") ?? ""}`.trim());

            if (typeof candle[7] === "number") {
                row(this.tip, names.ema20 ?? "", number(candle[7], places), 1);
            }

            if (typeof candle[8] === "number") {
                row(this.tip, names.ema50 ?? "", number(candle[8], places), 2);
            }

            place(this.tip, at, edge);
            clipped.append(moving, draw("line", { x1: one(at), x2: one(at), y1: top, y2: height - bottom, stroke: "var(--muted)" }));
        } else {
            this.tip.hidden = true;
            clipped.append(moving);
        }

        // A candle that has just closed slides in from the right.
        const takes = timeOf("--candle-slide");
        const part = this.slid && takes ? clamp((performance.now() - this.slid) / takes, 0, 1) : 1;

        moving.setAttribute("transform", `translate(${one((1 - (1 - (1 - part) ** 3)) * step)},0)`);

        const frame = draw("clipPath", { id: this.id });
        const defs = draw("defs", {});

        frame.append(draw("rect", { x: left, y: 0, width: one(inner), height }));
        defs.append(frame);
        this.svg.replaceChildren(defs, ...under, clipped, ...over);
    }
}

// The equity after each closed trade.

class Equity extends Chart {
    constructor(element) {
        super(element);
        this.points = 1;
        this.from = 52;
        this.between = 1;
        this.drawn = false;
    }

    indexAt(x) {
        return clamp(Math.round((x - this.from) / this.between), 0, this.points - 1);
    }

    last() {
        return this.points - 1;
    }

    changed() {
        this.paint();
    }

    paint() {
        const element = this.element;
        const width = element.clientWidth;
        const height = element.clientHeight;

        if (!width || !height) {
            return;
        }

        this.name();

        const names = read(element, "data-names", {});
        const trades = read(element, "data-points", []);
        const capital = Number(element.getAttribute("data-capital")) || 0;
        const before = element.getAttribute("data-before") ?? "";
        const after = element.getAttribute("data-after") ?? "";
        const money = (value, places) => (value < 0 ? "−" : "") + before + number(Math.abs(value), places) + after;
        const now = element.hasAttribute("data-now") ? Number(element.getAttribute("data-now")) : null;

        // The capital that the agent began with, the equity after each trade, and the equity now.
        const values = [capital, ...trades.map(trade => trade[0])];

        if (now !== null && Number.isFinite(now)) {
            values.push(now);
        }

        const count = values.length;
        const left = 52;
        const right = 66;
        const top = 14;
        const bottom = 24;
        const inner = width - left - right;
        const tall = height - top - bottom;
        let low = Math.min(...values);
        let high = Math.max(...values);
        const pad = (high - low) * 0.12 || 10;

        low -= pad;
        high += pad;

        const y = value => top + (high - value) / (high - low) * tall;
        const x = index => left + (count > 1 ? index * inner / (count - 1) : 0);
        const edge = width - right;

        this.points = count;
        this.from = left;
        this.between = count > 1 ? inner / (count - 1) : 1;

        const parts = [];
        const scale = niceStep((high - low) / 3.2);

        for (let value = Math.ceil(low / scale) * scale; value < high; value += scale) {
            parts.push(
                draw("line", { x1: left, x2: edge, y1: one(y(value)), y2: one(y(value)), stroke: "var(--line)" }),
                draw("text", { x: left - 8, y: one(y(value) + 3.5), "text-anchor": "end" }, money(value, 0)));
        }

        const start = y(capital);

        parts.push(
            draw("line", { x1: left, x2: edge, y1: one(start), y2: one(start), stroke: "var(--line-2)", "stroke-width": 1.5 }),
            draw("text", { x: edge - 4, y: one(start + 13), "text-anchor": "end" }, names.capital ?? ""));

        const every = Math.max(1, Math.ceil((count - 1) / 6));

        for (let index = every; index < count - 1; index += every) {
            parts.push(draw("text", { x: one(x(index)), y: height - 6, "text-anchor": "middle" }, String(index)));
        }

        parts.push(draw("text", { x: left, y: height - 6 }, names.trades ?? ""));

        const path = values.map((value, index) => `${index ? "L" : "M"}${one(x(index))} ${one(y(value))}`).join("");
        const line = draw("path", { d: path, fill: "none", stroke: "var(--s1)", "stroke-width": 2, "stroke-linejoin": "round", "stroke-linecap": "round" });

        // The line draws itself once, as the chart is first shown.
        if (!this.drawn && moves()) {
            line.setAttribute("class", "draw");
            line.setAttribute("pathLength", "1");
        }

        this.drawn = true;

        const end = values[count - 1];

        parts.push(
            draw("path", { d: `${path}L${one(x(count - 1))} ${height - bottom}L${one(x(0))} ${height - bottom}Z`, fill: "var(--s1)", opacity: ".1" }),
            line,
            draw("circle", { cx: one(x(count - 1)), cy: one(y(end)), r: 4.5, fill: "var(--s1)", stroke: "var(--surface)", "stroke-width": 2 }),
            draw("text", { class: "nv", x: one(x(count - 1) + 9), y: one(y(end) + 4) }, money(end, 0)));

        if (this.read !== null && this.read < count) {
            const picked = this.read;
            const at = x(picked);
            const trade = picked > 0 ? trades[picked - 1] : null;
            const open = element.hasAttribute("data-open");

            parts.push(
                draw("line", { x1: one(at), x2: one(at), y1: top, y2: height - bottom, stroke: "var(--muted)" }),
                draw("circle", { cx: one(at), cy: one(y(values[picked])), r: 4.5, fill: "var(--s1)", stroke: "var(--surface)", "stroke-width": 2 }));

            head(this.tip, picked === 0
                ? names.start ?? ""
                : trade
                    ? (names.after ?? "").replace("{0}", String(picked))
                    : (open ? names.nowOpen : names.now) ?? "");
            row(this.tip, names.equity ?? "", money(values[picked], 2));

            if (trade) {
                if (typeof trade[1] === "number") {
                    row(this.tip, names.trade ?? "", (trade[1] > 0 ? "+" : "") + money(trade[1], 2));
                }

                if (typeof trade[2] === "number") {
                    row(this.tip, names.result ?? "", signed(trade[2], 2) + (names.r ?? ""));
                }
            }

            place(this.tip, at, edge);
        } else {
            this.tip.hidden = true;
        }

        this.svg.replaceChildren(...parts);
    }
}

// The charts of the page: each element that says it is one gets its chart, once.

const drawn = new WeakMap();
const kinds = { candles: Candles, equity: Equity };

const sizes = new ResizeObserver(entries => {
    for (const entry of entries) {
        drawn.get(entry.target)?.paint();
    }
});

function chartOf(element) {
    if (!drawn.has(element)) {
        const kind = kinds[element.getAttribute("data-chart")];

        if (!kind) {
            return null;
        }

        drawn.set(element, new kind(element));
        sizes.observe(element);
    }

    return drawn.get(element);
}

function look(within) {
    if (within.matches?.("[data-chart]")) {
        chartOf(within)?.changed();
    }

    for (const element of within.querySelectorAll?.("[data-chart]") ?? []) {
        chartOf(element)?.changed();
    }
}

new MutationObserver(records => {
    for (const record of records) {
        if (record.type === "attributes") {
            // What a chart shows has changed, or the theme has: its colours are the theme's.
            if (record.target === root) {
                look(root);
            } else if (record.target.hasAttribute?.("data-chart")) {
                chartOf(record.target)?.changed();
            }
        } else {
            for (const node of record.addedNodes) {
                if (node instanceof Element && !node.closest("svg")) {
                    look(node);
                }
            }
        }
    }
}).observe(root, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ["data-candles", "data-live", "data-lines", "data-marks", "data-last", "data-points", "data-now", "data-theme"],
});

look(root);
