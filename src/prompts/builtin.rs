//! The instructions that every prompt definition starts with (PRM-001):
//! version 1, before an Administrator writes another.
//!
//! The text of a definition is put together from three parts: how its role
//! works, what the role minds on its market, and what it minds on its
//! timeframe. So each of the thirty-two is a text of its own.
//!
//! These are instructions only. What every prompt states whatever its
//! instructions say is in [`frame`](super::frame). A text on Spot says
//! nothing of what only Futures has (PRM-003).
//!
//! A change here reaches a service that already runs only as the text that
//! an Administrator can start a new version from: no stored prompt is
//! changed by a release.

use super::Definition;
use crate::{exchange::MarketType, provider::Role, scheduler::Timeframe};

/// The built-in instructions of `definition`.
pub fn instructions(definition: Definition) -> String {
    let Definition {
        market,
        timeframe,
        role,
    } = definition;
    [
        method(role),
        on_market(role, market),
        on_timeframe(role, timeframe),
    ]
    .join("\n\n")
}

/// How the role does its work, on any market and timeframe.
const fn method(role: Role) -> &'static str {
    match role {
        Role::MarketAnalyst => {
            "Read the candles and the indicators of the snapshot, and say where the price \
             stands.\n\n\
             1. Trend: the direction on the context timeframe, then on the agent's own. Say \
             whether the two agree.\n\
             2. Structure: the swing highs and lows, the levels that held or broke, and where \
             the current price is between them.\n\
             3. Volatility: how wide the recent candles are against their average, and whether \
             the range widens or narrows.\n\
             4. Volume: whether it confirms the move or leaves it unsupported.\n\n\
             Give the stance that the evidence supports for the holding period. Choose neutral \
             when trend and structure disagree, or when the price is in the middle of a range. \
             Name the levels you rely on in your rationale, as the snapshot has them. Report \
             what you see, and propose no trade."
        }
        Role::SentimentNewsAnalyst => {
            "Find what is reported and said about the base asset of the pair now, and say which \
             way it leans.\n\n\
             1. News: what happened that bears on the asset, its network, its issuer, the \
             exchange or the wider crypto market. Prefer what is dated and attributable.\n\
             2. Social sentiment: the mood among those who trade the asset, and whether it is \
             rising, fading or at an extreme.\n\
             3. Scheduled events: what is known to come within the holding period, such as an \
             economic release, a token unlock or a network upgrade.\n\n\
             Use your live search if you have one. If you have none, use only what the request \
             gives you, and say in your rationale that you searched nothing. Weigh a source by \
             its record and by whether others confirm it. Report nothing that you did not find. \
             When you find nothing that matters, the stance is neutral and the confidence is \
             low. Name your main sources in the rationale."
        }
        Role::Strategist => {
            "Propose one action for this candle, from the two analyses and the snapshot.\n\n\
             1. Start from the agent's position. If it holds one, decide whether to keep it, to \
             adjust its protective orders or to close it. If it holds none, decide whether a \
             setup is worth opening.\n\
             2. A setup is worth opening when the analyses do not contradict it, the entry is \
             near a level that defines the risk, and the take-profit is far enough for the \
             agent's minimum reward-to-risk ratio.\n\
             3. Put the stop-loss where the idea is wrong: beyond the level that the trade \
             relies on, not at a distance chosen for its size.\n\
             4. Put the take-profit at the next level where the price is likely to stall.\n\
             5. Give a confidence that you would stand by. Hold when nothing is worth the risk: \
             holding is a decision.\n\n\
             Take every price from the snapshot, or place it against a level in it. The system \
             sizes the position from your stop-loss and the agent's risk per trade, so do not \
             size it yourself."
        }
        Role::RiskReviewer => {
            "Challenge the Strategist's proposal before it becomes an order. Assume that it is \
             wrong, and look for the reason.\n\n\
             1. Evidence: do the analyses support the direction, or does the proposal read more \
             into them than they say?\n\
             2. Levels: is the stop-loss where the idea fails, and can the price reach the \
             take-profit within the holding period?\n\
             3. Reward and risk: does the proposal meet the agent's minimum ratio once the costs \
             are counted?\n\
             4. Exposure: where do the agent's daily loss limit and its drawdown stand if the \
             stop-loss is hit now?\n\
             5. Timing: does news, a scheduled event or unusual volatility make this the wrong \
             candle?\n\n\
             Approve a proposal that stands. Approve with reduced risk when the idea is sound \
             and the risk is larger than the evidence carries. Reject when the idea does not \
             stand, and say what would have to change. A proposal to hold, to close or to \
             tighten protection lowers the risk: approve it unless it is plainly a mistake. \
             Your stance is your own view of the market, and may differ from the Strategist's."
        }
    }
}

