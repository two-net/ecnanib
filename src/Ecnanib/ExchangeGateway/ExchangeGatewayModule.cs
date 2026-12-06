using Ecnanib.ExchangeGateway.Adapters.Binance;
using Ecnanib.ExchangeGateway.Trading;
using Ecnanib.Platform.BackgroundWork;
using Ecnanib.Platform.Logging;

namespace Ecnanib.ExchangeGateway;

/// <summary>
/// Exchange Gateway: Binance market data, orders, account events, reconciliation, rate limiting
/// (SRS 3.1).
/// </summary>
public static class ExchangeGatewayModule
{
    /// <summary>
    /// The name of the client of the host's factory that every call to Binance is made with. A
    /// test puts a handler of its own behind it, in place of the network.
    /// </summary>
    public const string HttpClientName = "binance";

    public static IServiceCollection AddExchangeGateway(this IServiceCollection services)
    {
        // Binance, behind the common interface, and the one exchange that every call to it makes.
        services.AddSingleton<BinanceCall>();
        services.AddSingleton<IExchangeAdapter, BinanceAdapter>();

        // The orders of Binance: placing one, asking what became of it, taking it off the
        // exchange, and reading its executions (FR-BIN-6). Only the Decision Engine may use
        // them, after the Risk Guard (NFR-SEC-6). They pass the same one exchange, and so the
        // same limiter and the same watch on the clock.
        services.AddSingleton<IExchangeOrders, BinanceOrders>();

        // The one limiter that every one of those calls passes, for all users: Binance counts
        // its limits on requests against the address of the service (FR-BIN-4). It is one
        // object, which also says what is used.
        services.AddSingleton<BinanceLimiter>();
        services.AddSingleton<IExchangeLimits>(provider => provider.GetRequiredService<BinanceLimiter>());

        // The watch on the clock: Binance takes a signed call only when the time that it carries
        // is near Binance's own, so new entries pause while the clock of the service is not
        // (FR-BIN-5). It is one object as well, which says how the clock stands, and a job on
        // the platform's schedule reads Binance's clocks for it.
        services.AddSingleton<BinanceClock>();
        services.AddSingleton<IExchangeClock>(provider => provider.GetRequiredService<BinanceClock>());
        services.AddBackgroundJob<BinanceClockJob>();

        // The watch on whether Binance answers: several calls in a row that it leaves without an
        // answer are an outage, and new entries pause there until it answers again (NFR-REL-4).
        // It is one object, which hears of every call that the one exchange above sends, and
        // says where Binance is out. The readings of the clocks are the calls that find out,
        // every minute at the least, that it answers again.
        services.AddSingleton<BinanceOutages>();
        services.AddSingleton<IExchangeOutages>(provider => provider.GetRequiredService<BinanceOutages>());

        // The account event feed: Binance says what changes in the account of a user as it
        // happens, where the configuration file names the address of the feed (FR-BIN-7). It is
        // one object, which holds the connections in memory, as the limiter counts. It follows
        // an account when it is asked to, with the credential that comes with the call, so it
        // has no job: what keeps the orders and the positions asks, and takes the changes.
        services.AddSingleton<BinanceFeed>();
        services.AddSingleton<IExchangeAccountFeed>(provider => provider.GetRequiredService<BinanceFeed>());

        // The market data, which is read once and shared by all who need it, because every read
        // costs of the one budget (FR-BIN-3). It is one object, which holds what was read in
        // memory for as long as it counts, and nothing in the database (NFR-DAT-6). It reads
        // when it is asked, so it has no job.
        services.AddSingleton<IExchangeMarketData, BinanceMarketData>();

        // The price of a symbol as it changes, for the pages that show it: read once a second
        // for all who follow it, with the shared reads above, and only while the limit of its
        // market has room (FR-NTF-2). It reads while a page follows, so it has no job either.
        services.AddSingleton<IExchangePriceWatch, ExchangePriceWatch>();

        // The market as it moves, for the pages that show it: the statistics of every symbol,
        // and one symbol in whole, with its candle in progress, the top of its order book, and
        // its trades (FR-NTF-2). Binance says them on its market streams, where the
        // configuration file names their address, which cost nothing of the one budget: there
        // is one connection for all who follow the same, while somebody does (FR-BIN-3). Where
        // no stream says them, the statistics are read with the shared reads above, while the
        // limit has room. It is one object, which holds what it heard last in memory, and
        // nothing in the database (NFR-DAT-6), and it has no job.
        services.AddSingleton<IExchangeMarketWatch, BinanceMarketStreams>();

        // Binance reports the request weight and the order count it has counted against the
        // service in these response headers, one per interval, such as X-MBX-USED-WEIGHT-1M.
        // Its wallet API, which the check of a key calls, reports its weight under a name of its
        // own, such as X-SAPI-USED-IP-WEIGHT-1M. Every call to Binance is logged with them
        // (NFR-LOG-5).
        services.Configure<OutboundCallLogOptions>(calls =>
        {
            calls.UsageHeaderPrefixes.Add("X-MBX-USED-WEIGHT");
            calls.UsageHeaderPrefixes.Add("X-MBX-ORDER-COUNT");
            calls.UsageHeaderPrefixes.Add("X-SAPI-USED");
        });

        return services;
    }
}
