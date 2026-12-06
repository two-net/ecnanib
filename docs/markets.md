# Markets

The list of the markets shows every pair that an agent can trade, on the Spot market and on the USDT-margined perpetual futures, with the public market data of Binance: what each last traded at, how far it moved in 24 hours, its high and its low, its volume, the funding rate of a contract, and where its price has been going (FR-UI-2, FR-BIN-3). A row starts an agent on its pair. The strip of every page shows the prices of the Spot market beside it.

The figures are **reference prices**: the public market data of Binance for its **Live** environment, whatever mode an agent is in. They need no key, and are the same for every user. The screen of an agent shows the market data of the environment that the agent trades in, which is another reading: see [agent-screen.md](agent-screen.md).

The page is `MarketsOverview.razor` in `src/Ecnanib/WebUi/Pages/Markets`, with what moves on it in `MarketsBoard.razor`, its texts and its address in `MarketsPages.cs`, and how a figure of a market is written in `MarketFigures.cs`. The strip is `StripPrices.razor` in `src/Ecnanib/WebUi/Layout`, with its prices in `TickerPrices.razor` in `src/Ecnanib/WebUi/Live`. What they read is `IExchangeMarketWatch` in `src/Ecnanib/ExchangeGateway`, which follows the market streams of Binance and shares one reading among every page that is open: see "Market streams" in [exchange.md](exchange.md). How a page follows what changes is in [live-updates.md](live-updates.md).

## What the list shows

| Rule | Detail |
|---|---|
| **The pairs are those that an agent can trade.** | The symbols of the configuration file, `Binance:Symbols`, that the market has (FR-AGT-6), as the form of an agent offers them: `IStoredAgents.SymbolsAsync`. Where Binance gave no answer about a market, the list names the pairs of the file by their symbols: it is of public market data, and stays up while the rules of the market are not known. |
| **One market at a time.** | Spot, and Futures when the address says so. A pair of the futures is a perpetual contract, and says so under its name. Its row has the funding rate, which a pair of the Spot market has none of. |
| **A pair is named by its two assets.** | `BTC/USDT`: the asset that is bought and sold, and the asset that it is priced in, as the exchange says them. Binance gives no long name for an asset, so the list has none. |
| **A price is written to the places that its pair is quoted in.** | A symbol is quoted in steps of a price, and what it last traded at, its high, its low, and how far it moved are all a number of those steps: the most places that any of them needs is what the step has (`MarketFigures.Places`). So a price keeps its width as it moves, and the list asks nothing more of the exchange. |
| **How far a pair moved says its sign and an arrow.** | `▲ +1.54%`, `▼ −1.63%`, and `0.00%` for neither: a rise and a fall are told apart without their colour (FR-THM-5). A price that rose since it was last written and one that fell have a colour alone: which way a price ticked is no figure. |
| **A volume is cut short.** | `1.24B`, `469.25M`, `37.8K`: in the asset that the pairs are priced in, which the heading names where they are all priced in the same. |
| **Where the price has been going is drawn by the server.** | A small line of the closes of the last 24 hours and what the pair last traded at, in the colour of where it went, with the direction in words for a screen reader: "Recent trend of BTCUSDT: up". Nothing is drawn while the closes have not been read. |
| **What is not known says so, and is never written as a number.** | A pair that nothing was heard of says "Not known" in each of its cells, and comes last in every order. Under the table the page says where the figures are from, and when the newest was read; when nothing has come from Binance for a while, it says since when. |
| **The agents of the user that trade a pair are named.** | Each leads to its screen. They are asked for by owner (NFR-SEC-3): nothing of another user is on the list. An agent counts for the pair of its own market, in whatever mode it is. |
| **A row starts an agent.** | "New agent" leads to the form of a new agent with the market and the pair of the row chosen: `/agents/new?market=Spot&symbol=BTCUSDT`. A user who may create no agent, as one whose email address is not verified, is shown the markets and no such link (FR-ACC-1). |

## The address

The address of the page says what it shows, so every choice is a link, the page works on a browser whose scripts have not run, and a page can be kept.

