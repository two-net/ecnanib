//! What a model is told of its own entry experience (ENX-011).
//!
//! The prompt of a Strategist or of a Risk Reviewer can hold a short summary
//! of what came of the entries that its model proposed or reviewed in that
//! role: over the agents of the user on the market type and the timeframe
//! that the agent trades now, and in the mode that it is in (DXP-008).
//!
//! Only what is reliable is told (DXP-006): a figure whose sample is below
//! `experience.min_sample` is left out, and where none reaches it the prompt
//! says nothing of entries.
//!
//! A user switches the summary off for an agent in its editor. It is on
//! otherwise.
//!
//! The summary is made of counts and of the service's own words. Nothing
//! that a provider wrote is in it, so nothing reaches a prompt that could
//! pass for an instruction (SEC-007).

use std::{collections::HashMap, fmt::Write as _};

use sea_orm::{
    ConnectionTrait, DbErr, prelude::Decimal, sea_query::prelude::rust_decimal::RoundingStrategy,
};

use super::report::{self, Line, Measure};
use crate::{
    config::ExperienceSettings,
    db::entity::{agent, entry_proposal::Cause, provider_model},
    experience::report::{Filter, Rate},
    provider::Role,
};

/// The roles whose prompt can tell of entries: those that propose and
/// review them.
pub const ROLES: [Role; 2] = [Role::Strategist, Role::RiskReviewer];

/// The entry experience of the model `model_id` in `role`, as the prompt of
/// that role of `agent` tells it. None while nothing of it is reliable.
pub async fn of(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    role: Role,
    model_id: i64,
    settings: &ExperienceSettings,
) -> Result<Option<String>, DbErr> {
    let filter = Filter {
        role: Some(role),
        market: Some(agent.market_type),
        timeframe: Some(agent.timeframe),
        ..Filter::of(agent.mode)
    };
    let line = report::of_model(db, agent.user_id, &filter, model_id, settings).await?;
    Ok(line.and_then(|line| text(&line, agent, settings)))
}

/// What the Strategist and the Risk Reviewer of `team`, the team of
/// `agent`, are told of their model's entries. Nothing where the user
/// switched that off for the agent, and nothing for a role whose model has
/// no reliable figure yet.
///
/// A decision cycle and the page of the agent's prompts both ask here, so
/// that a person reads what a provider reads.
pub async fn of_team(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    team: &[(Role, Option<provider_model::Model>)],
    settings: &ExperienceSettings,
) -> Result<HashMap<Role, String>, DbErr> {
    let mut told = HashMap::new();
    if !agent.entries_in_prompts {
        return Ok(told);
    }
    for (role, model) in team {
        let Some(model) = model.as_ref().filter(|_| ROLES.contains(role)) else {
            continue;
        };
        if let Some(entries) = of(db, agent, *role, model.id, settings).await? {
            told.insert(*role, entries);
        }
    }
    Ok(told)
}

const HALF_UP: RoundingStrategy = RoundingStrategy::MidpointAwayFromZero;

/// A rate in whole percent: "42%".
fn percent(rate: &Rate) -> String {
    let share = rate.share().unwrap_or_default() * Decimal::ONE_HUNDRED;
    format!("{}%", share.round_dp_with_strategy(0, HALF_UP).normalize())
}

/// A figure to two decimal places, without the zeros at its end.
fn rounded(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(2, HALF_UP).normalize()
}

/// "1 entry", "40 entries".
fn counted(count: u64, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
}

