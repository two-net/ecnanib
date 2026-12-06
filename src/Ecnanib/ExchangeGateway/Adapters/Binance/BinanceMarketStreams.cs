using System.Text.Json;
using Ecnanib.Platform.Settings;
using Ecnanib.Shared;

namespace Ecnanib.ExchangeGateway.Adapters.Binance;

/// <summary>
/// The market streams of Binance, followed once for all who follow them (FR-BIN-3): the
/// statistics of every symbol of a market, and one symbol in whole, with its candle in progress,
/// the top of its order book, and its trades, as Binance says them on a connection that stays
/// open. It is what keeps the prices of a page up to date within 2 seconds (FR-NTF-2), for
/// nothing of the limit on requests. See "Market streams" in docs/exchange.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>A connection subscribes by its address, and sends nothing.</b> The streams that it reads
/// are named in the address that it is opened with, which <see cref="BinanceStream"/> makes, and
/// which is all that Binance is told. It is a <see cref="BinanceFeedConnection"/>, whose one
/// request is never sent here, and it takes no credential: the streams are public.
/// </para>
/// <para>
/// <b>What is followed has one connection for each route that serves it,</b> whoever follows:
/// one on the Spot market, and on the Futures market one for the order book and one for the
/// rest. It is opened with the first that follows, and closed <see cref="LingersFor"/> after the
/// last has gone. A connection that ends is opened anew, a second later at first, and twice as
/// long after each attempt that heard nothing, up to a minute. One that says nothing for
/// <see cref="QuietFor"/> is taken for dead, and is opened anew as well.
/// </para>
/// <para>
/// <b>Opening a connection passes the limiter</b> (FR-BIN-4), although Binance counts no request
/// weight for it: none is opened while Binance has signalled that it has had too many, and a
/// connection that Binance refuses with that signal tells the limiter. No more than
/// <see cref="MostOpenedAMinute"/> are opened in a minute, whatever follows: Binance limits how
/// many connections an address opens.
/// </para>
/// <para>
/// <b>While the statistics are said by no stream, they are read with calls,</b> every
/// <see cref="ReadsEvery"/>, while somebody follows and the limit of the market has room: the
/// shared reads of <see cref="IExchangeMarketData"/>. The candle in progress, the order book, and
/// the trades are read with no call: they are not there then, and are let go of as their
/// connection ends, so that nothing old is shown as what the market is now.
/// </para>
/// <para>
/// <b>What follows is told at most every <see cref="TellsEvery"/>,</b> with everything that
/// changed since. Binance says a trade as it happens, which is many times a second.
/// </para>
/// <para>
/// It follows in memory, for this process, as the limiter counts, and stores nothing
/// (NFR-DAT-6). What it logs is of no request and of no user: the connections are for everyone
/// who follows.
/// </para>
/// </remarks>
internal sealed class BinanceMarketStreams : IExchangeMarketWatch, IDisposable
{
    /// <summary>How long after it was last told what follows is told again, at the earliest.</summary>
    public static readonly TimeSpan TellsEvery = TimeSpan.FromMilliseconds(500);

    /// <summary>
    /// How long after the last that followed has gone the connections stay open. A page that
    /// shows prices lets go as its user leaves it, and the next page follows a moment later.
    /// </summary>
    public static readonly TimeSpan LingersFor = TimeSpan.FromSeconds(60);

    /// <summary>
    /// How long the watch waits between two looks at what it follows, and so between two reads
    /// of the statistics with calls where no stream says them. What a read gave counts for as
    /// long with the market data.
    /// </summary>
    public static readonly TimeSpan ReadsEvery = TimeSpan.FromSeconds(1);

    /// <summary>After how long with nothing said the statistics that are held are old.</summary>
    public static readonly TimeSpan StaleAfter = TimeSpan.FromSeconds(10);

    /// <summary>
    /// After how long with nothing said a connection is taken for dead. Binance says the
    /// statistics of a symbol that trades every second or two, and asks a connection whether it
    /// is still there every 20 seconds on the Spot market and every 3 minutes on the Futures
    /// market, which a connection that is alive answers by itself.
    /// </summary>
    public static readonly TimeSpan QuietFor = TimeSpan.FromSeconds(60);

    /// <summary>How long after a connection ended the next is opened, when it had heard something.</summary>
    public static readonly TimeSpan FirstRetry = TimeSpan.FromSeconds(1);

    /// <summary>The longest that the watch waits between two attempts to open a connection.</summary>
    public static readonly TimeSpan LongestRetry = TimeSpan.FromSeconds(60);

    /// <summary>How long after the closes of a trend could not be read they are asked for again.</summary>
    public static readonly TimeSpan TrendAgainAfter = TimeSpan.FromMinutes(1);

    /// <summary>
    /// How many connections are opened in a minute, at most, for everything that is followed.
    /// Binance allows an address 300 attempts in five minutes on the Spot market, of which the
    /// account event feeds take up to 20 a minute as well.
    /// </summary>
    public const int MostOpenedAMinute = 20;

