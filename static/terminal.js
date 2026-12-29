// What the page of an agent draws of its market: the order book, the trades
// that pass, the chart, and the wires between the steps of a cycle. The
// shared script opens the stream and hands over what this needs of it.
//
// Everything here is drawn with elements and attributes, and what is said is
// text: nothing is written as markup. The page tells all of it without the
// script too, but for the market as it moves.

const SVG = 'http://www.w3.org/2000/svg';

// The averages that a chart of candles shows, by their lengths.
const [NEAR, FAR] = [20, 50];
// How long each candle is, by its name.
const LENGTH = { '15m': 900e3, '1H': 3600e3, '4H': 14400e3, '1D': 86400e3 };
// How often the deep book is read while it is shown.
const DEPTH_EVERY = 5000;
// After the candles could not be read.
const READ_AGAIN = 5000;
// How many of the last trades are kept: more than any window has room for.
const KEPT = 80;
// How many of the last candles the table lists.
const LISTED = 12;

function element(name, attributes = {}, text) {
  const made = document.createElement(name);
  for (const [key, value] of Object.entries(attributes)) {
    made.setAttribute(key, value);
  }
  if (text !== undefined) {
    made.textContent = text;
  }
  return made;
}

function shape(name, attributes, text) {
  const made = document.createElementNS(SVG, name);
  for (const [key, value] of Object.entries(attributes)) {
    made.setAttribute(key, typeof value === 'number' ? value.toFixed(1) : value);
  }
  if (text !== undefined) {
    made.textContent = text;
  }
  return made;
}

const between = (value, low, high) => Math.min(high, Math.max(low, value));

// Round values between `low` and `high`, about `count` of them.
function steps(low, high, count) {
  const raw = (high - low) / count;
  if (!(raw > 0)) {
    return [];
  }
  const size = 10 ** Math.floor(Math.log10(raw));
  const share = raw / size;
  const step = (share < 1.5 ? 1 : share < 3 ? 2 : share < 7 ? 5 : 10) * size;
  const found = [];
  for (let value = Math.ceil(low / step) * step; value <= high; value += step) {
    found.push(value);
  }
  return found;
}