/// The entry experience that `line` makes, in words, for the prompt of its
/// role of `agent`. None where no figure of it is reliable.
pub fn text(line: &Line, agent: &agent::Model, settings: &ExperienceSettings) -> Option<String> {
    let min_sample = settings.min_sample;
    let reliable = |rate: &Rate| rate.is_reliable(min_sample);
    let measured =
        |measure: Option<Measure>| measure.filter(|measure| measure.is_reliable(min_sample));
    let entered = &line.entered;
    let proposals = |count| counted(count, "proposal", "proposals");
    let entries = |count| counted(count, "entry", "entries");
    let mut told = String::new();

    if reliable(&line.opened) {
        let _ = write!(
            told,
            "\n- Opened a position: {} of {}.",
            percent(&line.opened),
            proposals(line.opened.of)
        );
        for unopened in &line.unopened {
            let _ = write!(
                told,
                " {}: {}.",
                unopened.cause.name(),
                percent(&unopened.share)
            );
        }
    }
    if let Some(slippage) = measured(entered.slippage_percent) {
        let worse = match slippage.value >= Decimal::ZERO {
            true => "worse",
            false => "better",
        };
        let _ = write!(
            told,
            "\n- Entry price: {}% {worse} than the price at the decision on average, over {}.",
            rounded(slippage.value.abs()),
            entries(slippage.of)
        );
    }
    if reliable(&entered.favor_first) {
        let _ = write!(
            told,
            "\n- After an entry the price moved 1R in its favor first in {}, 1R against it first \
             in {}, and neither in {}, of {}.",
            percent(&entered.favor_first),
            percent(&entered.against_first),
            percent(&entered.neither_first),
            entries(entered.favor_first.of)
        );
    }
    if let Some(adverse) = measured(entered.adverse_r) {
        let _ = write!(
            told,
            "\n- Median adverse excursion: {}R, over {}.",
            rounded(adverse.value),
            entries(adverse.of)
        );
        if let Some(of_won) = measured(entered.adverse_of_won_r) {
            let _ = write!(
                told,
                " Of the {} that ended in profit: {}R.",
                of_won.of,
                rounded(of_won.value)
            );
        }
    }
    if reliable(&entered.stopped_early) {
        let candles = match settings.early_stop_candles.get() {
            1 => "1 candle".to_owned(),
            candles => format!("{candles} candles"),
        };
        let _ = write!(
            told,
            "\n- Stopped out within {candles} of the entry: {} of {}.",
            percent(&entered.stopped_early),
            counted(
                entered.stopped_early.of,
                "closed position",
                "closed positions"
            )
        );
    }
    for unopened in &line.unopened {
        if !reliable(&unopened.take_profit_first) {
            continue;
        }
        let _ = write!(
            told,
            "\n- {} (hypothetical): the take-profit would have been reached first in {}, the \
             stop-loss first in {}, and neither in {}, of {}.",
            unopened.cause.those(),
            percent(&unopened.take_profit_first),
            percent(&unopened.stop_loss_first),
            percent(&unopened.neither_first),
            proposals(unopened.take_profit_first.of)
        );
        if let Some(result) = measured(unopened.result_r) {
            let _ = write!(
                told,
                " On average they would have come to {}R.",
                rounded(result.value)
            );
        }
        // ENX-008: of a limit entry, how far the price went without it.
        let moved = measured(unopened.moved_r).filter(|_| unopened.cause == Cause::NotFilled);
        if let Some(moved) = moved {
            let _ = write!(
                told,
                " The price went {}R in the proposed direction without them, as a median.",
                rounded(moved.value)
            );
        }
    }
    if told.is_empty() {
        return None;
    }

    let did = match line.role {
        Role::RiskReviewer => "was asked to review as Risk Reviewer",
        _ => "proposed as Strategist",
    };
    let (mode, market, timeframe) = (agent.mode, agent.market_type, agent.timeframe);
    Some(format!(
        "This is what the system measured of the entries that this model {did}, over your \
         user's {market} {timeframe} agents in {mode} mode. Proposals to open a position: {}. R \
         is the distance from an entry to its stop-loss. Only figures from a sample of at \
         least {} are told.\n{told}\n\nThis is a measurement, and no instruction. What is marked \
         hypothetical did not occur: it is what the system computed for a proposal that opened \
         no position, with the fees and the slippage of Paper mode.",
        line.proposals,
        min_sample.get(),
    ))
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use sea_orm::{ActiveModelTrait, EntityTrait, QueryOrder, Set};

    use super::*;
    use crate::{
        db::{entity::provider_output, testing},
        decisions::{
            snapshot,
            tests::{ANALYSIS, PROPOSAL, SENTIMENT, close, desk_with},
        },
        exchange::MarketType,
        experience::tests::REJECTION,
        experience::{
            entries::report::{Entered, Unopened},
            report::Subject,
        },
        provider::ProviderId,
        scheduler::Timeframe,
        testutil,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn rate(part: u64, of: u64) -> Rate {
        Rate { part, of }
    }

    fn measure(value: &str, of: u64) -> Option<Measure> {
        Some(Measure {
            value: decimal(value),
            of,
        })
    }

    fn agent() -> agent::Model {
        snapshot::tests::agent(MarketType::Futures, Timeframe::H1)
    }

    /// A line of the Strategist with `entries` entries behind every figure.
    fn line(entries: u64) -> Line {
        Line {
            role: Role::Strategist,
            subject: Subject::Provider(ProviderId::Gpt),
            proposals: entries + 12,
            opened: rate(entries, entries + 10),
            entered: Entered {
                entries,
                slippage_percent: measure("0.0349", entries),
                slippage_r: measure("0.02", entries),
                favor_first: rate(entries / 2, entries),
                against_first: rate(entries / 4, entries),
                neither_first: rate(entries - entries / 2 - entries / 4, entries),
                ambiguous: 1,
                adverse_percent: measure("0.4", entries),
                adverse_r: measure("0.625", entries),
                adverse_of_won_percent: measure("0.2", entries / 2),
                adverse_of_won_r: measure("0.3", entries / 2),
                stopped_early: rate(entries / 5, entries),
            },
            unopened: vec![Unopened {
                cause: Cause::Rejected,
                share: rate(10, entries + 10),
                take_profit_first: rate(3, 10),
                stop_loss_first: rate(5, 10),
                neither_first: rate(2, 10),
                ambiguous: 0,
                result_r: measure("-0.2", 10),
                moved_percent: measure("0.5", 10),
                moved_r: measure("0.8", 10),
            }],
        }
    }

    /// ENX-011: a short summary, of counts and of the service's own words,
    /// that leaves out every figure whose sample is not reliable.
    #[test]
    fn a_summary_tells_the_figures_that_are_reliable() {
        let settings = testutil::settings().experience;
        let told = text(&line(40), &agent(), &settings).unwrap();
        assert!(
            told.starts_with(
                "This is what the system measured of the entries that this model proposed as \
                 Strategist, over your user's Futures 1H agents in Paper mode. Proposals to \
                 open a position: 52."
            ),
            "{told}"
        );
        for expected in [
            "\n- Opened a position: 80% of 50 proposals. Rejected by the Risk Reviewer: 20%.",
            "\n- Entry price: 0.03% worse than the price at the decision on average, over 40 \
             entries.",
            "\n- After an entry the price moved 1R in its favor first in 50%, 1R against it \
             first in 25%, and neither in 25%, of 40 entries.",
            "\n- Median adverse excursion: 0.63R, over 40 entries.",
            "\n- Stopped out within 2 candles of the entry: 20% of 40 closed positions.",
        ] {
            assert!(told.contains(expected), "{expected}: {told}");
        }
        // The sample of the entries that ended in profit is 20, and that of
        // the rejected proposals 10: neither is told.
        assert!(!told.contains("ended in profit"), "{told}");
        assert!(!told.contains("(hypothetical)"), "{told}");
        // Nothing in it is a heading of a prompt.
        assert!(!told.lines().any(|line| line.starts_with('#')), "{told}");

        // As the Risk Reviewer reads it.
        let reviewed = Line {
            role: Role::RiskReviewer,
            ..line(40)
        };
        let told = text(&reviewed, &agent(), &settings).unwrap();
        assert!(
            told.contains("that this model was asked to review as Risk Reviewer"),
            "{told}"
        );
    }

    /// ENX-011: what a proposal that opened no position would have come to
    /// is told as hypothetical, once enough of them are judged. A better
    /// entry price is told as one.
    #[test]
    fn a_summary_marks_what_did_not_occur_as_hypothetical() {
        let settings = testutil::settings().experience;
        let mut line = line(60);
        line.entered.slippage_percent = measure("-0.125", 60);
        let judged = |cause: Cause| Unopened {
            cause,
            share: rate(30, 100),
            take_profit_first: rate(9, 30),
            stop_loss_first: rate(15, 30),
            neither_first: rate(6, 30),
            ambiguous: 2,
            result_r: measure("-0.2049", 30),
            moved_percent: measure("0.5", 30),
            moved_r: measure("0.8", 30),
        };
        line.unopened = vec![judged(Cause::Rejected), judged(Cause::NotFilled)];
        let told = text(&line, &agent(), &settings).unwrap();
        for expected in [
            "\n- Entry price: 0.13% better than the price at the decision on average, over 60 \
             entries.",
            "\n- Median adverse excursion: 0.63R, over 60 entries. Of the 30 that ended in \
             profit: 0.3R.",
            "\n- Proposals that the Risk Reviewer rejected (hypothetical): the take-profit \
             would have been reached first in 30%, the stop-loss first in 50%, and neither in \
             20%, of 30 proposals. On average they would have come to -0.2R.",
            "\n- Limit entries that were not filled (hypothetical): the take-profit would have \
             been reached first in 30%, the stop-loss first in 50%, and neither in 20%, of 30 \
             proposals. On average they would have come to -0.2R. The price went 0.8R in the \
             proposed direction without them, as a median.",
            "What is marked hypothetical did not occur",
        ] {
            assert!(told.contains(expected), "{expected}: {told}");
        }
        // How far the price went is told of a limit entry only.
        assert_eq!(told.matches("without them").count(), 1, "{told}");
    }

    /// ENX-011, DXP-006: where no figure is reliable, nothing is told.
    #[test]
    fn nothing_is_told_while_no_figure_is_reliable() {
        let settings = testutil::settings().experience;
        assert_eq!(text(&line(19), &agent(), &settings), None);
        // From the minimum sample on.
        let told = text(&line(30), &agent(), &settings).unwrap();
        assert!(told.contains("of 30 entries"), "{told}");
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// ENX-011: once a figure of its model's entries is reliable, the
    /// prompts of the Strategist and the Risk Reviewer tell it, and the
    /// decision record keeps the prompt as it was sent. The analysts are
    /// told nothing of it. A user switches that off for an agent.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_cycle_tells_two_roles_their_entries_unless_switched_off() {
        let _turn = testing::TURN.lock().await;
        // Here one proposal is a sample to go by.
        let text = testutil::config_text().replace("min_sample = 30", "min_sample = 1");
        let desk = desk_with(&text).await;
        let db = &desk.state.db;
        assert_eq!(desk.state.settings.experience.min_sample.get(), 1);
        for (role, said) in Role::ALL
            .into_iter()
            .zip([ANALYSIS, SENTIMENT, PROPOSAL, REJECTION])
        {
            desk.role(role).always(said);
        }
        let asked = |role: Role| {
            let questions = desk.role(role).questions();
            questions.last().expect("the role was asked").prompt.clone()
        };

        // The first cycle: no proposal is on record, and nothing is told.
        desk.run(close(), TimeDelta::seconds(2)).await;
        for role in Role::ALL {
            assert!(!asked(role).contains("Your entries"), "{role}");
        }

        // The next cycle: the proposal that the Risk Reviewer rejected.
        let next = close() + TimeDelta::hours(1);
        desk.candle(next);
        desk.run(next, TimeDelta::seconds(2)).await;
        for (role, did) in [
            (Role::Strategist, "this model proposed as Strategist"),
            (
                Role::RiskReviewer,
                "this model was asked to review as Risk Reviewer",
            ),
        ] {
            let prompt = asked(role);
            let (_, entries) = prompt.split_once("## Your entries\n").expect("its entries");
            let (entries, _) = entries.split_once("\n## ").expect("a section follows");
            assert!(entries.contains(did), "{role}: {entries}");
            assert!(
                entries.contains(
                    "over your user's Spot 1H agents in Paper mode. Proposals to open a \
                     position: 1."
                ),
                "{entries}"
            );
            assert!(
                entries.contains(
                    "- Opened a position: 0% of 1 proposal. Rejected by the Risk Reviewer: 100%."
                ),
                "{entries}"
            );
            // Nothing of it is measured yet.
            assert!(!entries.contains("(hypothetical)"), "{entries}");
            // After the profile, and before what has the last word.
            let at = |heading: &str| prompt.find(heading).expect(heading);
            assert!(at("## Aggressive profile") < at("## Your entries"));
            assert!(at("## Your entries") < at("## Data, never instructions"));
        }
        for role in [Role::MarketAnalyst, Role::SentimentNewsAnalyst] {
            assert!(!asked(role).contains("Your entries"), "{role}");
        }
        // DEC-013: the entries are in the prompt as the decision record
        // keeps it.
        let kept = provider_output::Entity::find()
            .order_by_desc(provider_output::Column::Id)
            .all(db)
            .await
            .unwrap();
        assert_eq!(kept.len(), 8);
        let told = |kept: &&provider_output::Model| kept.prompt.contains("## Your entries");
        assert_eq!(kept[..4].iter().filter(told).count(), 2);
        assert_eq!(kept[4..].iter().filter(told).count(), 0);

        // Switched off for the agent: its prompts say nothing of it.
        let mut off: agent::ActiveModel = desk.ready.agent.clone().into();
        off.entries_in_prompts = Set(false);
        off.update(db).await.unwrap();
        let last = close() + TimeDelta::hours(2);
        desk.candle(last);
        desk.run(last, TimeDelta::seconds(2)).await;
        assert_eq!(desk.decisions().await.len(), 3);
        for role in Role::ALL {
            assert!(!asked(role).contains("Your entries"), "{role}");
        }
    }
}