    private static readonly TimeSpan Minute = TimeSpan.FromMinutes(1);
    private static readonly TimeSpan Hour = TimeSpan.FromHours(1);

    private readonly IExchangeMarketData _marketData;
    private readonly IExchangeLimits _limits;
    private readonly BinanceLimiter _limiter;
    private readonly BinanceSettings _settings;
    private readonly TimeProvider _clock;
    private readonly ILogger<BinanceMarketStreams> _logger;
    private readonly HashSet<string> _listed;

    private readonly Lock _gate = new();
    private readonly Dictionary<Watched, Watch> _watches = [];
    private readonly Queue<long> _opened = new();
    private bool _disposed;

    public BinanceMarketStreams(
        IExchangeMarketData marketData,
        IExchangeLimits limits,
        BinanceLimiter limiter,
        BinanceSettings settings,
        TimeProvider clock,
        ILogger<BinanceMarketStreams> logger)
    {
        _marketData = marketData;
        _limits = limits;
        _limiter = limiter;
        _settings = settings;
        _clock = clock;
        _logger = logger;
        _listed = new HashSet<string>(settings.Symbols, StringComparer.Ordinal);
    }

    public IDisposable FollowMarket(Market market, TradingMode mode, Action heard)
    {
        ArgumentNullException.ThrowIfNull(heard);

        return Follow(new Watched(market, mode, Symbol: null, Interval: null), _ => heard());
    }

    public MarketBoard Board(Market market, TradingMode mode)
    {
        // Says so when a market has no such environment.
        _ = _settings.StreamUrl(market, mode);

        lock (_gate)
        {
            return _watches.TryGetValue(new Watched(market, mode, Symbol: null, Interval: null), out var watch)
                ? new MarketBoard(StateOf(watch, _clock.GetTimestamp()), TickersOf(watch))
                : new MarketBoard(MarketFeedState.Starting, []);
        }
    }

    public IDisposable FollowSymbol(Market market, TradingMode mode, string symbol, CandleInterval interval, Action<SymbolChange> heard)
    {
        ArgumentException.ThrowIfNullOrEmpty(symbol);
        ArgumentNullException.ThrowIfNull(heard);

        // A length of a candle that does not exist is no call.
        _ = BinanceEndpoint.IntervalName(interval);

        return Follow(new Watched(market, mode, symbol, interval), heard);
    }

    public SymbolBoard? Symbol(Market market, TradingMode mode, string symbol, CandleInterval interval)
    {
        ArgumentNullException.ThrowIfNull(symbol);
        _ = _settings.StreamUrl(market, mode);

        lock (_gate)
        {
            return _watches.TryGetValue(new Watched(market, mode, symbol, interval), out var watch)
                ? new SymbolBoard(
                    StateOf(watch, _clock.GetTimestamp()),
                    TickersOf(watch).SingleOrDefault(),
                    watch.InProgress,
                    watch.Depth,
                    [.. watch.Trades])
                : null;
        }
    }

    public void Dispose()
    {
        List<Watch> ended;

        lock (_gate)
        {
            if (_disposed)
            {
                return;
            }

            _disposed = true;
            ended = [.. _watches.Values];
            _watches.Clear();
        }

        foreach (var watch in ended)
        {
            watch.End();
        }
    }

    private Follower Follow(Watched watched, Action<SymbolChange> heard)
    {
        // Says so before anything is held or opened when a market has no such environment.
        var address = _settings.StreamUrl(watched.Market, watched.Mode);

        Follower follower;
        Watch? watch;
        SymbolChange held;
        var began = false;

        lock (_gate)
        {
            ObjectDisposedException.ThrowIf(_disposed, this);

            if (!_watches.TryGetValue(watched, out watch))
            {
                watch = Begin(watched, address);
                _watches[watched] = watch;
                began = true;
            }

            follower = new Follower(this, watch, heard);
            watch.Followers.Add(follower);
            watch.LeftAt = null;
            held = Held(watch);
        }

        if (began)
        {
            Start(watch);
        }

        // What begins to follow is told what is held, at once, and reads it from memory.
        if (held != 0)
        {
            Call(follower, held | SymbolChange.State);
        }

        return follower;
    }

    /// <summary>What is followed from here on, with the connections that it is read on. Called with the gate held.</summary>
    private Watch Begin(Watched watched, Uri? address)
    {
        // Only the symbols of the configuration file are followed. So what is held has a bound,
        // and no text of a caller reaches Binance: a symbol that the file does not list is
        // followed with nothing.
        IReadOnlyList<string> symbols = watched.Symbol is { } one
            ? _listed.Contains(one) ? [one] : []
            : _settings.Symbols;

        IReadOnlyList<BinanceStream> streams = symbols.Count == 0 || address is null
            ? []
            : watched is { Symbol: { } symbol, Interval: { } interval }
                ? BinanceStream.OfSymbol(watched.Market, symbol, interval)
                : BinanceStream.OfMarket(watched.Market, symbols);

        Leg[] legs = address is null
            ? []
            : [.. BinanceStream.AddressesOf(address, streams).Select(read => new Leg(read.Route, read.Address, read.Streams))];

        return new Watch(watched, symbols, legs, _clock.GetTimestamp());
    }