| Rule | Detail |
|---|---|
| **`market`** | `futures`. Without it, Spot. |
| **`sort` and `dir`** | `pair`, `price`, `change`, or `volume`, and `asc` or `desc`: both or neither. Without them, the most traded pair first. The heading of a column that sorts is a link to the page in its order: the other way round for the column that sorts now, and otherwise the usual way round for the column, which is a name from A and a figure from the largest. The column that sorts says so to a screen reader (`aria-sort`) and with an arrow. |
| **`q`** | What the names of the pairs are searched for: a part of a symbol, in either case. The search is a form that the address answers. Over the connection of the page, the list is searched as its user types, and the links of the page keep what was typed. |
| **Only what is not the usual is said.** | `/markets` is Spot, by volume, with no search: `MarketsPages.PathOf`. |
| **An address that names what there is not has no page.** | A market, an order, or a direction that there is none of, a choice that is said twice, an order without its direction: not found, as everywhere. The page shows what its address asks for, and never something else in its place. |

## What moves

| Rule | Detail |
|---|---|
| **No page asks Binance for anything.** | The figures are what the market watch of the Exchange Gateway holds: `IExchangeMarketWatch.Board`. One reading serves every page that is open, and a market data request is shared by symbol (FR-BIN-3). |
| **Written with its page, the list says what the watch holds then.** | And asks the watch to go on: the watch stays open for a while after the last that followed it has gone, so the next page finds figures. A first page after a quiet time is written before anything was heard, and says "Not known" until its connection is made. |
| **Over the connection of the page, it follows the watch** (FR-NTF-2). | `IExchangeMarketWatch.FollowMarket`. The watch tells it no oftener than twice a second, and the list writes its figures again. The connection is the one push channel of the application (NFR-ARC-6): see "The one push channel" in [live-updates.md](live-updates.md). |
| **It can be paused** (NFR-USA-1). | The button of the strip pauses the pages of this device. A paused list is written once, with what the watch held then, and has no connection. |
| **The strip is the same on every page.** | Each pair of the Spot market with what it last traded at and how far it moved, each leading to the list, and beside them where the prices are from and when the newest was read, in the time zone of the page (NFR-USA-3). A user who is signed in has it follow the watch; it stays as the browser goes from one page to the next. |
| **A visitor has no connection.** | The strip of a visitor is written with the page, and stays as it was written: the one push channel is for the users of the service. Writing it asks the watch to go on, as writing the list does. |
| **Nothing of a user is in it.** | The strip and the figures of the list hold public market data alone. What is of a user on the page, its agents and whether it may create one, is read by the page for each request, and handed to the part that moves. |

## Testing

| Test class | What it holds |
|---|---|
| `MarketsPageTests` | The list of each market: its columns, its rows with every figure, the trend in words, the agents of the user, and the way to a new agent. The address: each order, the heading links, the search, and what has no page. That what is not known says so and is never a number, and the pairs of the file while Binance says nothing. That nothing of another user is on it, and no way to a new agent for whoever may create none. That the list has a connection unless the pages of the device are paused, and that writing a page leaves nobody following. The strip: for a visitor without a connection, for a user on every page, paused, and with nothing known. |
| `MarketWatchTests`, `MarketStreamTests`, `DepthLadderTests` | The market watch itself: see "Market streams" in [exchange.md](exchange.md). |
| `ScreenRuleTests` | That the list is a screen of the map, led to from the bar, for a user (FR-UI-2): see [layout.md](layout.md). |

In a test, the market watch is in the hands of the test (`StandInMarketWatch`), and the application of every other test has one that hears nothing: no test reaches Binance. By hand:

1. `docker compose up -d`, and run the application.
2. Open `/`: the strip shows the pairs of `Binance:Symbols` with their prices, and says when they were read. A first page after a start may say that none is known: load it again.
3. Sign in, and open `/markets`: the prices move without a reload, and the time under the table goes on. Choose Futures: the funding rate is a column. Sort by the change, and search for a pair.
4. Press the button of the strip: the prices stand still, and the strip says since when. Press it again: they move.

## Not built yet

- Long names of assets ("Bitcoin"): Binance gives none with its market data, and the service keeps no list of its own.
- More pairs than the configuration file names: an agent trades a symbol of the file (FR-AGT-6), and the list is of what an agent can trade.
- A depth of the order book and the trades of a pair on this page: they are on the screen of an agent, for its pair.
- Figures of the Demo environment here. The list is of reference prices, which are those of Live; an agent in Demo is shown the market data of Demo on its own screen.
