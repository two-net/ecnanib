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
// - The header says which screen is open.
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
  const address = source ? source.dataset.liveSrc : location.href;
  let tag = NO_TAG;
  let failures = 0;
  let asking = false;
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
  // How long a mark stays: longer than any movement that shows it.
  const MARKED = 1000;

  const said = (element) => element.textContent.replace(/\s+/g, ' ').trim();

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
    const scrolled = [...shown.querySelectorAll('.scroll')].map((table) => table.scrollLeft);
    const opened = [...shown.querySelectorAll('details')].map((details) => details.open);
    const focused = shown.contains(document.activeElement) ? document.activeElement : null;
    const sought = focused && told_by(focused);
    const next = document.importNode(fresh, true);
    localize(next);
    mark(shown, next);
    shown.replaceWith(next);
    next.querySelectorAll('.scroll').forEach((table, nth) => {
      table.scrollLeft = scrolled[nth] || 0;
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

  // Asks for the page again, and puts in the regions that changed.
  async function refresh() {
    const response = await fetch(address, {
      headers: { 'If-None-Match': tag },
      credentials: 'same-origin',
      cache: 'no-store',
    });
    if (response.status === 304) {
      return;
    }
    // The session has ended: the page itself leads to where to sign in.
    if (response.redirected) {
      location.reload();
      return;
    }
    const type = response.headers.get('content-type') || '';
    if (!response.ok || !type.startsWith('text/html')) {
      throw new Error(`answered ${response.status}`);
    }
    const page = new DOMParser().parseFromString(await response.text(), 'text/html');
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
    // A region that was left as it is is asked for again: the page is not
    // as the server wrote it yet.
    tag = held ? NO_TAG : response.headers.get('etag') || NO_TAG;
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
    if (document.hidden || asking) {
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
    soon(failures >= 3 ? SLOWLY : EVERY);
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
    for (const link of document.querySelectorAll('.top nav a[href]')) {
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

  document.addEventListener('click', (event) => {
    const link = event.target instanceof Element ? event.target.closest('a[href]') : null;
    if (link && !event.defaultPrevented && leads_away(link, event)) {
      leave();
    }
  });
  document.addEventListener('submit', (event) => {
    if (event.defaultPrevented) {
      return;
    }
    leave();
    if (event.submitter) {
      event.submitter.setAttribute('aria-busy', 'true');
    }
  });
  // Also a page that the browser kept, and shows again.
  addEventListener('pageshow', arrived);

  if (live) {
    tell(true);
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden) {
        soon(0);
      }
    });
    soon(EVERY);
  }
})();