    /// <summary>Begins to read what is followed: each of its connections, and the look at it every second.</summary>
    private void Start(Watch watch)
    {
        // They are for everyone who follows, so nothing of the connection of the page that
        // happened to come first flows into what they log.
        using (ExecutionContext.SuppressFlow())
        {
            foreach (var leg in watch.Legs)
            {
                _ = Task.Run(() => StreamAsync(watch, leg));
            }

            _ = Task.Run(() => KeepAsync(watch));
        }
    }

    /// <summary>
    /// Looks at what is followed every second, until nobody has followed it for a while: reads
    /// with calls what no stream says, ends a connection that has gone quiet, and says how the
    /// statistics are kept when that has changed.
    /// </summary>
    private async Task KeepAsync(Watch watch)
    {
        var ending = watch.Ending;

        // Where there is no stream to open, there is nothing to wait for: the first read is made at once.
        var waits = watch.Legs.Count > 0;

        // Set by the first report of a look that failed with an error, so that it is not reported every second.
        var troubled = false;

        if (watch.Symbols.Count == 0)
        {
            // A position keeps its symbol, also when the file no longer lists it.
            _logger.LogWarning(
                "The market streams of {Symbol} on {Market} {Environment} are not followed: the symbol is not one of Binance:Symbols of the configuration file",
                watch.Of.Symbol,
                watch.Of.Market.ToString(),
                watch.Of.Mode.ToString());
        }

        while (true)
        {
            try
            {
                if (waits)
                {
                    await Task.Delay(ReadsEvery, _clock, ending);
                }

                waits = true;

                if (!Look(watch, out var followed, out var quiet))
                {
                    // Nobody has followed for a while. Whoever follows next begins anew.
                    watch.End();

                    return;
                }

                foreach (var connection in quiet)
                {
                    Cancel(connection);
                }

                // Nothing is read with calls that nobody follows.
                if (followed)
                {
                    await AskAsync(watch, ending);
                    await TrendsAsync(watch, ending);
                }

                lock (_gate)
                {
                    Restate(watch);
                }

                Tell(watch);
            }
            catch (OperationCanceledException) when (ending.IsCancellationRequested)
            {
                return;
            }
            catch (Exception error)
            {
                if (!troubled)
                {
                    troubled = true;

                    _logger.LogError(
                        error,
                        "What keeps the market streams of {Watched} on {Market} {Environment} failed. It goes on with the next second",
                        Named(watch.Of),
                        watch.Of.Market.ToString(),
                        watch.Of.Mode.ToString());
                }
            }
        }
    }

    /// <summary>
    /// What a look at what is followed finds: whether it is to go on at all, whether somebody
    /// follows it now, and the connections that have said nothing for too long.
    /// </summary>
    private bool Look(Watch watch, out bool followed, out List<CancellationTokenSource> quiet)
    {
        quiet = [];

        lock (_gate)
        {
            var now = _clock.GetTimestamp();

            followed = watch.Followers.Count > 0;

            if (!followed && watch.LeftAt is { } left && _clock.GetElapsedTime(left, now) >= LingersFor)
            {
                if (_watches.TryGetValue(watch.Of, out var current) && ReferenceEquals(current, watch))
                {
                    _watches.Remove(watch.Of);
                }

                return false;
            }

            foreach (var leg in watch.Legs)
            {
                if (leg is { Open: true, Reading: { } reading } && _clock.GetElapsedTime(leg.HeardAt ?? leg.OpenedAt, now) >= QuietFor)
                {
                    quiet.Add(reading);
                }
            }

            return !_disposed;
        }
    }

    /// <summary>
    /// Reads the statistics of every symbol that is followed with calls, where no stream says
    /// them now, and the limit of the market has room: the shared reads of the market data.
    /// </summary>
    private async Task AskAsync(Watch watch, CancellationToken ending)
    {
        var (market, mode) = (watch.Of.Market, watch.Of.Mode);

        lock (_gate)
        {
            if (watch.Symbols.Count == 0 || StateOf(watch, _clock.GetTimestamp()) == MarketFeedState.Streaming)
            {
                return;
            }
        }

        // What a page shows waits for what places and protects orders.
        if (!_limits.HasRoom(market, mode))
        {
            return;
        }

        var began = _clock.GetTimestamp();
        var read = await Task.WhenAll(watch.Symbols.Select(symbol => OnceAsync(market, mode, symbol, ending)));
        var now = _clock.GetTimestamp();

        lock (_gate)
        {
            var gave = false;

            foreach (var (symbol, ticker, futures) in read)
            {
                var quote = watch.Quotes[symbol];

                // What a stream has said since the read began is the newer word, and stands.
                if (ticker is var (statistics, at))
                {
                    gave = true;

                    if (quote.StreamedAt is not { } said || said < began)
                    {
                        quote.Ticker = statistics;
                        quote.At = at;
                        watch.Pending |= SymbolChange.Ticker;
                    }
                }

                if (futures is not null && (quote.MarkedAt is not { } marked || marked < began))
                {
                    quote.Futures = futures;
                    watch.Pending |= SymbolChange.Ticker;
                }
            }

            if (gave)
            {
                watch.PolledAt = now;
            }
            else
            {
                watch.ReadNothing = true;
            }
        }
    }