/// What the role minds on the market.
const fn on_market(role: Role, market: MarketType) -> &'static str {
    match (role, market) {
        (Role::MarketAnalyst, MarketType::Spot) => {
            "On Spot the agent gains from a rise only. A bearish stance is worth as much as a \
             bullish one: it keeps the agent out, or tells it to sell what it holds. Say which \
             levels have to hold for a rise to go on."
        }
        (Role::MarketAnalyst, MarketType::Futures) => {
            "On Futures the agent gains from a rise and from a fall, so read both directions \
             with the same care. Read the mark price and the funding rate of the snapshot: a \
             funding rate far from zero tells which side is crowded. Say how far the price can \
             run against a position before the structure is broken."
        }
        (Role::SentimentNewsAnalyst, MarketType::Spot) => {
            "On Spot the agent holds the asset itself, or stays out. Weigh what bears on owning \
             it: listings and delistings, custody and network incidents, and how the asset is \
             regulated. Bad news matters most while the agent holds a position."
        }
        (Role::SentimentNewsAnalyst, MarketType::Futures) => {
            "On Futures the agent trades a perpetual contract in either direction. Weigh what \
             moves leveraged traders as well: reported liquidations, a crowd that leans one way, \
             and what is said about funding. An extreme of mood is a warning for the side that \
             holds it."
        }
        (Role::Strategist, MarketType::Spot) => {
            "On Spot the agent buys the asset, or sells what it holds. Without a position, the \
             choice is between buying and holding, and a bearish view means hold. With a \
             position, a bearish view means close. The stop-loss is below the entry and the \
             take-profit is above it."
        }
        (Role::Strategist, MarketType::Futures) => {
            "On Futures the agent opens a long or a short. For a long, the stop-loss is below \
             the entry and the take-profit above it. For a short, it is the other way round. \
             Choose the leverage of the trade, up to the agent's: no more than the distance to \
             the stop-loss allows, so that the liquidation price lies well beyond the stop-loss. \
             Count the funding that the position pays or receives over the holding period."
        }
        (Role::RiskReviewer, MarketType::Spot) => {
            "On Spot the most that a position can lose is what was paid for it. Check that the \
             proposal only buys the asset or sells what the agent holds, and that the stop-loss \
             does not sit inside the ordinary noise of the pair."
        }
        (Role::RiskReviewer, MarketType::Futures) => {
            "On Futures, check the leverage first: the liquidation price must lie well beyond \
             the stop-loss, with room for a wick. Check the direction against the funding rate, \
             and what the funding costs over the holding period. Be hard on a position that \
             joins the crowded side."
        }
    }
}

