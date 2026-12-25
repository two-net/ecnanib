// What Ecnanib's pages do in the browser. A page is whole without this: its
// times are then in UTC, and it shows what was known when it was loaded.
//
// - Local times (UI-003). The server writes every time in UTC, in one of
//   three shapes: those of `web::minute`, `web::second` and
//   `agents::midnight`. They are rewritten here in the time zone of the
//   browser, unless the account asks for UTC.
// - Live regions (UI-002). An element with `data-live` is kept current: the
//   open page is asked for again every few seconds, and the regions that
//   changed are put in.
// - What changed (ANI-001). A region that is put in is marked where it says
//   what the one before it did not: a line that is new, a value that
//   changed. The styles show it by a movement, unless motion is off.
// - Loading (ANI-003). A page that is on its way is told at the top of the
//   one that is still shown.
// - Prices, as they move. A page opens one stream of the service. What it
//   tells of a pair is put in the places that the page has for it, and what
//   a position and an agent are worth at that price is counted here.
// - What is opened in place: a link with `data-dialog` shows its page in a
//   dialog, and one with `data-swap` puts the regions of its page in the
//   open one. Both are links to a page of its own. One with `data-stays`
//   closes the dialog that it is in, and leads back on a page of its own.
// - The header says which screen is open, and its menu changes the theme.
// - The page of an agent draws its market with `static/terminal.js`.
//
// Nothing here writes markup from text: what is put into a page is either
// an element that the server rendered, or text. Nothing here moves anything
// either: it names what changed, and `static/app.css` holds every movement,
// with the rule for when there is none (ANI-005).
(() => {
  'use strict';

  // ---- Local times ----

  const MONTHS = [
    'January', 'February', 'March', 'April', 'May', 'June', 'July', 'August',
    'September', 'October', 'November', 'December',
  ];
  // "2026-12-23 11:42 UTC", "2026-12-23 11:42:05 UTC" and
  // "23 December 2026 at 11:42 UTC".
  const TIME = new RegExp(
    '\\b(\\d{4})-(\\d{2})-(\\d{2}) (\\d{2}):(\\d{2})(?::(\\d{2}))? UTC\\b'
      + '|\\b(\\d{1,2}) (' + MONTHS.join('|') + ') (\\d{4}) at (\\d{2}):(\\d{2}) UTC\\b',
    'g',
  );
  // What is written as it was: a prompt, what a model wrote, what a field
  // holds, and a time that is told already.
  const VERBATIM = 'script, style, textarea, select, pre, code, time[datetime], .said, .lesson';

  const utc = document.documentElement.dataset.times === 'utc';
  const clock = new Intl.DateTimeFormat('en', {
    year: 'numeric', month: '2-digit', day: '2-digit',
    hour: '2-digit', minute: '2-digit', second: '2-digit',
    hourCycle: 'h23', timeZoneName: 'short',
  });

  // The instant that a match of TIME names.
  function instant(found) {
    if (found[1] !== undefined) {
      const [year, month, day, hour, minute] = found.slice(1, 6).map(Number);
      return new Date(Date.UTC(year, month - 1, day, hour, minute, Number(found[6] || 0)));
    }
    const month = MONTHS.indexOf(found[8]);
    return new Date(Date.UTC(Number(found[9]), month, Number(found[7]), Number(found[10]), Number(found[11])));
  }

  // The same instant in the time zone of the browser, in the shape that the
  // server wrote it in, with the zone in place of "UTC".
  function local(at, found) {
    const part = {};
    for (const { type, value } of clock.formatToParts(at)) {
      part[type] = value;
    }
    if (found[1] === undefined) {
      const month = MONTHS[Number(part.month) - 1];
      return `${Number(part.day)} ${month} ${part.year} at ${part.hour}:${part.minute} ${part.timeZoneName}`;
    }
    const seconds = found[6] === undefined ? '' : `:${part.second}`;
    return `${part.year}-${part.month}-${part.day} ${part.hour}:${part.minute}${seconds} ${part.timeZoneName}`;
  }

  // The parts of an instant as the page tells times: in the time zone of the
  // browser, or in UTC.
  function local_time(milliseconds) {
    if (utc) {
      const [day, time] = new Date(milliseconds).toISOString().split('T');
      const [year, month, date] = day.split('-');
      const [hour, minute, second] = time.slice(0, 8).split(':');
      return { year, month, day: date, hour, minute, second };
    }
    const parts = clock.formatToParts(new Date(milliseconds));
    return Object.fromEntries(parts.map(({ type, value }) => [type, value]));
  }

  // Says of `element` which instant it tells, and what the server wrote.
  function tells(element, at, written) {
    element.dateTime = at.toISOString();
    element.title = written;
  }

  // Rewrites the times of one piece of text.
  function rewrite(node) {
    const text = node.data;
    const parent = node.parentElement;
    // A drawing has no element for a time: what it says of one is text.
    if (parent.closest('svg')) {
      node.data = text.replace(TIME, (...found) => local(instant(found), found));
      return;
    }
    const pieces = [];
    let from = 0;
    TIME.lastIndex = 0;
    for (let found = TIME.exec(text); found; found = TIME.exec(text)) {
      const at = instant(found);
      if (Number.isNaN(at.getTime())) {
        continue;
      }
      // A time that the page marks as one already is told in its place.
      if (parent.localName === 'time') {
        if (found[0] === text.trim()) {
          tells(parent, at, found[0]);
          node.data = local(at, found);
        }
        return;
      }
      const time = document.createElement('time');
      tells(time, at, found[0]);
      time.textContent = local(at, found);
      pieces.push(text.slice(from, found.index), time);
      from = found.index + found[0].length;
    }
    if (pieces.length > 0) {
      node.replaceWith(...pieces, text.slice(from));
    }
  }

  // Rewrites every time within `root` in the time zone of the browser.
  function localize(root) {
    if (utc) {
      return;
    }
    const texts = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const found = [];
    for (let node = texts.nextNode(); node; node = texts.nextNode()) {
      if (node.data.includes(' UTC') && !node.parentElement.closest(VERBATIM)) {
        found.push(node);
      }
    }
    found.forEach(rewrite);
  }

  // ---- Live regions ----

  const EVERY = 5000;
  // After three answers in a row that were none.
  const SLOWLY = 30000;
  const NO_TAG = '"-"';

  // What the server last wrote of each region, by its name.
  const seen = new Map();
  const live = document.querySelector('main [data-live]') !== null;
  const source = document.querySelector('[data-live-src]');
  // The page that is asked for: the open one, or the one that it is a view
  // of. What was put in its place by a link is asked for from then on.
  let address = source ? source.dataset.liveSrc : location.href;
  let tag = NO_TAG;
  let failures = 0;
  let asking = false;
  let again = false;
  let waiting = 0;

  // Whether the user is at work within `region`: it is then left as it is.
  // They are while they fill in a field of it, and while they have marked
  // text of it.
  function busy(region) {
    const focused = document.activeElement;
    if (focused && region.contains(focused) && focused.matches('input, select, textarea')) {
      return true;
    }
    const selected = getSelection();
    return selected !== null && !selected.isCollapsed && selected.containsNode(region, true);
  }

  // What tells a link, a button or a table that scrolls from the others of
  // its region: what it is, where it leads and what it says.
  function told_by(element) {
    const form = element.closest('form');
    return [
      element.localName,
      element.getAttribute('href') || '',
      form ? form.getAttribute('action') || '' : '',
      element.getAttribute('aria-label') || '',
      element.textContent.trim(),
    ].join('\n');
  }

  // ---- What changed ----

  // A line that the server gave a key: an agent, a decision, an order, a
  // trade, a notification, a role of the team, a candle. The key tells it
  // from the other lines of its region, whatever it says.
  const LINES = '[data-key]';
  // What a region says in one place: a figure, a state, a mode, a count.
  const VALUES = 'dd, td, .state, .mode, .count, .figure, .came';
  // What the market says there, which changes all the time: it is no change
  // of what the server wrote.
  const MOVING = '[data-show], [data-until], [data-sum], [data-mark]';
  // How long a mark stays: longer than any movement that shows it.
  const MARKED = 1000;

  function said(element) {
    let text = element.textContent;
    if (element.matches(MOVING) || element.querySelector(MOVING)) {
      const still = element.cloneNode(true);
      still.querySelectorAll(MOVING).forEach((moving) => moving.remove());
      text = element.matches(MOVING) ? '' : still.textContent;
    }
    return text.replace(/\s+/g, ' ').trim();
  }

  // The values of `within` itself: those of no line within it.
  function values(within) {
    return [...within.querySelectorAll(VALUES)].filter((value) => {
      const line = value.closest(LINES);
      return line === within || !line || !within.contains(line);
    });
  }

  // Marks each of `now` that says what its like in `was` did not.
  function compare(was, now) {
    if (was.length === now.length) {
      now.forEach((value, nth) => {
        if (said(value) !== said(was[nth])) {
          value.dataset.changed = '';
        }
      });
      return;
    }
    // One came or went, so none has its like: what was not said before.
    const known = new Set(was.map(said));
    for (const value of now) {
      if (!known.has(said(value))) {
        value.dataset.changed = '';
      }
    }
  }

  // Marks in `fresh` what `shown` did not say: a line that is new with
  // `data-arrived`, and a value that changed with `data-changed`. A page
  // that is loaded is marked nowhere: nothing of it changed.
  function mark(shown, fresh) {
    const before = new Map();
    for (const line of shown.querySelectorAll(LINES)) {
      before.set(line.dataset.key, line);
    }
    for (const line of fresh.querySelectorAll(LINES)) {
      const was = before.get(line.dataset.key);
      if (was) {
        compare(values(was), values(line));
      } else {
        line.dataset.arrived = '';
      }
    }
    compare(values(shown), values(fresh));
    // The smallest that changed: a state within a cell, and not the cell.
    for (const value of fresh.querySelectorAll('[data-changed]')) {
      if (value.querySelector('[data-changed]')) {
        delete value.dataset.changed;
      }
    }
    // A mark is of the moment: what is opened or shown later does not move.
    setTimeout(() => {
      for (const marked of fresh.querySelectorAll('[data-arrived], [data-changed]')) {
        delete marked.dataset.arrived;
        delete marked.dataset.changed;
      }
    }, MARKED);
  }

  // Puts `fresh` in the place of `shown`. A table stays scrolled to where it
  // was, what was opened stays open, and the keyboard stays where it was:
  // on the same link or button if it is still there, and never on another.
  function swap(shown, fresh) {
    const scrolled = [...shown.querySelectorAll('.scroll, .tabs')].map((part) => part.scrollLeft);
    const opened = [...shown.querySelectorAll('details')].map((details) => details.open);
    const focused = shown.contains(document.activeElement) ? document.activeElement : null;
    const sought = focused && told_by(focused);
    const next = document.importNode(fresh, true);
    localize(next);
    mark(shown, next);
    shown.replaceWith(next);
    price_all(next);
    count_down();
    next.querySelectorAll('.scroll, .tabs').forEach((part, nth) => {
      part.scrollLeft = scrolled[nth] || 0;
    });
    next.querySelectorAll('details').forEach((details, nth) => {
      details.open = opened[nth] || details.open;
    });
    if (focused) {
      const again = [...next.querySelectorAll(focused.localName)]
        .find((element) => told_by(element) === sought);
      if (!again) {
        // The region itself: the next key press goes on from its start.
        next.tabIndex = -1;
      }
      (again || next).focus({ preventScroll: true });
    }
  }

  // The document that `response` holds. Null where there is none to show:
  // the session has ended, and the page itself leads to where to sign in.
  async function read(response) {
    if (response.redirected) {
      location.reload();
      return null;
    }
    const type = response.headers.get('content-type') || '';
    if (!response.ok || !type.startsWith('text/html')) {
      throw new Error(`answered ${response.status}`);
    }
    return new DOMParser().parseFromString(await response.text(), 'text/html');
  }

  // Puts in the regions of `page` that are not as they are shown. Answers
  // whether one was left as it is, because the user is at work in it.
  function take(page) {
    let held = false;
    for (const fresh of page.querySelectorAll('[data-live]')) {
      const name = fresh.dataset.live;
      const written = fresh.outerHTML;
      if (seen.get(name) === written) {
        continue;
      }
      const shown = [...document.querySelectorAll('[data-live]')]
        .find((region) => region.dataset.live === name);
      if (!shown) {
        continue;
      }
      if (busy(shown)) {
        held = true;
        continue;
      }
      swap(shown, fresh);
      seen.set(name, written);
    }
    document.dispatchEvent(new CustomEvent('taken'));
    return held;
  }

  // Asks for the page again, and puts in the regions that changed.
  async function refresh() {
    const asked = address;
    const response = await fetch(asked, {
      headers: { 'If-None-Match': tag },
      credentials: 'same-origin',
      cache: 'no-store',
    });
    if (response.status === 304) {
      return;
    }
    const page = await read(response);
    // Another view was opened while this one was on its way.
    if (!page || asked !== address) {
      return;
    }
    // A region that was left as it is is asked for again: the page is not
    // as the server wrote it yet.
    tag = take(page) ? NO_TAG : response.headers.get('etag') || NO_TAG;
  }

  // Tells below the page whether it still updates.
  function tell(updating) {
    const updates = document.getElementById('live');
    const stalled = document.getElementById('stalled');
    if (!updates || !stalled) {
      return;
    }
    updates.hidden = !updating;
    stalled.textContent = updating
      ? ''
      : 'Not updating: the service does not answer. This page shows what it last knew.';
  }

  function soon(after) {
    clearTimeout(waiting);
    waiting = setTimeout(tick, after);
  }

  async function tick() {
    // A page that nobody looks at asks nothing. It asks when it is shown.
    if (document.hidden) {
      return;
    }
    // Something changed while the page was on its way: it may be older.
    if (asking) {
      again = true;
      return;
    }
    asking = true;
    try {
      await refresh();
      failures = 0;
      tell(true);
    } catch {
      failures += 1;
      if (failures >= 3) {
        tell(false);
      }
    } finally {
      asking = false;
    }
    soon(again ? 0 : failures >= 3 ? SLOWLY : EVERY);
    again = false;
  }

  // ---- Numbers ----

  const MINUS = '\u2212';
  const NOTHING = '\u2014';

  // `number` with `decimals` places, and its thousands apart.
  function grouped(number, decimals) {
    const [whole, part] = Math.abs(number).toFixed(decimals).split('.');
    const digits = whole.replace(/\B(?=(\d{3})+$)/g, ',');
    const negative = number < 0 && Number(Math.abs(number).toFixed(decimals)) !== 0;
    return `${negative ? MINUS : ''}${digits}${part ? `.${part}` : ''}`;
  }

  // With its sign, whichever it is.
  function signed(number, decimals) {
    return `${number > 0 ? '+' : ''}${grouped(number, decimals)}`;
  }

  // What a volume of `number` is told in: how many of it, and its letter.
  function unit_for(number) {
    const units = [[1e9, 1e9, 'B'], [1e6, 1e6, 'M'], [1e4, 1e3, 'K']];
    const [, size, letter] = units.find(([from]) => Math.abs(number) >= from) || [0, 1, ''];
    return [size, letter];
  }

  // A volume, in as few figures as tell it.
  function compact(number) {
    const [size, letter] = unit_for(number);
    return `${grouped(number / size, !letter && Math.abs(number) >= 100 ? 0 : 2)}${letter}`;
  }

  // The volumes along an axis, from 0 up and one step apart: all in the unit
  // of the highest, and with as many decimals as the step takes.
  function scale_of(volumes) {
    const [size, letter] = unit_for(volumes.at(-1));
    const step = (volumes[1] - volumes[0]) / size;
    const decimals = Math.max(0, -Math.floor(Math.log10(step) + 1e-9));
    return volumes.map((volume) => `${grouped(volume / size, decimals)}${letter}`);
  }

  const places = (text) => (text.includes('.') ? text.length - text.indexOf('.') - 1 : 0);

  function say(element, text) {
    if (element.textContent !== text) {
      element.textContent = text;
    }
  }

  // Green for what is above nothing and red for what is below, next to the
  // sign that tells it.
  function tone(element, number) {
    element.classList.toggle('rise', number > 0);
    element.classList.toggle('fall', number < 0);
  }

  // ---- Prices ----

  // The last that the market said of each pair, by its name on a page:
  // "spot:BTCUSDT".
  const tickers = new Map();

  function ticked(told) {
    const before = tickers.get(told.of);
    const last = Number(told.last);
    // A price is told in the steps of its pair: as many places as any of
    // its prices was told with.
    const seen_places = Math.max(before ? before.decimals : 0, ...[told.last, told.high, told.low].map(places));
    const change = Number(told.change);
    tickers.set(told.of, {
      last,
      change,
      percent: Number(told.percent),
      high: Number(told.high),
      low: Number(told.low),
      volume: Number(told.volume),
      quote: Number(told.quote),
      decimals: Math.max(seen_places, last >= 1 ? 2 : 4),
      // Which way it last went, and whether it moved just now.
      up: before && before.last !== last ? last > before.last : before ? before.up : change >= 0,
      moved: before !== undefined && before.last !== last,
    });
    for (const place of document.querySelectorAll('[data-of]')) {
      if (place.dataset.of === told.of) {
        price(place, true);
      }
    }
    totals();
  }

  // What an agent has made at `last`, from what the server wrote of it: what
  // it made for good, and its open position. Null while that is not known.
  function made(place, last) {
    const { realized, side, quantity, entry } = place.dataset;
    if (realized === undefined) {
      return null;
    }
    if (side === undefined) {
      return { open: null, all: Number(realized) };
    }
    if (last === undefined) {
      return null;
    }
    const open = Number(quantity) * (last - Number(entry)) * (side === 'long' ? 1 : -1);
    return { open, all: Number(realized) + open };
  }

  // Puts what is known of the pair of `place` in the places that it has.
  function price(place, now) {
    const ticker = tickers.get(place.dataset.of);
    const worth = made(place, ticker && ticker.last);
    const allocated = Number(place.dataset.allocated);
    // How many decimal places an amount takes here: `web::places_of`.
    const fine = Number(place.dataset.fine || 2);
    for (const part of place.querySelectorAll('[data-show]')) {
      if (part.closest('[data-of]') !== place) {
        continue;
      }
      const shown = part.dataset.show;
      if (ticker) {
        if (shown === 'last') {
          say(part, grouped(ticker.last, ticker.decimals));
          tone(part, ticker.up ? 1 : -1);
          if (now && ticker.moved) {
            const way = ticker.up ? 'rise' : 'fall';
            part.dataset.tick = part.dataset.tick === way ? `${way}-again` : way;
          }
        } else if (shown === 'percent') {
          say(part, `${signed(ticker.percent, 2)}%`);
          tone(part, ticker.percent);
        } else if (shown === 'change') {
          say(part, `${signed(ticker.change, ticker.decimals)} ${signed(ticker.percent, 2)}%`);
          tone(part, ticker.change);
        } else if (shown === 'high' || shown === 'low') {
          say(part, grouped(ticker[shown], ticker.decimals));
        } else if (shown === 'volume' || shown === 'quote') {
          say(part, compact(ticker[shown]));
        }
      }
      if (!worth) {
        continue;
      }
      if (shown === 'open' && worth.open !== null) {
        say(part, signed(worth.open, fine));
        tone(part, worth.open);
      } else if (shown === 'return' && worth.open !== null && Number(place.dataset.tied) > 0) {
        say(part, `(${signed((worth.open / Number(place.dataset.tied)) * 100, 2)}%)`);
        tone(part, worth.open);
      } else if (shown === 'made') {
        say(part, signed(worth.all, fine));
        tone(part, worth.all);
      } else if (shown === 'share' && allocated > 0) {
        say(part, `${signed((worth.all / allocated) * 100, 2)}%`);
        tone(part, worth.all);
      } else if (shown === 'trend') {
        trend(part, worth.all);
      }
    }
  }

  // The line of what an agent had made at its last cycles, up to `now`.
  // `web::agents::Trend` draws the same without the last point.
  function trend(drawing, now) {
    const points = drawing.dataset.points ? drawing.dataset.points.split(' ').map(Number) : [];
    points.push(now);
    if (points.length < 2) {
      return;
    }
    const { width, height } = drawing.viewBox.baseVal;
    const [low, high] = [Math.min(...points), Math.max(...points)];
    const across = (nth) => (2 + (nth * (width - 8)) / (points.length - 1)).toFixed(1);
    const up = (point) => (5 + ((high - point) / (high - low || 1)) * (height - 10)).toFixed(1);
    const line = points.map((point, nth) => `${across(nth)},${up(point)}`).join(' ');
    const end = across(points.length - 1);
    drawing.querySelector('.line').setAttribute('points', line);
    drawing.querySelector('.under').setAttribute('points', `2,${height} ${line} ${end},${height}`);
    const dot = drawing.querySelector('.now');
    dot.setAttribute('cx', end);
    dot.setAttribute('cy', up(now));
    drawing.classList.toggle('falls', now < 0);
  }

  // What the agents of one mode are worth together, in one asset (UI-004).
  // One that cannot be told keeps the whole from being told.
  function totals() {
    for (const total of document.querySelectorAll('[data-total]')) {
      const agents = [...document.querySelectorAll('[data-in]')]
        .filter((agent) => agent.dataset.in === total.dataset.total);
      let [allocated, all] = [0, 0];
      for (const agent of agents) {
        const ticker = tickers.get(agent.dataset.of);
        const worth = made(agent, ticker && ticker.last);
        allocated += Number(agent.dataset.allocated);
        all = worth && all !== null ? all + worth.all : null;
      }
      const cost = total.dataset.cost === undefined ? null : Number(total.dataset.cost);
      const fine = Number(total.dataset.fine || 2);
      for (const part of total.querySelectorAll('[data-sum]')) {
        const shown = part.dataset.sum;
        if (all === null || (shown === 'after' && cost === null)) {
          continue;
        }
        if (shown === 'worth') {
          say(part, grouped(allocated + all, fine));
        } else if (shown === 'made') {
          const share = allocated > 0 ? ` (${signed((all / allocated) * 100, 2)}%)` : '';
          say(part, `${signed(all, fine)}${share}`);
          tone(part, all);
        } else if (shown === 'after') {
          say(part, signed(all - cost, fine));
          tone(part, all - cost);
        }
      }
    }
  }

  // Everything within `root` that shows a price.
  function price_all(root) {
    const places = [...root.querySelectorAll('[data-of]')];
    if (root instanceof Element && root.matches('[data-of]')) {
      places.push(root);
    }
    places.forEach((place) => price(place, false));
    totals();
  }

  // ---- Time that is left ----

  let counting = 0;

  // How long it is until `at`, in the two largest parts of it.
  function left(at) {
    const seconds = Math.max(0, Math.round((at - Date.now()) / 1000));
    const [hours, minutes] = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60];
    if (hours > 0) {
      return `${hours} h ${minutes} min`;
    }
    return minutes > 0 ? `${minutes} min ${seconds % 60} s` : `${seconds} s`;
  }

  function count_down() {
    clearTimeout(counting);
    const places = document.querySelectorAll('[data-until]');
    for (const place of places) {
      const at = Number(place.dataset.until);
      say(place, at > Date.now() ? `in ${left(at)}` : 'now');
    }
    if (places.length > 0 && !document.hidden) {
      counting = setTimeout(count_down, 1000);
    }
  }

  // ---- What the service tells ----

  // What `standing` says in words: whether a price is the one of now.
  const STANDING = {
    opening: 'Connecting to the market',
    live: 'Live prices',
    lost: 'Not current: the market does not answer',
    gone: 'Not current: Ecnanib does not answer',
  };
  // After a stream was refused: too many are open, or the service is busy.
  const OPEN_AGAIN = 30000;

  function stands(is) {
    for (const place of document.querySelectorAll('[data-standing]')) {
      place.dataset.is = is === 'gone' ? 'lost' : is;
      say(place, STANDING[is]);
    }
  }

  // What is done with each event of a stream. The page of an agent adds
  // what it draws.
  const told = {
    ticker: ticked,
    standing: ({ is }) => stands(is),
    changed: () => soon(0),
    notice: ({ written }) => {
      soon(0);
      if (written) {
        toast(written);
      }
    },
  };
  let following = (document.body.dataset.stream || '').split(' ').filter(Boolean);
  let streams = [];
  let opening = 0;

  function close_streams() {
    clearTimeout(opening);
    streams.forEach((stream) => stream.close());
    streams = [];
  }

  // A page that nobody looks at follows nothing.
  function open_streams() {
    close_streams();
    if (document.hidden) {
      return;
    }
    for (const from of following) {
      const stream = new EventSource(from);
      for (const [name, act] of Object.entries(told)) {
        stream.addEventListener(name, (event) => act(JSON.parse(event.data)));
      }
      stream.addEventListener('error', () => {
        stands('gone');
        // The browser opens one again that broke off, and none that was
        // refused.
        if (stream.readyState === EventSource.CLOSED) {
          clearTimeout(opening);
          opening = setTimeout(open_streams, OPEN_AGAIN);
        }
      });
      streams.push(stream);
    }
  }

  // Follows `from` in place of what is followed.
  function follow(from) {
    following = [from];
    open_streams();
  }

  // ---- What is told over a page ----

  const TOAST = 10000;

  // A notification that was written while the page is open. It is on the
  // Notifications page as well, so that nobody has to be quick.
  function toast({ kind, message, link }) {
    const [toasts, model] = [document.getElementById('toasts'), document.getElementById('toast')];
    if (!toasts || !model) {
      return;
    }
    const shown = model.content.firstElementChild.cloneNode(true);
    shown.querySelector('b').textContent = kind;
    shown.querySelector('p span').textContent = message;
    if (link) {
      const leads = shown.querySelector('a');
      leads.href = link;
      leads.hidden = false;
    }
    const gone = () => {
      if (shown.matches(':hover, :focus-within')) {
        setTimeout(gone, TOAST);
      } else {
        shown.remove();
      }
    };
    shown.querySelector('button').addEventListener('click', () => shown.remove());
    toasts.append(shown);
    localize(shown);
    setTimeout(gone, TOAST);
  }

  // ---- What is opened in place ----

  const dialog = document.getElementById('dialog');

  // Names the parts of `content` anew, so that none has the name of a part
  // of the page under it.
  function rename(content) {
    for (const part of content.querySelectorAll('[id]')) {
      part.id = `dialog-${part.id}`;
    }
    for (const name of ['for', 'aria-labelledby', 'aria-describedby', 'list']) {
      for (const part of content.querySelectorAll(`[${name}]`)) {
        const names = part.getAttribute(name).split(' ');
        part.setAttribute(name, names.map((id) => `dialog-${id}`).join(' '));
      }
    }
    for (const part of content.querySelectorAll('[data-live]')) {
      delete part.dataset.live;
    }
  }

  // Shows the page that `link` leads to over the open one.
  async function show(link) {
    const page = await read(await fetch(link.href, { credentials: 'same-origin', cache: 'no-store' }));
    if (!page) {
      return;
    }
    const content = document.importNode(page.querySelector('main'), true);
    const title = content.querySelector('h1');
    rename(content);
    localize(content);
    document.getElementById('dialog-title').textContent = title.textContent;
    title.remove();
    content.querySelectorAll('.back').forEach((back) => back.remove());
    // The dialog tells the title: a heading that held no more leaves no gap.
    content.querySelectorAll('.head').forEach((head) => head.childElementCount || head.remove());
    document.getElementById('dialog-page').href = link.href;
    const within = dialog.querySelector('.within');
    within.replaceChildren(...content.children);
    if (!dialog.open) {
      dialog.showModal();
    }
    dialog.scrollTop = 0;
    const part = link.hash && document.getElementById(`dialog-${link.hash.slice(1)}`);
    if (part) {
      part.scrollIntoView({ block: 'center' });
    }
  }

  // Leaves the open page as it is: a link that keeps things as they are leads
  // back to the page that is under its dialog.
  async function stay() {
    dialog.close();
  }

  // Puts the regions of the page that `link` leads to in the open one. The
  // address says so, and it is what is kept current from then on.
  async function turn(link) {
    const to = link.href;
    const response = await fetch(to, { credentials: 'same-origin', cache: 'no-store' });
    const page = await read(response);
    if (!page) {
      return;
    }
    address = to;
    tag = NO_TAG;
    history.replaceState(null, '', to);
    take(page);
    show_tab();
    soon(EVERY);
  }

  // How `link` is followed on the open page. Nothing for one that leads to
  // another.
  function way_of(link) {
    if (dialog && link.matches('[data-dialog]')) {
      return show;
    }
    if (dialog && link.matches('[data-stays]') && dialog.contains(link)) {
      return stay;
    }
    return link.matches('[data-swap]') ? turn : null;
  }

  // ---- Loading ----

  const root = document.documentElement;
  // A page that comes at once is not told to be on its way.
  const SOON = 150;
  // A page that never comes: the user stopped it, or it was a file.
  const GIVEN_UP = 10000;
  let leaving = 0;
  let given_up = 0;

  // The page that was asked for is here, or will not come.
  function arrived() {
    clearTimeout(leaving);
    clearTimeout(given_up);
    delete root.dataset.loading;
    for (const pressed of document.querySelectorAll('[aria-busy]')) {
      pressed.removeAttribute('aria-busy');
    }
  }

  // Another page is on its way. This one stays as it is, and takes every
  // click and key: only the line at its top says so.
  function leave() {
    arrived();
    leaving = setTimeout(() => {
      root.dataset.loading = '';
    }, SOON);
    given_up = setTimeout(arrived, GIVEN_UP);
  }

  // Whether following `link` loads another page into this window.
  function leads_away(link, event) {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return false;
    }
    if (link.hasAttribute('download') || (link.target && link.target !== '_self')) {
      return false;
    }
    if (link.origin !== location.origin) {
      return false;
    }
    // A place on the page that is open.
    const here = link.pathname === location.pathname && link.search === location.search;
    return !(here && link.hash);
  }

  // ---- The page ----

  // Which screen is open, in the header.
  function mark_screen() {
    let current = null;
    for (const link of document.querySelectorAll('.top nav a[href], .top .icon[href]')) {
      const to = link.getAttribute('href');
      const within = location.pathname === to || location.pathname.startsWith(`${to}/`);
      if (within && (!current || to.length > current.getAttribute('href').length)) {
        current = link;
      }
    }
    if (current) {
      current.setAttribute('aria-current', 'page');
      current.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    }
  }

  // Where tabs have no room for all of them, the open one is in sight.
  function show_tab() {
    for (const tabs of document.querySelectorAll('.tabs')) {
      const current = tabs.querySelector('[aria-current]');
      if (current) {
        const [around, tab] = [tabs, current].map((part) => part.getBoundingClientRect());
        tabs.scrollLeft += tab.left - around.left - (around.width - tab.width) / 2;
      }
    }
  }

  // Before a time is rewritten: a region is compared as the server wrote it.
  for (const region of document.querySelectorAll('[data-live]')) {
    seen.set(region.dataset.live, region.outerHTML);
  }

  localize(document.body);
  if (!utc) {
    document.title = document.title.replace(TIME, (...found) => local(instant(found), found));
    const zone = document.getElementById('zone');
    if (zone) {
      const name = clock.resolvedOptions().timeZone;
      zone.textContent = `Times are in your local time zone, ${name}.`;
    }
  }
  mark_screen();
  show_tab();

  document.addEventListener('click', (event) => {
    const target = event.target instanceof Element ? event.target : null;
    // A menu is closed by a click next to it.
    for (const menu of document.querySelectorAll('.pop[open]')) {
      if (!menu.contains(target)) {
        menu.open = false;
      }
    }
    const link = target && target.closest('a[href]');
    if (!link || event.defaultPrevented || !leads_away(link, event)) {
      return;
    }
    leave();
    const open = way_of(link);
    if (open) {
      event.preventDefault();
      // What cannot be opened in place is a page of its own.
      open(link).then(arrived, () => location.assign(link.href));
    }
  });
  document.addEventListener('keydown', (event) => {
    const menu = event.key === 'Escape' && document.querySelector('.pop[open]');
    if (menu) {
      menu.open = false;
      menu.querySelector('summary').focus();
    }
  });
  document.addEventListener('submit', (event) => {
    // One that closes a dialog leads nowhere.
    if (event.defaultPrevented || event.target.method === 'dialog') {
      return;
    }
    leave();
    if (event.submitter) {
      event.submitter.setAttribute('aria-busy', 'true');
    }
  });
  // Also a page that the browser kept, and shows again.
  addEventListener('pageshow', arrived);

  // ---- The theme ----

  const displays = document.querySelectorAll('form[action="/settings/display"]');
  // As long as the colors take to change.
  const TURNING = 300;

  // THM-001, ANI-005: what is chosen in the header or on Settings is kept
  // with the account, and the open page is shown so at once.
  async function choose(form) {
    const chosen = new URLSearchParams(new FormData(form));
    const response = await fetch(form.action, { method: 'POST', body: chosen, credentials: 'same-origin' });
    if (!response.ok) {
      throw new Error(`answered ${response.status}`);
    }
    const theme = chosen.get('theme');
    root.dataset.turning = '';
    setTimeout(() => delete root.dataset.turning, TURNING);
    if (theme === 'system') {
      delete root.dataset.theme;
    } else {
      root.dataset.theme = theme;
    }
    document.querySelector('meta[name="color-scheme"]').content = theme === 'system' ? 'light dark' : theme;
    if (chosen.get('motion') === 'off') {
      root.dataset.motion = 'off';
    } else {
      delete root.dataset.motion;
    }
    for (const other of displays) {
      for (const [name, value] of chosen) {
        other.elements[name].value = value;
      }
    }
    const kept = document.getElementById('kept');
    if (kept) {
      say(kept, 'Saved.');
    }
    document.dispatchEvent(new CustomEvent('taken'));
    // Every time on the page is written anew.
    if ((chosen.get('times') === 'utc') !== utc) {
      location.reload();
    }
  }

  for (const form of displays) {
    // Where it is not kept, the form is sent as a form: the page that
    // answers says why.
    form.addEventListener('change', () => choose(form).catch(() => form.requestSubmit()));
  }

  // ---- Amounts that are hidden ----

  const VEILED = 'ecnanib-amounts-hidden';

  function veil(hidden) {
    if (hidden) {
      root.dataset.veiled = '';
    } else {
      delete root.dataset.veiled;
    }
    for (const button of document.querySelectorAll('[data-veil]')) {
      button.setAttribute('aria-pressed', String(hidden));
    }
  }

  // The browser remembers it, and tells it to nobody. One that remembers
  // nothing shows the amounts of every page that is opened.
  function remembered(hidden) {
    try {
      if (hidden === undefined) {
        return localStorage.getItem(VEILED) !== null;
      }
      if (hidden) {
        localStorage.setItem(VEILED, '');
      } else {
        localStorage.removeItem(VEILED);
      }
    } catch {
      // It is as it was asked for on this page.
    }
    return Boolean(hidden);
  }

  veil(remembered());
  // Until here, no amount that may be hidden was drawn.
  root.dataset.ready = '';
  document.addEventListener('taken', () => veil(root.dataset.veiled !== undefined));
  document.addEventListener('click', (event) => {
    if (event.target instanceof Element && event.target.closest('[data-veil]')) {
      veil(remembered(root.dataset.veiled === undefined));
    }
  });

  // ---- The form of an agent ----

  const agent_form = document.querySelector('[data-agent-form]');

  const market_of = (form) => new FormData(form).get('market_type');

  // The field of the pair as it is typed, and the list that takes its place.
  // The list holds what the chosen market trades, by the asset that a pair is
  // paid in. Where that cannot be read the pair is typed. The service checks
  // the pair that is sent, whichever way it was chosen.
  const typed_pair = agent_form && agent_form.querySelector('#pair');
  const listed_pairs = document.createElement('select');

  function pair_field() {
    return listed_pairs.isConnected ? listed_pairs : typed_pair;
  }

  // The capital is counted in the asset that the pair is paid in. Only the
  // list knows it: of a pair that is typed anew, none is told.
  function tell_asset() {
    if (pair_field() === typed_pair && typed_pair.value === typed_pair.defaultValue) {
      return;
    }
    const chosen = pair_field() === listed_pairs && listed_pairs.selectedOptions[0];
    const group = chosen && chosen.closest('optgroup');
    say(agent_form.querySelector('#allocated_capital_unit'), group ? group.label : '');
  }

  function type_pair() {
    if (listed_pairs.isConnected) {
      typed_pair.value = listed_pairs.value;
      listed_pairs.replaceWith(typed_pair);
    }
    tell_asset();
  }

  // `switched` says that the user chose another market. A pair that it does
  // not trade is then no choice any more. One that the form came with is
  // kept as it is, and the service says what is wrong with it.
  async function offer_pairs(market, switched) {
    if (typed_pair.readOnly) {
      return;
    }
    const response = await fetch(`/pairs/${market}`, { credentials: 'same-origin' });
    const groups = response.ok ? await response.json() : null;
    if (market_of(agent_form) !== market) {
      return;
    }
    if (!groups) {
      type_pair();
      return;
    }
    const before = pair_field();
    const chosen = before.value.trim().toUpperCase();
    const lists = groups.map(({ asset, pairs }) => {
      const group = document.createElement('optgroup');
      group.label = asset;
      group.append(...pairs.map((pair) => new Option(pair, pair)));
      return group;
    });
    let taken = chosen;
    if (!groups.some(({ pairs }) => pairs.includes(chosen))) {
      taken = switched ? '' : chosen;
      lists.unshift(new Option(taken || 'Choose a pair', taken));
    }
    listed_pairs.replaceChildren(...lists);
    listed_pairs.value = taken;
    if (before === typed_pair) {
      const held = document.activeElement === typed_pair;
      typed_pair.replaceWith(listed_pairs);
      if (held) {
        listed_pairs.focus();
      }
    }
    tell_asset();
  }

  // A field that is out of sight, because it is only for another market,
  // must not keep the form from being sent.
  function choose_market(switched) {
    for (const field of agent_form.querySelectorAll('[data-only] [name]')) {
      if (field.offsetParent === null && !field.checkValidity()) {
        field.value = field.defaultValue;
      }
    }
    offer_pairs(market_of(agent_form), switched).catch(type_pair);
  }

  // A model is chosen in two steps: its provider, then the model. The
  // groups of the list are the providers. While no model is chosen, the
  // list may name the provider to set out with: the model is then still to
  // choose.
  function by_provider(models) {
    const groups = [...models.querySelectorAll('optgroup')];
    const chosen = models.selectedOptions[0];
    const providers = document.createElement('select');
    providers.required = true;
    providers.setAttribute('aria-label', `${models.dataset.byProvider}, provider`);
    providers.append(new Option('Choose a provider', ''), ...groups.map((group) => new Option(group.label)));
    const none = models.options[0];
    const show = (label, value) => {
      const group = groups.find((one) => one.label === label);
      models.replaceChildren(none, ...(group ? group.children : []));
      models.disabled = !group;
      models.value = value;
    };
    // The options are moved, and not made anew: each keeps its group here.
    const held = new Map(groups.map((group) => [group.label, [...group.children]]));
    groups.forEach((group, nth) => {
      groups[nth] = { label: group.label, children: held.get(group.label) };
    });
    const named = groups.find((group) => group.label.split(' \u00b7 ')[0] === models.dataset.provider);
    providers.value = chosen && chosen.parentElement.label ? chosen.parentElement.label : (named ? named.label : '');
    show(providers.value, models.value);
    // Another provider: which of its models is the user's to choose.
    providers.addEventListener('change', () => {
      show(providers.value, '');
      shared();
    });
    models.before(providers);
    return providers;
  }

  let chosen_providers = [];

  // TEAM-008: says at once where one provider holds more than one role.
  function shared() {
    const names = chosen_providers.map((select) => select.value.split(' \u00b7 ')[0]).filter(Boolean);
    const twice = [...new Set(names.filter((name, nth) => names.indexOf(name) !== nth))];
    const allowed = agent_form.querySelector('[name="same_provider"]').checked;
    let told = '';
    if (twice.length > 0) {
      const hold = twice.length > 1 ? 'each hold' : 'holds';
      told = `${twice.join(' and ')} ${hold} more than one role. That reduces independent review.`
        + (allowed ? '' : ' Tick the box below to allow it.');
    } else if (names.length === chosen_providers.length) {
      told = 'All four providers are in use, one per role.';
    }
    say(agent_form.querySelector('#shared'), told);
    // The box is asked for where it is of use, and stays where it is ticked.
    agent_form.querySelector('#same_provider').hidden = twice.length === 0 && !allowed;
  }

  if (agent_form) {
    chosen_providers = [...agent_form.querySelectorAll('[data-by-provider]')].map(by_provider);
    for (const slider of agent_form.querySelectorAll('[data-slides]')) {
      const field = agent_form.elements[slider.dataset.slides];
      slider.addEventListener('input', () => { field.value = slider.value; });
      field.addEventListener('input', () => { slider.value = field.value; });
    }
    agent_form.addEventListener('change', (event) => {
      if (event.target.name === 'market_type') {
        choose_market(true);
      } else if (event.target.name === 'pair') {
        tell_asset();
      }
      shared();
    });
    for (const name of ['id', 'name', 'aria-describedby']) {
      listed_pairs.setAttribute(name, typed_pair.getAttribute(name));
    }
    listed_pairs.required = true;
    listed_pairs.translate = false;
    choose_market(false);
    shared();
  }

  // ---- Following ----

  if (live) {
    tell(true);
    soon(EVERY);
  }
  count_down();
  document.addEventListener('visibilitychange', () => {
    open_streams();
    count_down();
    if (live && !document.hidden) {
      soon(0);
    }
  });
  // A page that is left holds no stream open: a browser that keeps it opens
  // them again when it shows it.
  addEventListener('pagehide', close_streams);
  addEventListener('pageshow', (event) => {
    if (event.persisted) {
      open_streams();
    }
  });

  // The terminal first: it says what is done with what its stream brings.
  if (document.querySelector('[data-terminal]')) {
    import('/static/terminal.js').then((terminal) => terminal.start({
      compact, count_down, follow, grouped, local_time, places, say, scale_of, signed, told, tone,
    })).finally(open_streams);
  } else {
    open_streams();
  }
})();