    /// <summary>One read of the statistics of a symbol, and on the Futures market of its mark price: each null when the exchange gave none.</summary>
    private async Task<(string Symbol, (BinanceTicker Ticker, DateTimeOffset At)? Ticker, FuturesTicker? Futures)> OnceAsync(
        Market market, TradingMode mode, string symbol, CancellationToken ending)
    {
        var ticker = await _marketData.GetTickerAsync(market, mode, symbol, ending);
        var mark = market == Market.Futures ? await _marketData.GetMarkPriceAsync(mode, symbol, ending) : null;

        return (
            symbol,
            ticker is
            {
                Outcome: ExchangeCallOutcome.Succeeded,
                LastPrice: { } lastPrice,
                Change: { } change,
                ChangePercent: { } changePercent,
                High: { } high,
                Low: { } low,
                BaseVolume: { } baseVolume,
                QuoteVolume: { } quoteVolume,
                ReadAt: { } readAt,
            }
                ? (new BinanceTicker(lastPrice, change, changePercent, high, low, baseVolume, quoteVolume), readAt)
                : null,
            mark is
            {
                Outcome: ExchangeCallOutcome.Succeeded,
                MarkPrice: { } markPrice,
                IndexPrice: { } indexPrice,
                FundingRate: { } fundingRate,
                NextFundingAt: { } nextFundingAt,
                ReadAt: { } markedAt,
            }
                ? new FuturesTicker(markPrice, indexPrice, fundingRate, nextFundingAt, markedAt)
                : null);
    }

    /// <summary>
    /// Reads the closes that the trend of each symbol of a market is drawn from, where they are
    /// due: when they were not read yet, and again when a candle of an hour has closed. They are
    /// the shared candles of the market data, and are read while the limit has room.
    /// </summary>
    private async Task TrendsAsync(Watch watch, CancellationToken ending)
    {
        // A symbol that is followed alone has no trend: its screen has its candles.
        if (watch.Of.Symbol is not null)
        {
            return;
        }

        var (market, mode) = (watch.Of.Market, watch.Of.Mode);
        List<string> due = [];

        lock (_gate)
        {
            var now = _clock.GetTimestamp();
            var time = _clock.GetUtcNow();

            foreach (var symbol in watch.Symbols)
            {
                var quote = watch.Quotes[symbol];

                // Of a symbol that something was heard of: one that the market does not have is asked for nothing.
                if (quote.Ticker is not null
                    && (quote.TrendThrough is not { } through || time >= through + Hour)
                    && (quote.TrendAskedAt is not { } asked || _clock.GetElapsedTime(asked, now) >= TrendAgainAfter))
                {
                    due.Add(symbol);
                }
            }
        }

        if (due.Count == 0 || !_limits.HasRoom(market, mode))
        {
            return;
        }

        lock (_gate)
        {
            var now = _clock.GetTimestamp();

            foreach (var symbol in due)
            {
                watch.Quotes[symbol].TrendAskedAt = now;
            }
        }

        var read = await Task.WhenAll(due.Select(async symbol =>
            (Symbol: symbol, Candles: await _marketData.GetCandlesAsync(market, mode, symbol, CandleInterval.OneHour, ending))));

        lock (_gate)
        {
            foreach (var (symbol, candles) in read)
            {
                // Candles that came one short, just after a close, are asked for again in a minute.
                if (candles.Outcome != ExchangeCallOutcome.Succeeded || candles.Candles.Count == 0)
                {
                    continue;
                }

                var quote = watch.Quotes[symbol];

                quote.Trend = [.. candles.Candles.Skip(Math.Max(0, candles.Candles.Count - SymbolTicker.TrendCloses)).Select(candle => candle.Close)];
                quote.TrendThrough = candles.Candles[^1].ClosedAt;
                watch.Pending |= SymbolChange.Ticker;
            }
        }
    }

    /// <summary>
    /// Reads one connection of what is followed, and opens it anew when it ends, for as long as
    /// what it is of is followed.
    /// </summary>
    private async Task StreamAsync(Watch watch, Leg leg)
    {
        var ending = watch.Ending;

        // The attempts in a row that heard nothing.
        var unheard = 0;

        try
        {
            while (true)
            {
                var heard = false;

                if (await OpenAsync(watch, leg, ending) is { } connection)
                {
                    using (connection)
                    {
                        heard = await ListenAsync(watch, leg, connection, ending);
                    }
                }

                unheard = heard ? 0 : unheard + 1;

                await Task.Delay(RetryAfter(unheard), _clock, ending);
            }
        }
        catch (OperationCanceledException) when (ending.IsCancellationRequested)
        {
            // Nobody follows any more, or the application stops.
        }
        catch (Exception error)
        {
            // Nothing that a stream says may end the reading of it without a word.
            _logger.LogError(
                error,
                "The market streams of {Watched} on {Market} {Environment} could not be read, at {Host}, for {StreamRoute}",
                Named(watch.Of),
                watch.Of.Market.ToString(),
                watch.Of.Mode.ToString(),
                leg.Address.Host,
                leg.Route.Name);
        }
    }

