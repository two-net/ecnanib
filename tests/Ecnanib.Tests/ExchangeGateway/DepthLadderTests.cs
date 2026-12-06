using Ecnanib.ExchangeGateway;

namespace Ecnanib.Tests.ExchangeGateway;

/// <summary>
/// The top of an order book as a page lists it: the best levels of each side, each with how much
/// rests at it and at every better price, the spread, and the share of the bids. They are the
/// levels of the exchange, and none is put together with another: nothing of an order book is
/// made up. See "Market streams" in docs/exchange.md.
/// </summary>
public class DepthLadderTests
{
    private static readonly DateTimeOffset At = new(2026, 11, 15, 9, 30, 0, TimeSpan.Zero);

    // Best first, as the gateway gives them: the highest bid, and the lowest ask.
    private static readonly MarketDepth Depth = new(
        Bids: [new DepthLevel(100.0m, 2m), new DepthLevel(99.9m, 1m), new DepthLevel(99.5m, 4m), new DepthLevel(99.0m, 3m)],
        Asks: [new DepthLevel(100.1m, 1.5m), new DepthLevel(100.2m, 0.5m), new DepthLevel(100.6m, 6m)],
        At);

    [Fact]
    public void The_best_levels_of_each_side_are_listed_with_what_rests_at_each_and_at_every_better_price()
    {
        var ladder = Depth.Ladder(3);

        // Each side from its best price outwards, with the running total of its quantities.
        Assert.Equal([new DepthRow(100.0m, 2m, 2m), new DepthRow(99.9m, 1m, 3m), new DepthRow(99.5m, 4m, 7m)], ladder.Bids);
        Assert.Equal([new DepthRow(100.1m, 1.5m, 1.5m), new DepthRow(100.2m, 0.5m, 2m), new DepthRow(100.6m, 6m, 8m)], ladder.Asks);

        // The best ask less the best bid, and the share of the bids in what rests at the
        // levels that are listed: 7 of 15.
        Assert.Equal(0.1m, ladder.Spread);
        Assert.Equal(7m / 15m, ladder.BidShare);
    }

    [Theory]
    [InlineData(1, 1, 1)]
    [InlineData(2, 2, 2)]
    [InlineData(4, 4, 3)]
    [InlineData(9, 4, 3)]
    public void A_side_lists_as_many_levels_as_are_asked_for_or_all_that_it_has(int levels, int bids, int asks)
    {
        var ladder = Depth.Ladder(levels);

        Assert.Equal(bids, ladder.Bids.Count);
        Assert.Equal(asks, ladder.Asks.Count);

        // The total of the last level of a side is what rests at all that are listed, and the
        // share goes by those, and not by the levels that are left out.
        var bid = Depth.Bids.Take(levels).Sum(level => level.Quantity);
        var ask = Depth.Asks.Take(levels).Sum(level => level.Quantity);

        Assert.Equal(bid, ladder.Bids[^1].Total);
        Assert.Equal(ask, ladder.Asks[^1].Total);
        Assert.Equal(bid / (bid + ask), ladder.BidShare);

        // The spread is of the best prices, however many levels are listed.
        Assert.Equal(0.1m, ladder.Spread);
    }

    [Fact]
    public void The_levels_are_those_of_the_exchange_and_none_is_put_together_with_another()
    {
        var ladder = Depth.Ladder(9);

        // Every price and every quantity is one that the exchange said, in its order: no level
        // is rounded to a step, and no two are added up into one.
        Assert.Equal(Depth.Bids, ladder.Bids.Select(row => new DepthLevel(row.Price, row.Quantity)));
        Assert.Equal(Depth.Asks, ladder.Asks.Select(row => new DepthLevel(row.Price, row.Quantity)));

        // It is worked out from the depth alone, which stays as it was: the same depth gives the same.
        Assert.Equal(ladder.Bids, Depth.Ladder(9).Bids);
        Assert.Equal(4, Depth.Bids.Count);
    }

    [Fact]
    public void A_side_that_holds_nothing_leaves_no_spread_and_a_book_that_holds_nothing_no_share()
    {
        var bidsAlone = new MarketDepth([new DepthLevel(100m, 2m)], [], At).Ladder(5);

        Assert.Null(bidsAlone.Spread);
        Assert.Equal(1m, bidsAlone.BidShare);
        Assert.Empty(bidsAlone.Asks);

        var asksAlone = new MarketDepth([], [new DepthLevel(100.1m, 2m)], At).Ladder(5);

        Assert.Null(asksAlone.Spread);
        Assert.Equal(0m, asksAlone.BidShare);

        // Nothing on either side is no half: a share that nothing was worked out from is none.
        var nothing = new MarketDepth([], [], At).Ladder(5);

        Assert.Empty(nothing.Bids);
        Assert.Empty(nothing.Asks);
        Assert.Null(nothing.Spread);
        Assert.Null(nothing.BidShare);
    }

    [Theory]
    [InlineData(0)]
    [InlineData(-1)]
    public void No_levels_at_all_is_no_ladder(int levels) =>
        Assert.Throws<ArgumentOutOfRangeException>(() => Depth.Ladder(levels));
}