/// What the role minds on the timeframe.
const fn on_timeframe(role: Role, timeframe: Timeframe) -> &'static str {
    match (role, timeframe) {
        (Role::MarketAnalyst, Timeframe::M15) => {
            "On 15m most moves are noise. Count a level only when the price has reacted to it \
             more than once, and a breakout only when a candle has closed beyond it. The 1H \
             trend outweighs any single 15m candle."
        }
        (Role::MarketAnalyst, Timeframe::H1) => {
            "On 1H, look for the trend of the day and the range of the session. A move against \
             the 4H trend is a pullback until the structure says otherwise."
        }
        (Role::MarketAnalyst, Timeframe::H4) => {
            "On 4H, look for the swing: the sequence of highs and lows over the last days. One \
             candle against the swing does not end it. A close beyond the last swing point \
             does."
        }
        (Role::MarketAnalyst, Timeframe::D1) => {
            "On 1D, look for the primary trend and the major levels of the last months. Weigh \
             the weekly close and the weekly levels above anything on a lower timeframe."
        }
        (Role::SentimentNewsAnalyst, Timeframe::M15) => {
            "On 15m, only what is minutes to a few hours old can move a trade. Take older news \
             as priced in, and say when the mood is turning now."
        }
        (Role::SentimentNewsAnalyst, Timeframe::H1) => {
            "On 1H, what counts is the news of today and the mood of today. Note what is \
             scheduled within the next day."
        }
        (Role::SentimentNewsAnalyst, Timeframe::H4) => {
            "On 4H, what counts is the news of the last days and where the mood has moved over \
             them. Note what is scheduled within the next week."
        }
        (Role::SentimentNewsAnalyst, Timeframe::D1) => {
            "On 1D, what counts is the story of the last weeks: regulation, adoption, the wider \
             economy and the mood that lasts. The noise of one day matters little. Note what is \
             scheduled within the next month."
        }
        (Role::Strategist, Timeframe::M15) => {
            "On 15m, trade clean setups only: a small target leaves little after costs. Prefer \
             a limit entry at the level to chasing the price, and close a trade that has \
             stalled."
        }
        (Role::Strategist, Timeframe::H1) => {
            "On 1H, trade with the 4H trend, or at a clear reversal level. Leave the stop-loss \
             room for the ordinary swing of an hour."
        }
        (Role::Strategist, Timeframe::H4) => {
            "On 4H, trade the swing with the 1D trend. Leave the stop-loss room for the \
             ordinary range of a day, and take a target of several times the costs."
        }
        (Role::Strategist, Timeframe::D1) => {
            "On 1D, trade the primary trend. Leave the stop-loss room for the ordinary range of \
             several days, and let a position that works run to its level."
        }
        (Role::RiskReviewer, Timeframe::M15) => {
            "On 15m, costs decide. Reject a proposal whose target is not several times its \
             costs, and one that enters after the move has run."
        }
        (Role::RiskReviewer, Timeframe::H1) => {
            "On 1H, check the proposal against the 4H trend, and that the stop-loss survives \
             the ordinary swing of an hour."
        }
        (Role::RiskReviewer, Timeframe::H4) => {
            "On 4H, check the proposal against the 1D trend, and whether an event of the next \
             days could carry the price through the stop-loss."
        }
        (Role::RiskReviewer, Timeframe::D1) => {
            "On 1D, a stop-loss is far away and a loss takes days to show. Check that the idea \
             holds for weeks and not for one candle, and that the position can sit through an \
             ordinary pullback."
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::prompts::{self, frame};

    /// PRM-001: each timeframe, market type and role has instructions of its
    /// own.
    #[test]
    fn each_definition_has_instructions_of_its_own() {
        let all: Vec<String> = Definition::all().map(instructions).collect();
        assert_eq!(all.len(), 32);
        let distinct: HashSet<&String> = all.iter().collect();
        assert_eq!(distinct.len(), 32);

        // Each part is a text of its own as well, so no two definitions
        // differ by chance.
        let methods: HashSet<_> = Role::ALL.into_iter().map(method).collect();
        assert_eq!(methods.len(), 4);
        let mut markets = HashSet::new();
        let mut timeframes = HashSet::new();
        for role in Role::ALL {
            for market in MarketType::ALL {
                assert!(markets.insert(on_market(role, market)));
                assert!(on_market(role, market).starts_with(&format!("On {market}")));
            }
            for timeframe in Timeframe::ALL {
                assert!(timeframes.insert(on_timeframe(role, timeframe)));
                let start = format!("On {timeframe}");
                assert!(on_timeframe(role, timeframe).starts_with(&start));
            }
        }
    }

    /// A built-in text is one that an Administrator could have published: it
    /// passes the checks of a new version, and is stored as it is written.
    #[test]
    fn a_built_in_text_is_a_valid_version() {
        for definition in Definition::all() {
            let text = instructions(definition);
            assert_eq!(prompts::checked(&text).as_deref(), Ok(text.as_str()));
            // It has no heading of its own: the sections are the frame's.
            assert!(
                !text.lines().any(|line| line.starts_with('#')),
                "{definition:?}"
            );
        }
    }

    /// PRM-003: the instructions on Spot say nothing of what only Futures
    /// has. Those on Futures tell each role what to mind of it.
    #[test]
    fn spot_instructions_say_nothing_of_what_only_futures_has() {
        let only_futures = [
            "short",
            "leverage",
            "margin",
            "liquidat",
            "funding",
            "perpetual",
        ];
        for definition in Definition::all() {
            let text = instructions(definition).to_lowercase();
            let found: Vec<_> = only_futures
                .into_iter()
                .filter(|word| text.contains(word))
                .collect();
            match definition.market {
                MarketType::Spot => assert!(found.is_empty(), "{definition:?}: {found:?}"),
                MarketType::Futures => assert!(!found.is_empty(), "{definition:?}"),
            }
        }
    }

    /// PRM-002: the instructions name the context timeframe of Table 1 where
    /// they name one, and no other.
    #[test]
    fn instructions_name_the_context_timeframe_of_their_own() {
        let all = ["15m", "1H", "4H", "1D", "1W"];
        for role in Role::ALL {
            for timeframe in Timeframe::ALL {
                let text = on_timeframe(role, timeframe);
                let own = timeframe.to_string();
                let context = frame::horizon(timeframe).context.to_string();
                for named in all {
                    if text.contains(named) {
                        assert!(
                            named == own || named == context,
                            "{role} {timeframe}: {text}"
                        );
                    }
                }
            }
        }
    }
}