    /// <summary>How long after an attempt the next one is made: a second, and twice as long after each that heard nothing, up to a minute.</summary>
    private static TimeSpan RetryAfter(int unheard)
    {
        var doubled = FirstRetry.Ticks << Math.Clamp(unheard - 1, 0, 16);

        return TimeSpan.FromTicks(Math.Min(doubled, LongestRetry.Ticks));
    }

    /// <summary>Opens a connection of what is followed, or says once why it could not be opened.</summary>
    private async Task<BinanceFeedConnection?> OpenAsync(Watch watch, Leg leg, CancellationToken ending)
    {
        var endpoint = BinanceEndpoint.StreamsOf(watch.Of.Market);
        var mode = watch.Of.Mode;

        // So many in a minute, and no more, for everything that is followed.
        bool tooMany;

        lock (_gate)
        {
            var now = _clock.GetTimestamp();

            while (_opened.TryPeek(out var at) && _clock.GetElapsedTime(at, now) >= Minute)
            {
                _opened.Dequeue();
            }

            tooMany = _opened.Count >= MostOpenedAMinute;

            if (!tooMany)
            {
                _opened.Enqueue(now);
            }
        }

        if (tooMany)
        {
            return NotOpened(watch, leg, "TooManyOpened");
        }

        // It costs nothing of the limit on requests, and waits all the same while Binance has
        // signalled that it has had too many (FR-BIN-4).
        if (!await _limiter.EnterAsync(endpoint, mode, userId: null, ending))
        {
            return NotOpened(watch, leg, "NoRoom");
        }

        var began = _clock.GetTimestamp();
        var (connection, status) = await BinanceFeedConnection.OpenAsync(leg.Address, BinanceFeed.ConnectsWithin, _clock, ending);

        if (connection is null)
        {
            // Binance's signal that it has had too many, which holds for the calls as well.
            if (status is 429 or 418)
            {
                _limiter.Throttled(endpoint, mode, banned: status == 418, retryAfter: null);
            }

            return NotOpened(watch, leg, status switch { 429 => "Throttled", 418 => "Banned", null => "NotConnected", _ => "Refused" });
        }

        lock (_gate)
        {
            leg.Troubled = false;
        }

        _logger.LogInformation(
            "The market streams of {Watched} on {Market} {Environment} are open, at {Host}, for {StreamRoute}, after {DurationMs} ms",
            Named(watch.Of),
            watch.Of.Market.ToString(),
            mode.ToString(),
            leg.Address.Host,
            leg.Route.Name,
            Math.Round(_clock.GetElapsedTime(began).TotalMilliseconds, 1));

        return connection;
    }

    /// <summary>Says that a connection could not be opened, once until it is open again, and not with every attempt.</summary>
    private BinanceFeedConnection? NotOpened(Watch watch, Leg leg, string reason)
    {
        bool said;

        lock (_gate)
        {
            said = leg.Troubled;
            leg.Troubled = true;
        }

        if (!said)
        {
            _logger.LogWarning(
                "The market streams of {Watched} on {Market} {Environment} could not be opened, at {Host}, for {StreamRoute}: {Reason}. They are tried again, and the statistics are read with calls until then",
                Named(watch.Of),
                watch.Of.Market.ToString(),
                watch.Of.Mode.ToString(),
                leg.Address.Host,
                leg.Route.Name,
                reason);
        }

        return null;
    }

    /// <summary>Reads a connection until it ends, and lets go of what only it said of the moment.</summary>
    /// <returns>Whether it heard anything.</returns>
    private async Task<bool> ListenAsync(Watch watch, Leg leg, BinanceFeedConnection connection, CancellationToken ending)
    {
        using var reading = CancellationTokenSource.CreateLinkedTokenSource(ending);
        var heard = false;
        var end = BinanceStreamEnd.Closed;

        lock (_gate)
        {
            leg.Open = true;
            leg.OpenedAt = _clock.GetTimestamp();
            leg.HeardAt = null;
            leg.Reading = reading;
        }

        try
        {
            while (await connection.ReceiveAsync(reading.Token) is { } message)
            {
                heard = true;
                Hear(watch, leg, message);
            }

            end = connection.Ended == BinanceFeedEnd.Broken ? BinanceStreamEnd.Broken : BinanceStreamEnd.Closed;
        }
        catch (OperationCanceledException) when (!ending.IsCancellationRequested)
        {
            // It said nothing for too long, and was let go of.
            end = BinanceStreamEnd.Quiet;
        }
        catch (OperationCanceledException)
        {
            end = BinanceStreamEnd.NotFollowed;
        }
        finally
        {
            lock (_gate)
            {
                leg.Open = false;
                leg.Reading = null;

                // The candle in progress, the order book, and the latest trades are of the
                // moment, and only a stream says them: with none that does, they are not there.
                foreach (var stream in leg.Streams.Values)
                {
                    if (stream.Kind == BinanceStreamKind.Candle && watch.InProgress is not null)
                    {
                        watch.InProgress = null;
                        watch.Pending |= SymbolChange.Candle;
                    }
                    else if (stream.Kind == BinanceStreamKind.Depth && watch.Depth is not null)
                    {
                        watch.Depth = null;
                        watch.Pending |= SymbolChange.Depth;
                    }
                    else if (stream.Kind == BinanceStreamKind.Trades && watch.Trades.Count > 0)
                    {
                        watch.Trades.Clear();
                        watch.Pending |= SymbolChange.Trades;
                    }
                }

                Restate(watch);
            }

            _logger.Log(
                end is BinanceStreamEnd.Broken or BinanceStreamEnd.Quiet ? LogLevel.Warning : LogLevel.Information,
                "The market streams of {Watched} on {Market} {Environment} ended, at {Host}, for {StreamRoute}: {StreamEnd}",
                Named(watch.Of),
                watch.Of.Market.ToString(),
                watch.Of.Mode.ToString(),
                leg.Address.Host,
                leg.Route.Name,
                end.ToString());
        }

        Tell(watch);

        return heard;
    }