export function start(page) {
  const terminal = document.querySelector('[data-terminal]');
  const { terminal: id, of, interval: own, base, quote } = terminal.dataset;
  const inside = (selector) => terminal.querySelector(selector);

  // How many decimal places a price and a quantity are told with: what the
  // exchange lists, or as many as the market was seen to use.
  let price_places = Number(terminal.dataset.places || 2);
  let lot_places = Number(terminal.dataset.lots || 0);
  const listed = terminal.dataset.places !== undefined;
  function learn(prices, quantities) {
    if (!listed) {
      price_places = Math.max(price_places, ...prices.map(page.places));
      lot_places = Math.max(lot_places, ...quantities.map(page.places));
    }
  }
  const price = (value) => page.grouped(value, price_places);
  const lots = (value) => page.grouped(value, lot_places);
  const in_base = (value) => `${lots(value)}${base ? ` ${base}` : ''}`;
  const in_quote = (value) => `${page.compact(value)}${quote ? ` ${quote}` : ''}`;

  // ---- The order book ----

  const asks = inside('.levels.asks');
  const bids = inside('.levels.bids');
  const balance = inside('.balance-of');
  let book = null;

  function level_row() {
    const row = element('div', { class: 'level', role: 'listitem' });
    const depth = shape('svg', { class: 'depth', 'aria-hidden': 'true' });
    depth.append(shape('rect', { height: '100%' }));
    row.append(depth, element('span'), element('span'), element('span'));
    return row;
  }

  // Adds or takes away rows until `holder` has as many of `wanted` as it has
  // room for at their least height: they may be drawn taller.
  function fit(holder, wanted, make) {
    if (!holder.firstElementChild && wanted > 0) {
      holder.append(make());
    }
    const tall = holder.firstElementChild ? parseFloat(getComputedStyle(holder.firstElementChild).minHeight) : 0;
    const room = tall > 0 ? Math.max(1, Math.floor(holder.clientHeight / tall)) : 0;
    const rows = Math.min(wanted, room);
    while (holder.childElementCount < rows) {
      holder.append(make());
    }
    while (holder.childElementCount > rows) {
      holder.lastElementChild.remove();
    }
    return [...holder.children];
  }

  // `levels` with what is offered from the best price to each.
  function summed(levels) {
    let [amount, value] = [0, 0];
    return levels.map(([at, size]) => {
      const [level, offered] = [Number(at), Number(size)];
      amount += offered;
      value += level * offered;
      return { price: level, size: offered, amount, value };
    });
  }

  function draw_side(holder, levels, reversed) {
    const rows = fit(holder, levels.length, level_row);
    const shown = levels.slice(0, rows.length);
    if (reversed) {
      shown.reverse();
    }
    return [rows, shown];
  }

  function draw_book() {
    if (!book) {
      return;
    }
    const [ask_rows, ask_levels] = draw_side(asks, book.asks, true);
    const [bid_rows, bid_levels] = draw_side(bids, book.bids, false);
    const most = Math.max(1e-12, ...[...ask_levels, ...bid_levels].map((level) => level.amount));
    for (const [rows, levels] of [[ask_rows, ask_levels], [bid_rows, bid_levels]]) {
      rows.forEach((row, nth) => {
        const level = levels[nth];
        const [depth, at, size, total] = row.children;
        const share = (level.amount / most) * 100;
        depth.firstElementChild.setAttribute('x', `${(100 - share).toFixed(1)}%`);
        depth.firstElementChild.setAttribute('width', `${share.toFixed(1)}%`);
        page.say(at, price(level.price));
        page.say(size, lots(level.size));
        page.say(total, page.compact(level.price * level.size));
        row.dataset.tip = `${in_base(level.amount)} in total from the best price to ${price(level.price)}`;
      });
    }
    const [bought, sold] = [book.bids.at(-1), book.asks.at(-1)].map((level) => (level ? level.amount : 0));
    balance.hidden = !(bought + sold > 0);
    if (!balance.hidden) {
      const share = Math.round((bought / (bought + sold)) * 100);
      const [left, drawing, right] = balance.children;
      page.say(left, `B ${share}%`);
      page.say(right, `${100 - share}% S`);
      drawing.setAttribute('aria-label', `Bids hold ${share}% and asks ${100 - share}% of the size in the ${book.bids.length} best levels`);
      const [buyers, sellers] = drawing.children;
      buyers.setAttribute('width', `${Math.max(0, share - 0.5)}%`);
      sellers.setAttribute('x', `${Math.min(100, share + 0.5)}%`);
      sellers.setAttribute('width', `${Math.max(0, 100 - share - 0.5)}%`);
    }
  }

  page.told.book = (told) => {
    const levels = [...told.asks, ...told.bids];
    learn(levels.map(([at]) => at), levels.map(([, size]) => size));
    book = { asks: summed(told.asks), bids: summed(told.bids) };
    draw_book();
    if (view === 'depth' && !deep) {
      draw();
    }
  };

  // ---- The trades of the market ----

  const passing = inside('.passing');
  let trades = [];

  function trade_row() {
    const row = element('div', { class: 'trade', role: 'listitem' });
    row.append(element('span'), element('span'), element('span'));
    return row;
  }

  function draw_trades() {
    fit(passing, trades.length, trade_row).forEach((row, nth) => {
      const [, at, told, size, bought] = trades[nth];
      const [where, how_much, when] = row.children;
      page.say(where, price(Number(told)));
      page.tone(where, bought ? 1 : -1);
      page.say(how_much, lots(Number(size)));
      const time = page.local_time(at);
      page.say(when, `${time.hour}:${time.minute}:${time.second}`);
    });
  }

  // The stream tells those that are new, the oldest first. A stream that is
  // opened again starts with some that are known.
  page.told.trades = (told) => {
    learn(told.map((trade) => trade[2]), told.map((trade) => trade[3]));
    const known = new Set(trades.map(([number]) => number));
    const fresh = told.filter(([number]) => !known.has(number)).reverse();
    trades = [...fresh, ...trades].slice(0, KEPT);
    draw_trades();
  };

  // ---- What Futures adds: the mark price and the funding ----

  let marked = null;

  function draw_mark() {
    if (!marked) {
      return;
    }
    for (const place of document.querySelectorAll('[data-mark]')) {
      const shown = place.dataset.mark;
      if (shown === 'price') {
        page.say(place, price(Number(marked.price)));
      } else if (shown === 'rate') {
        page.say(place, `${page.signed(Number(marked.rate) * 100, 4)}%`);
      } else if (shown === 'next' && place.dataset.until !== String(marked.next)) {
        place.dataset.until = marked.next;
        page.count_down();
      }
    }
  }

  page.told.mark = (told) => {
    marked = told;
    draw_mark();
  };

  // ---- The chart ----

  const chart = document.getElementById('chart');
  const waits = document.getElementById('chart-wait');
  const reading = document.getElementById('reading');
  const read_out = document.getElementById('read-out');
  const hint = document.getElementById('chart-hint');
  const table = document.getElementById('chart-table');

  let view = 'candles';
  let interval = own;
  let candles = [];
  let deep = null;
  let painting = 0;
  // The candle that is read, counted from the newest, and the place that is
  // read in the depth view.
  let read_at = null;
  let depth_at = null;
  // What the last drawing holds: where its candles are.
  let drawn = { first: 0, start: 0, slot: 10, count: 0 };
  // The newest candle of the last drawing, and the trades that it marked.
  let newest = null;
  let seen_marks = null;

  function draw() {
    if (!painting) {
      painting = requestAnimationFrame(() => {
        painting = 0;
        if (view === 'depth') {
          paint_depth();
        } else {
          paint_candles();
        }
        read_chart();
      });
    }
  }

  function candle_of([at, open, high, low, close, volume]) {
    return {
      at,
      open: Number(open),
      high: Number(high),
      low: Number(low),
      close: Number(close),
      volume: Number(volume),
      rises: Number(close) >= Number(open),
    };
  }

  // Each candle with the averages of the closes until it. An average starts
  // as the plain mean of its first closes, and there is none before.
  function averaged() {
    for (const [name, length] of [['near', NEAR], ['far', FAR]]) {
      let sum = 0;
      candles.forEach((candle, nth) => {
        if (nth < length) {
          sum += candle.close;
          candle[name] = nth === length - 1 ? sum / length : null;
        } else {
          const before = candles[nth - 1][name];
          candle[name] = before + (candle.close - before) * (2 / (length + 1));
        }
      });
    }
  }

  async function read_candles() {
    const asked = interval;
    try {
      const response = await fetch(`/agents/${id}/candles?interval=${asked}`, { credentials: 'same-origin' });
      if (!response.ok) {
        throw new Error(`answered ${response.status}`);
      }
      const rows = await response.json();
      if (asked !== interval) {
        return;
      }
      learn(rows.slice(-50).flatMap((row) => row.slice(1, 5)), []);
      candles = rows.map(candle_of);
      averaged();
      newest = null;
      draw();
      list_candles();
    } catch {
      if (asked === interval) {
        page.say(waits, 'The candles cannot be read now. They are asked for again.');
        setTimeout(() => asked === interval && candles.length === 0 && read_candles(), READ_AGAIN);
      }
    }
  }

  page.told.candle = ({ interval: length, row, closed }) => {
    const last = candles.at(-1);
    if (length !== interval || !last) {
      return;
    }
    const candle = candle_of(row);
    if (candle.at === last.at) {
      candles[candles.length - 1] = candle;
    } else if (candle.at === last.at + LENGTH[interval]) {
      candles.push(candle);
    } else {
      // One is missing between the two: the stream was away for longer.
      if (candle.at > last.at) {
        read_candles();
      }
      return;
    }
    averaged();
    if (view === 'candles') {
      draw();
    }
    if (closed || candle.at !== last.at) {
      list_candles();
    }
  };

  // How large the drawing is, and where in it the prices are.
  function room(right, top, bottom) {
    const width = Math.max(280, chart.clientWidth);
    const height = Math.max(240, chart.clientHeight);
    return { width, height, left: 4, right, top, bottom, end: width - right };
  }

  function canvas({ width, height }) {
    return shape('svg', {
      width: String(width), height: String(height), viewBox: `0 0 ${width} ${height}`, 'aria-hidden': 'true',
    });
  }

  function put(drawing) {
    waits.hidden = true;
    const before = chart.querySelector(':scope > svg');
    if (before) {
      before.replaceWith(drawing);
    } else {
      chart.append(drawing);
    }
  }

  const across = (from, to, y, name) => shape('line', { class: name, x1: from, x2: to, y1: y, y2: y });
  const down = (x, from, to, name) => shape('line', { class: name, x1: x, x2: x, y1: from, y2: to });

  // The trades of the agent, as the server tells them.
  function marks() {
    return [...document.querySelectorAll('[data-trade]')].map(({ dataset }) => ({
      id: dataset.trade,
      long: dataset.side === 'long',
      opened: Number(dataset.opened),
      entry: Number(dataset.entry),
      closed: dataset.closed && Number(dataset.closed),
      exit: Number(dataset.exit),
      made: dataset.made,
      stop: dataset.stop && Number(dataset.stop),
      target: dataset.target && Number(dataset.target),
    }));
  }

  // When a candle opened, as the chart tells it under the candle.
  function axis_time(at) {
    const time = page.local_time(at);
    const month = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'][Number(time.month) - 1];
    const day = `${Number(time.day)} ${month}`;
    return LENGTH[interval] >= LENGTH['1D'] || (time.hour === '00' && time.minute === '00')
      ? day
      : `${time.hour}:${time.minute}`;
  }

  function whole_time(at) {
    const time = page.local_time(at);
    const day = `${time.year}-${time.month}-${time.day}`;
    return LENGTH[interval] >= LENGTH['1D'] ? day : `${day} ${time.hour}:${time.minute}`;
  }

  function paint_candles() {
    if (candles.length === 0) {
      return;
    }
    const at = room(84, 10, 22);
    const { width, height, left, top, end } = at;
    const bars = Math.round((height - top - at.bottom) * 0.17);
    const plot = height - top - at.bottom - bars - 8;
    const floor = top + plot + 8 + bars;
    const slot = width < 560 ? 8 : 10;
    const count = Math.min(candles.length, Math.max(16, Math.floor((end - left) / slot)));
    const shown = candles.slice(-count);
    const from = end - shown.length * slot;
    drawn = { first: candles.length - count, start: from, slot, count };

    const traded = marks();
    const open = traded.find((trade) => !trade.closed);
    let low = Math.min(...shown.map((candle) => candle.low));
    let high = Math.max(...shown.map((candle) => candle.high));
    const levels = open ? [open.entry, open.stop, open.target].filter(Boolean) : [];
    low = Math.min(low, ...levels);
    high = Math.max(high, ...levels);
    const margin = (high - low) * 0.08 || high * 0.001;
    low -= margin;
    high += margin;
    const most = Math.max(...shown.map((candle) => candle.volume)) || 1;
    const y = (value) => top + ((high - value) / (high - low)) * plot;
    const x = (nth) => from + nth * slot + slot / 2;
    const last = shown.at(-1);
    const now = y(last.close);

    const drawing = canvas(at);
    const clip = shape('clipPath', { id: 'plotted' });
    clip.append(shape('rect', { x: left, y: 0, width: end - left, height: floor }));
    drawing.append(clip);
    for (const value of steps(low, high, 5)) {
      drawing.append(across(left, end, y(value), 'grid'));
      if (Math.abs(y(value) - now) > 14) {
        drawing.append(shape('text', { x: end + 8, y: y(value) + 4 }, price(value)));
      }
    }
    const every = Math.max(1, Math.ceil(96 / slot));
    shown.forEach((candle, nth) => {
      const place = candles.length - count + nth;
      if (place % every === 0 && x(nth) > left + 24 && x(nth) < end - 20) {
        drawing.append(
          down(x(nth), top, floor, 'grid'),
          shape('text', { x: x(nth), y: height - 6, 'text-anchor': 'middle' }, axis_time(candle.at)),
        );
      }
    });
    drawing.append(
      across(left, end, top + plot + 4, 'grid'),
      shape('text', { x: end + 8, y: floor - bars + 10 }, page.compact(most)),
    );

    const held = shape('g', { 'clip-path': 'url(#plotted)' });
    const moving = shape('g', { class: 'plot' });
    if (newest !== null && last.at > newest) {
      moving.dataset.arrived = '';
    }
    newest = last.at;
    const wide = Math.max(1, slot - 3);
    shown.forEach((candle, nth) => {
      const tall = Math.max(0.5, (candle.volume / most) * bars);
      moving.append(shape('rect', {
        class: `volume ${candle.rises ? 'up' : 'down'}`, x: x(nth) - wide / 2, y: floor - tall, width: wide, height: tall,
      }));
    });
    for (const [name, style] of [['far', 'average far'], ['near', 'average']]) {
      const points = shown
        .map((candle, nth) => (candle[name] === null ? '' : `${x(nth).toFixed(1)},${y(candle[name]).toFixed(1)}`))
        .filter(Boolean);
      moving.append(shape('polyline', { class: style, points: points.join(' ') }));
    }
    shown.forEach((candle, nth) => {
      const way = candle.rises ? 'up' : 'down';
      const [ceiling, ground] = [y(Math.max(candle.open, candle.close)), y(Math.min(candle.open, candle.close))];
      moving.append(
        down(x(nth), y(candle.high), y(candle.low), way),
        shape('rect', { class: way, x: x(nth) - wide / 2, y: ceiling, width: wide, height: Math.max(1, ground - ceiling) }),
      );
    });

    // Where the agent opened a position, and where it closed one.
    const nth_of = (moment) => {
      const nth = Math.floor((moment - shown[0].at) / LENGTH[interval]);
      return nth >= 0 && nth < shown.length ? nth : null;
    };
    const known = seen_marks || new Set(traded.flatMap((trade) => [`${trade.id} in`, `${trade.id} out`]));
    const mark = (name, made) => {
      if (!known.has(name)) {
        known.add(name);
        made.dataset.arrived = '';
      }
      moving.append(made);
    };
    for (const trade of traded) {
      const entry = nth_of(trade.opened);
      if (entry !== null) {
        // The point of the triangle is on the price that the position opened at.
        mark(`${trade.id} in`, shape('path', {
          class: 'entry', d: `M${x(entry).toFixed(1)} ${y(trade.entry).toFixed(1)}l5 ${trade.long ? 8 : -8}h-10z`,
        }));
      }
      const exit = trade.closed ? nth_of(trade.closed) : null;
      if (exit !== null) {
        mark(`${trade.id} out`, shape('circle', {
          class: `exit ${trade.made >= 0 ? 'up' : 'down'}`, cx: x(exit), cy: y(trade.exit), r: 4.5,
        }));
      }
    }
    seen_marks = known;
    held.append(moving);
    drawing.append(held);

    if (open) {
      for (const [name, value, style] of [
        ['Take-profit', open.target, 'target'], ['Entry', open.entry, ''], ['Stop-loss', open.stop, 'stop'],
      ]) {
        if (value) {
          drawing.append(
            across(left, end, y(value), `level-line ${style}`),
            shape('text', { class: 'level-name', x: left + 4, y: y(value) - 5 }, `${name} ${price(value)}`),
          );
        }
      }
    }
    const way = last.rises ? 'up' : 'down';
    drawing.append(
      across(left, end, now, `now-line ${way}`),
      shape('rect', { class: `now-ground ${way}`, x: end + 3, y: now - 9, width: at.right - 5, height: 18, rx: 3 }),
      shape('text', { class: 'now-price', x: end + 8, y: now + 4 }, price(last.close)),
    );
    if (read_at !== null) {
      drawing.append(down(x(count - 1 - read_at), top, floor, 'cross'));
    }
    put(drawing);
  }

  // How much is offered at each price or a better one, on both sides.
  function paint_depth() {
    const from = deep || book;
    if (!from || from.bids.length === 0 || from.asks.length === 0) {
      return;
    }
    const at = room(74, 22, 24);
    const { width, height, left, top, end } = at;
    const plot = height - top - at.bottom;
    const [low, high] = [from.bids.at(-1).price, from.asks.at(-1).price];
    const most = Math.max(from.bids.at(-1).amount, from.asks.at(-1).amount) * 1.08;
    const x = (value) => left + ((value - low) / (high - low || 1)) * (end - left);
    const y = (value) => top + plot - (value / most) * plot;
    drawn = { low, high, left, end };

    const drawing = canvas(at);
    const offered = steps(0, most, 4);
    const names = page.scale_of(offered);
    for (const [nth, value] of offered.entries()) {
      drawing.append(across(left, end, y(value), 'grid'));
      if (value > 0) {
        drawing.append(shape('text', { x: end + 8, y: y(value) + 4 }, names[nth]));
      }
    }
    for (const value of steps(low, high, width < 560 ? 3 : 5)) {
      if (x(value) > left + 30 && x(value) < end - 10) {
        drawing.append(shape('text', { x: x(value), y: height - 6, 'text-anchor': 'middle' }, price(value)));
      }
    }
    const stairs = (levels, to) => {
      const [best, ...further] = levels;
      const path = [`M${x(best.price).toFixed(1)} ${y(best.amount).toFixed(1)}`];
      for (const level of further) {
        path.push(`H${x(level.price).toFixed(1)}V${y(level.amount).toFixed(1)}`);
      }
      return `${path.join('')}H${to.toFixed(1)}`;
    };
    for (const [levels, to, way] of [[from.bids, x(low), 'up'], [from.asks, x(high), 'down']]) {
      const outline = stairs(levels, to);
      const ground = `V${y(0).toFixed(1)}H${x(levels[0].price).toFixed(1)}Z`;
      drawing.append(
        shape('path', { class: `area ${way}`, d: outline + ground }),
        shape('path', { class: `outline ${way}`, d: outline }),
      );
    }
    const middle = (from.bids[0].price + from.asks[0].price) / 2;
    drawing.append(
      down(x(middle), top - 8, y(0), 'level-line'),
      shape('text', { class: 'level-name', x: x(middle), y: top - 10, 'text-anchor': 'middle' }, `Middle ${price(middle)}`),
    );
    const here = depth_at === null ? null : level_at(from, depth_at);
    if (here) {
      drawing.append(
        down(x(depth_at), top, y(0), 'cross'),
        shape('circle', { class: `point ${here.bid ? 'up' : 'down'}`, cx: x(depth_at), cy: y(here.amount), r: 4.5 }),
      );
    }
    put(drawing);
  }

  // The last level from the best price to `value`. Null between the two
  // sides.
  function level_at(from, value) {
    const bid = value <= from.bids[0].price;
    if (!bid && value < from.asks[0].price) {
      return null;
    }
    const reached = (bid ? from.bids : from.asks)
      .filter((level) => (bid ? level.price >= value : level.price <= value));
    return { ...reached.at(-1), bid };
  }

  // ---- What the chart says in words ----

  // The parts of a reading: a name, what it is, and how it is colored.
  function say_reading(parts) {
    reading.replaceChildren(...parts.map(([name, value, style, dash]) => {
      const part = element('span', name ? {} : { class: 'told' });
      if (dash) {
        part.append(element('i', { class: dash }));
      }
      part.append(name ? `${name} ` : value);
      if (name) {
        part.append(element('b', style ? { class: style } : {}, value));
      }
      return part;
    }));
  }

  // What the agent did while `candle` formed.
  function done_in(candle) {
    const during = (moment) => moment >= candle.at && moment < candle.at + LENGTH[interval];
    return marks().flatMap((trade) => {
      const what = [];
      if (during(trade.opened)) {
        what.push(`Entry: ${trade.long ? 'long' : 'short'} at ${price(trade.entry)}`);
      }
      if (trade.closed && during(trade.closed)) {
        what.push(`Exit at ${price(trade.exit)}, ${trade.made}${quote ? ` ${quote}` : ''}`);
      }
      return what;
    });
  }

  function candle_parts(candle, forming) {
    const change = ((candle.close - candle.open) / candle.open) * 100;
    const style = candle.rises ? 'rise' : 'fall';
    return [
      [null, `${whole_time(candle.at)}${forming ? ', forming' : ''}`],
      ['Open', price(candle.open)],
      ['High', price(candle.high)],
      ['Low', price(candle.low)],
      ['Close', price(candle.close), style],
      ['Change', `${page.signed(change, 2)}%`, style],
      ['Volume', page.compact(candle.volume)],
      ...(candle.near === null ? [] : [[`EMA(${NEAR})`, price(candle.near), '', 'dash']]),
      ...(candle.far === null ? [] : [[`EMA(${FAR})`, price(candle.far), '', 'dash far']]),
      ...done_in(candle).map((what) => [null, what]),
    ];
  }

  function read_chart() {
    if (view === 'candles') {
      const candle = candles[candles.length - 1 - (read_at || 0)];
      if (candle) {
        say_reading(candle_parts(candle, candle === candles.at(-1)));
      }
      return;
    }
    const from = deep || book;
    if (!from || from.bids.length === 0 || from.asks.length === 0) {
      return;
    }
    const here = depth_at === null ? null : level_at(from, depth_at);
    if (here) {
      say_reading([
        [null, `${here.bid ? 'Bids' : 'Asks'} to this price`],
        ['Price', price(here.price)],
        ['Total', in_base(here.amount)],
        ['Value', in_quote(here.value)],
      ]);
      return;
    }
    const [bid, ask] = [from.bids[0].price, from.asks[0].price];
    say_reading([
      ['Best bid', price(bid), 'rise'],
      ['Best ask', price(ask), 'fall'],
      ['Spread', price(ask - bid)],
      ['Bids shown', in_base(from.bids.at(-1).amount)],
      ['Asks shown', in_base(from.asks.at(-1).amount)],
    ]);
  }

  function say_hint() {
    page.say(hint, view === 'depth'
      ? 'How much is offered at each price or a better one, on both sides of the order book.'
      : `${interval === own
        ? `The agent decides at the close of each of these ${own} candles.`
        : `The agent decides on ${own} candles, whichever are shown here.`} A triangle marks where it opened a position, and a dot where it closed one. The bars at the bottom are the volume.`);
  }

  function list_candles() {
    if (!table.open) {
      return;
    }
    // The last one still forms.
    const rows = candles.slice(-LISTED - 1, -1).reverse().map((candle) => {
      const row = element('tr');
      row.append(element('th', { scope: 'row' }, whole_time(candle.at)));
      for (const value of [candle.open, candle.high, candle.low, candle.close]) {
        row.append(element('td', { class: 'number' }, price(value)));
      }
      row.append(element('td', { class: 'number' }, page.compact(candle.volume)));
      return row;
    });
    table.querySelector('tbody').replaceChildren(...rows);
  }

  // ---- What is chosen and read on the chart ----

  function forget() {
    read_at = null;
    depth_at = null;
  }

  function press(buttons, chosen) {
    for (const button of buttons) {
      button.setAttribute('aria-pressed', String(button === chosen));
    }
  }

  const lengths = [...terminal.querySelectorAll('button[data-interval]')];
  for (const button of lengths) {
    button.addEventListener('click', () => {
      press(lengths, button);
      if (button.dataset.interval !== interval) {
        interval = button.dataset.interval;
        candles = [];
        forget();
        page.follow(`/agents/${id}/stream?interval=${interval}`);
        read_candles();
      }
      say_hint();
    });
  }

  const views = [...terminal.querySelectorAll('button[data-view]')];
  for (const button of views) {
    button.addEventListener('click', () => {
      press(views, button);
      view = button.dataset.view;
      forget();
      say_hint();
      draw();
      read_depth();
    });
  }

  // The book far from its price, for as long as it is shown.
  let reading_depth = 0;
  async function read_depth() {
    clearTimeout(reading_depth);
    if (view !== 'depth' || document.hidden) {
      return;
    }
    try {
      const response = await fetch(`/agents/${id}/depth`, { credentials: 'same-origin' });
      if (!response.ok) {
        throw new Error(`answered ${response.status}`);
      }
      const told = await response.json();
      deep = { asks: summed(told.asks), bids: summed(told.bids) };
    } catch {
      // The levels that the stream tells are drawn until it can be read.
      deep = null;
    }
    draw();
    clearTimeout(reading_depth);
    reading_depth = setTimeout(read_depth, DEPTH_EVERY);
  }

  chart.addEventListener('pointermove', (event) => {
    const x = event.clientX - chart.getBoundingClientRect().left;
    if (view === 'depth') {
      const share = (x - drawn.left) / (drawn.end - drawn.left);
      depth_at = share >= 0 && share <= 1 ? drawn.low + share * (drawn.high - drawn.low) : null;
      draw();
      return;
    }
    const nth = between(Math.floor((x - drawn.start) / drawn.slot), 0, drawn.count - 1);
    if (drawn.count > 0 && read_at !== drawn.count - 1 - nth) {
      read_at = drawn.count - 1 - nth;
      draw();
    }
  });
  chart.addEventListener('pointerleave', () => {
    forget();
    draw();
  });
  chart.addEventListener('blur', () => {
    forget();
    draw();
  });
  chart.addEventListener('keydown', (event) => {
    const way = { ArrowLeft: 1, ArrowRight: -1 }[event.key];
    if (way === undefined || view !== 'candles' || candles.length === 0) {
      return;
    }
    event.preventDefault();
    read_at = read_at === null ? 0 : between(read_at + way, 0, drawn.count - 1);
    const candle = candles[candles.length - 1 - read_at];
    const parts = candle_parts(candle, read_at === 0);
    page.say(read_out, parts.map(([name, value]) => (name ? `${name} ${value}` : value)).join(', '));
    draw();
  });
  table.addEventListener('toggle', list_candles);

  // ---- The wires between the steps of a cycle ----

  const wires = inside('.wires');
  const line_up = inside('.line-up');

  function lay_wires() {
    const around = line_up.getBoundingClientRect();
    if (around.width === 0) {
      return;
    }
    wires.setAttribute('width', around.width.toFixed(1));
    wires.setAttribute('height', around.height.toFixed(1));
    const steps_taken = [...line_up.querySelectorAll('.stations > li')].map((step) => [...step.querySelectorAll('.seat')]);
    const laid = [];
    steps_taken.slice(1).forEach((step, nth) => {
      for (const from of steps_taken[nth]) {
        for (const to of step) {
          const [above, below] = [from.getBoundingClientRect(), to.getBoundingClientRect()];
          const [x, y] = [(above.left + above.right) / 2 - around.left, above.bottom - around.top];
          const [across_to, down_to] = [(below.left + below.right) / 2 - around.left, below.top - around.top];
          const way = [x, y, (y + down_to) / 2, across_to, down_to].map((value) => value.toFixed(1));
          laid.push({
            key: `${from.dataset.key} ${to.dataset.key}`,
            path: `M${way[0]} ${way[1]}V${way[2]}H${way[3]}V${way[4]}`,
            lit: from.dataset.state === 'completed' && ['running', 'completed', 'failed'].includes(to.dataset.state),
          });
        }
      }
    });
    const held = new Map([...wires.children].map((wire) => [wire.dataset.wire, wire]));
    for (const { key, path, lit } of laid) {
      for (const [name, style] of [[key, 'wire'], [`${key} lit`, 'wire lit']]) {
        let wire = held.get(name);
        if (!wire) {
          wire = shape('path', { class: style, pathLength: '1' });
          wire.dataset.wire = name;
          wires.append(wire);
        }
        held.delete(name);
        if (wire.getAttribute('d') !== path) {
          wire.setAttribute('d', path);
        }
        if (style === 'wire lit') {
          wire.classList.toggle('on', lit);
        }
      }
    }
    held.forEach((wire) => wire.remove());
  }

  // ---- The page ----

  function lay_out() {
    draw_book();
    draw_trades();
    draw();
    lay_wires();
  }

  // Also when a region of the page was put in anew.
  document.addEventListener('taken', () => {
    draw_mark();
    draw();
    lay_wires();
  });
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden) {
      read_depth();
      // The stream was closed meanwhile, and tells no candle twice.
      read_candles();
    }
  });
  const sized = new ResizeObserver(lay_out);
  for (const part of [chart, line_up, asks, bids, passing]) {
    sized.observe(part);
  }
  document.fonts.ready.then(lay_out);
  say_hint();
  read_candles();
}