    /// <summary>Takes what a stream said, and has what follows told.</summary>
    private void Hear(Watch watch, Leg leg, JsonElement message)
    {
        var now = _clock.GetTimestamp();

        lock (_gate)
        {
            leg.HeardAt = now;

            // Anything else that Binance says on the connection says nothing here.
            if (BinanceStreamAnswers.Named(message) is not var (name, said) || !leg.Streams.TryGetValue(name, out var stream))
            {
                return;
            }

            switch (stream.Kind)
            {
                case BinanceStreamKind.Ticker when BinanceStreamAnswers.Ticker(said, stream.Symbol) is var (statistics, at):
                    watch.Quotes[stream.Symbol].Ticker = statistics;
                    watch.Quotes[stream.Symbol].At = at;
                    watch.Quotes[stream.Symbol].StreamedAt = now;
                    watch.StreamedAt = now;
                    watch.Pending |= SymbolChange.Ticker;
                    break;

                case BinanceStreamKind.MarkPrice when BinanceStreamAnswers.MarkPrice(said, stream.Symbol) is { } futures:
                    watch.Quotes[stream.Symbol].Futures = futures;
                    watch.Quotes[stream.Symbol].MarkedAt = now;
                    watch.StreamedAt = now;
                    watch.Pending |= SymbolChange.Ticker;
                    break;

                case BinanceStreamKind.Candle when BinanceStreamAnswers.Candle(said, stream.Symbol) is var (candle, closed):
                    // A candle has closed when Binance says so, and when it begins to say the next.
                    if (closed || (watch.InProgress is { } before && candle.OpenedAt > before.OpenedAt))
                    {
                        watch.Pending |= SymbolChange.CandleClosed;
                    }

                    watch.InProgress = closed ? null : candle;
                    watch.Pending |= SymbolChange.Candle;
                    break;

                case BinanceStreamKind.Depth when BinanceStreamAnswers.Depth(said, stream.Market, stream.Symbol, _clock.GetUtcNow()) is { } depth:
                    watch.Depth = depth;
                    watch.Pending |= SymbolChange.Depth;
                    break;

                case BinanceStreamKind.Trades when BinanceStreamAnswers.Trade(said, stream.Symbol) is { } trade:
                    watch.Trades.Insert(0, trade);

                    if (watch.Trades.Count > SymbolBoard.MostTrades)
                    {
                        watch.Trades.RemoveRange(SymbolBoard.MostTrades, watch.Trades.Count - SymbolBoard.MostTrades);
                    }

                    watch.Pending |= SymbolChange.Trades;
                    break;
            }

            Restate(watch);
        }

        Tell(watch);
    }

    /// <summary>
    /// Tells what follows everything that has changed since it was last told: now, or when
    /// <see cref="TellsEvery"/> since then is over. Never with the gate held.
    /// </summary>
    private void Tell(Watch watch)
    {
        Follower[] told;
        SymbolChange changed;

        lock (_gate)
        {
            if (watch.Pending == 0 || watch.Ending.IsCancellationRequested)
            {
                return;
            }

            var now = _clock.GetTimestamp();

            if (watch.ToldAt is { } before && _clock.GetElapsedTime(before, now) is var since && since < TellsEvery)
            {
                // Too soon. Once more, when the time is over, with what has changed until then.
                if (!watch.Waits)
                {
                    watch.Waits = true;
                    watch.Timer ??= _clock.CreateTimer(_ => Later(watch), state: null, Timeout.InfiniteTimeSpan, Timeout.InfiniteTimeSpan);
                    watch.Timer.Change(TellsEvery - since, Timeout.InfiniteTimeSpan);
                }

                return;
            }

            changed = watch.Pending;
            watch.Pending = 0;
            watch.ToldAt = now;
            told = [.. watch.Followers];
        }

        foreach (var follower in told)
        {
            Call(follower, changed);
        }
    }

    /// <summary>What the timer of a watch does when the time since what follows was last told is over.</summary>
    private void Later(Watch watch)
    {
        lock (_gate)
        {
            watch.Waits = false;
        }

        Tell(watch);
    }

    private void Call(Follower follower, SymbolChange changed)
    {
        try
        {
            follower.Heard(changed);
        }
        catch (Exception error)
        {
            _logger.LogError(
                error,
                "What follows the market streams of {Watched} on {Market} {Environment} failed on what it was told. It reached nothing there",
                Named(follower.Watch.Of),
                follower.Watch.Of.Market.ToString(),
                follower.Watch.Of.Mode.ToString());
        }
    }

    private void Unfollow(Follower follower)
    {
        lock (_gate)
        {
            var watch = follower.Watch;

            // The connections stay for a while: the next page may follow the same.
            if (watch.Followers.Remove(follower) && watch.Followers.Count == 0)
            {
                watch.LeftAt = _clock.GetTimestamp();
            }
        }
    }

    /// <summary>Ends the reading of a connection, which may have ended by itself meanwhile.</summary>
    private static void Cancel(CancellationTokenSource reading)
    {
        try
        {
            reading.Cancel();
        }
        catch (ObjectDisposedException)
        {
            // It has ended by itself.
        }
    }

    /// <summary>Notes that how the statistics are kept has changed, when it has. Called with the gate held.</summary>
    private void Restate(Watch watch)
    {
        var state = StateOf(watch, _clock.GetTimestamp());

        if (state != watch.Said)
        {
            watch.Said = state;
            watch.Pending |= SymbolChange.State;
        }
    }

    /// <summary>How the statistics of what is followed are kept at a moment. Called with the gate held.</summary>
    private MarketFeedState StateOf(Watch watch, long now)
    {
        // A symbol that the configuration file does not list.
        if (watch.Symbols.Count == 0)
        {
            return MarketFeedState.NotAvailable;
        }

        var open = watch.Statistics.Count > 0 && watch.Statistics.All(leg => leg.Open);

        var streamed = Fresh(watch.StreamedAt, now);

        if (open && streamed)
        {
            return MarketFeedState.Streaming;
        }

        // No stream says them now. Calls have, or what a stream said before it ended is still
        // of the moment, and calls are about to.
        if (Fresh(watch.PolledAt, now) || streamed)
        {
            return MarketFeedState.Polling;
        }

        if (watch.Quotes.Values.Any(quote => quote.Ticker is not null))
        {
            return MarketFeedState.Stale;
        }

        // Nothing is held. It began a moment ago, unless calls gave nothing while no stream is
        // open, or the moment is over.
        return (watch.ReadNothing && !open) || _clock.GetElapsedTime(watch.Began, now) >= StaleAfter
            ? MarketFeedState.NotAvailable
            : MarketFeedState.Starting;
    }

    private bool Fresh(long? at, long now) => at is { } said && _clock.GetElapsedTime(said, now) < StaleAfter;

    /// <summary>What a watch holds, as what would have changed for one that begins to follow. Called with the gate held.</summary>
    private static SymbolChange Held(Watch watch)
    {
        SymbolChange held = 0;

        if (watch.Quotes.Values.Any(quote => quote.Ticker is not null))
        {
            held |= SymbolChange.Ticker;
        }

        if (watch.InProgress is not null)
        {
            held |= SymbolChange.Candle;
        }

        if (watch.Depth is not null)
        {
            held |= SymbolChange.Depth;
        }

        if (watch.Trades.Count > 0)
        {
            held |= SymbolChange.Trades;
        }

        return held;
    }

    /// <summary>The symbols that something was heard of, in the order of the configuration file. Called with the gate held.</summary>
    private static IReadOnlyList<SymbolTicker> TickersOf(Watch watch)
    {
        var tickers = new List<SymbolTicker>(watch.Symbols.Count);

        foreach (var symbol in watch.Symbols)
        {
            if (watch.Quotes[symbol] is { Ticker: { } said, At: { } at } quote)
            {
                tickers.Add(new SymbolTicker(
                    symbol,
                    said.LastPrice,
                    said.Change,
                    said.ChangePercent,
                    said.High,
                    said.Low,
                    said.BaseVolume,
                    said.QuoteVolume,
                    quote.Futures,
                    quote.Trend,
                    at));
            }
        }

        return tickers;
    }

    /// <summary>What is followed, in words for the log.</summary>
    private static string Named(Watched watched) =>
        watched is { Symbol: { } symbol, Interval: { } interval } ? $"{symbol} {BinanceEndpoint.IntervalName(interval)}" : "every symbol";

    /// <summary>What is followed: every symbol of a market in an environment, or one symbol with a length of a candle.</summary>
    private readonly record struct Watched(Market Market, TradingMode Mode, string? Symbol, CandleInterval? Interval);

    /// <summary>
    /// What is followed, with who follows it, the connections that it is read on, and what was
    /// heard last. Everything of it that changes is read and written with the gate of the watch held.
    /// </summary>
    private sealed class Watch
    {
        private readonly CancellationTokenSource _ending = new();

        public Watch(Watched of, IReadOnlyList<string> symbols, IReadOnlyList<Leg> legs, long began)
        {
            Of = of;
            Symbols = symbols;
            Legs = legs;
            Statistics = [.. legs.Where(leg => leg.Streams.Values.Any(stream => stream.Kind is BinanceStreamKind.Ticker or BinanceStreamKind.MarkPrice))];
            Began = began;
            Quotes = symbols.ToDictionary(symbol => symbol, _ => new Quote(), StringComparer.Ordinal);
        }

        public Watched Of { get; }

        /// <summary>The symbols whose statistics it holds: those of the configuration file, or the one that is followed, or none when the file does not list that one.</summary>
        public IReadOnlyList<string> Symbols { get; }

        public IReadOnlyList<Leg> Legs { get; }

        /// <summary>The connections that say statistics.</summary>
        public IReadOnlyList<Leg> Statistics { get; }

        /// <summary>When it began.</summary>
        public long Began { get; }

        public List<Follower> Followers { get; } = [];

        /// <summary>When the last that followed went, or null while somebody follows.</summary>
        public long? LeftAt { get; set; }

        public Dictionary<string, Quote> Quotes { get; }

        public ExchangeCandle? InProgress { get; set; }

        public MarketDepth? Depth { get; set; }

        /// <summary>The latest trades, newest first.</summary>
        public List<MarketTrade> Trades { get; } = [];

        /// <summary>When a stream last said statistics.</summary>
        public long? StreamedAt { get; set; }

        /// <summary>When calls last gave statistics.</summary>
        public long? PolledAt { get; set; }

        /// <summary>Whether calls were made that gave nothing, with nothing held.</summary>
        public bool ReadNothing { get; set; }

        /// <summary>How the statistics are kept, as what follows was last told.</summary>
        public MarketFeedState Said { get; set; } = MarketFeedState.Starting;

        /// <summary>What has changed since what follows was last told.</summary>
        public SymbolChange Pending { get; set; }

        /// <summary>When what follows was last told.</summary>
        public long? ToldAt { get; set; }

        /// <summary>Whether the timer is set, to tell what follows when the time is over.</summary>
        public bool Waits { get; set; }

        public ITimer? Timer { get; set; }

        /// <summary>Canceled when nobody has followed for a while, and when the application stops.</summary>
        public CancellationToken Ending => _ending.Token;

        public void End()
        {
            _ending.Cancel();
            Timer?.Dispose();
        }
    }

    /// <summary>What was heard last of one symbol.</summary>
    private sealed class Quote
    {
        public BinanceTicker? Ticker { get; set; }

        /// <summary>When the statistics were said.</summary>
        public DateTimeOffset? At { get; set; }

        /// <summary>When a stream last said the statistics, by the time that no change of the time of day moves.</summary>
        public long? StreamedAt { get; set; }

        public FuturesTicker? Futures { get; set; }

        /// <summary>When a stream last said the mark price.</summary>
        public long? MarkedAt { get; set; }

        public IReadOnlyList<decimal> Trend { get; set; } = [];

        /// <summary>The close of the newest candle that the trend holds: the next closes an hour later.</summary>
        public DateTimeOffset? TrendThrough { get; set; }

        /// <summary>When the closes of the trend were last asked for.</summary>
        public long? TrendAskedAt { get; set; }
    }

    /// <summary>One connection of what is followed: the address that it is opened with, and the streams that the address names.</summary>
    private sealed class Leg(BinanceStreamRoute route, Uri address, IReadOnlyList<BinanceStream> streams)
    {
        public BinanceStreamRoute Route { get; } = route;

        public Uri Address { get; } = address;

        /// <summary>The streams, by the names that Binance says their events with.</summary>
        public IReadOnlyDictionary<string, BinanceStream> Streams { get; } =
            streams.ToDictionary(stream => stream.Name, StringComparer.Ordinal);

        public bool Open { get; set; }

        public long OpenedAt { get; set; }

        /// <summary>When it last heard anything, or null when it has heard nothing since it was opened.</summary>
        public long? HeardAt { get; set; }

        /// <summary>Ends the reading of the connection that is open.</summary>
        public CancellationTokenSource? Reading { get; set; }

        /// <summary>Whether it was said that it could not be opened, and it has not been open since.</summary>
        public bool Troubled { get; set; }
    }

    /// <summary>What follows, until it is disposed of.</summary>
    private sealed class Follower(BinanceMarketStreams watching, Watch watch, Action<SymbolChange> heard) : IDisposable
    {
        public Watch Watch { get; } = watch;

        public Action<SymbolChange> Heard { get; } = heard;

        public void Dispose() => watching.Unfollow(this);
    }
}

/// <summary>Why a connection of the market streams ended.</summary>
internal enum BinanceStreamEnd
{
    /// <summary>Binance closed it, as it does with every connection after a day.</summary>
    Closed,

    /// <summary>The connection broke.</summary>
    Broken,

    /// <summary>It said nothing for too long, and was taken for dead.</summary>
    Quiet,

    /// <summary>Nobody followed any more, or the application stops.</summary>
    NotFollowed,
}
