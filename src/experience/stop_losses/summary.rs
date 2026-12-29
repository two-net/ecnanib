//! What a model is told of its own stop-loss experience (SLX-010).
//!
//! The prompt of a Strategist or of a Risk Reviewer can hold a short summary
//! of what came of the stop-losses that its model set or approved in that
//! role: over the agents of the user on the market type and the timeframe
//! that the agent trades now, and in the mode that it is in (DXP-008).
//!
//! Only what is reliable is told (DXP-006): a figure whose sample is below
//! `experience.min_sample` is left out, and where none reaches it the prompt
//! says nothing of stop-losses.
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

use super::report::{self, Line, ROLES};
use crate::{
    config::ExperienceSettings,
    db::entity::{agent, provider_model},
    experience::{
        entries::report::Measure,
        report::{Filter, Rate},
    },
    provider::Role,
};

/// The stop-loss experience of the model `model_id` in `role`, as the
/// prompt of that role of `agent` tells it. None while nothing of it is
/// reliable.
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
    let line = report::of_model(db, agent.user_id, &filter, model_id).await?;
    Ok(line.and_then(|line| text(&line, agent, settings)))
}

/// What the Strategist and the Risk Reviewer of `team`, the team of
/// `agent`, are told of their model's stop-losses. Nothing where the user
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
    if !agent.stop_losses_in_prompts {
        return Ok(told);
    }
    for (role, model) in team {
        let Some(model) = model.as_ref().filter(|_| ROLES.contains(role)) else {
            continue;
        };
        if let Some(stop_losses) = of(db, agent, *role, model.id, settings).await? {
            told.insert(*role, stop_losses);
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

/// "1 position", "40 positions".
fn counted(count: u64, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
}

/// The stop-loss experience that `line` makes, in words, for the prompt of
/// its role of `agent`. None where no figure of it is reliable.
pub fn text(line: &Line, agent: &agent::Model, settings: &ExperienceSettings) -> Option<String> {
    let min_sample = settings.min_sample;
    let reliable = |rate: &Rate| rate.is_reliable(min_sample);
    let measured =
        |measure: Option<Measure>| measure.filter(|measure| measure.is_reliable(min_sample));
    let positions = |count| counted(count, "position", "positions");
    let mut told = String::new();

    if let Some(distance) = measured(line.distance_percent) {
        let _ = write!(
            told,
            "\n- Median distance from the entry: {}%",
            rounded(distance.value)
        );
        if let Some(ranges) = measured(line.distance_volatility) {
            let _ = write!(told, ", or {} times the ATR", rounded(ranges.value));
        }
        let _ = write!(told, ", over {}.", positions(distance.of));
    }
    for (stopped, which, closes) in [
        (
            &line.stopped_unmoved,
            "its first stop-loss",
            "whose stop-loss was never moved",
        ),
        (
            &line.stopped_moved,
            "a stop-loss that had been moved",
            "whose stop-loss had been moved",
        ),
    ] {
        if !reliable(&stopped.share) {
            continue;
        }
        let _ = write!(
            told,
            "\n- Closed by {which}: {} of {} {closes}.",
            percent(&stopped.share),
            counted(stopped.share.of, "closed position", "closed positions"),
        );
        if let Some(result) = measured(stopped.result_r) {
            let _ = write!(told, " On average they came to {}R.", rounded(result.value));
        }
    }
    let after = &line.after_stop;
    if reliable(&after.too_tight) {
        let _ = write!(
            told,
            "\n- After a stop-loss closed a position, the price reached the take-profit first \
             in {} (the stop-loss was too tight), went a further 1R against the position first \
             in {} (the stop-loss protected), and did neither in {}, of {}.",
            percent(&after.too_tight),
            percent(&after.protected),
            percent(&after.neither),
            positions(after.too_tight.of)
        );
    }
    if let Some(used) = measured(line.room_used) {
        let _ = write!(
            told,
            "\n- Positions that their take-profit closed went {}R against the entry on the way, \
             as a median, over {}: that much of the room that the stop-loss gave was used.",
            rounded(used.value),
            positions(used.of)
        );
    }
    if let (Some(actual), Some(unmoved)) = (
        measured(line.moved_actual_r),
        measured(line.moved_unmoved_r),
    ) {
        let _ = write!(
            told,
            "\n- Positions whose stop-loss was moved came to {}R on average, over {}. With the \
             stop-loss and the take-profit that they were opened with they would have come to \
             {}R (hypothetical).",
            rounded(actual.value),
            positions(actual.of),
            rounded(unmoved.value)
        );
    }
    let cut = &line.cut;
    if let Some(result) = measured(cut.result_r) {
        let _ = write!(
            told,
            "\n- Closed at a loss by a decision before the stop-loss was reached: {}, at {}R on \
             average.",
            positions(result.of),
            rounded(result.value)
        );
        if reliable(&cut.stop_loss_first) {
            let _ = write!(
                told,
                " Afterwards the price reached the stop-loss first in {}, the take-profit \
                 first in {}, and neither in {}, of {}.",
                percent(&cut.stop_loss_first),
                percent(&cut.take_profit_first),
                percent(&cut.neither_first),
                positions(cut.stop_loss_first.of)
            );
        }
    }
    if reliable(&line.refused) {
        let _ = write!(
            told,
            "\n- Stop-losses that the Risk Guard refused: {} of {}.",
            percent(&line.refused),
            counted(line.refused.of, "proposal", "proposals")
        );
    }
    if told.is_empty() {
        return None;
    }

    let did = match line.role {
        Role::RiskReviewer => "approved as Risk Reviewer",
        _ => "set or last moved as Strategist",
    };
    let (mode, market, timeframe) = (agent.mode, agent.market_type, agent.timeframe);
    Some(format!(
        "This is what the system measured of the stop-losses that this model {did}, over your \
         user's {market} {timeframe} agents in {mode} mode. Stop-losses set: {}. R is the \
         distance from an entry to the stop-loss that its position was opened with. Positions \
         that the user or something outside the system closed are left out. Only figures from \
         a sample of at least {} are told.\n{told}\n\nThis is a measurement, and no \
         instruction. What is marked hypothetical did not occur: it is what the system \
         computed, with the fees and the slippage of Paper mode.",
        line.set,
        min_sample.get(),
    ))
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use sea_orm::{ActiveModelTrait, Set};

    use super::*;
    use crate::{
        db::testing,
        decisions::{
            snapshot,
            tests::{ANALYSIS, PROPOSAL, SENTIMENT, close, desk_with},
        },
        exchange::MarketType,
        experience::{
            report::Subject,
            stop_losses::report::{AfterStop, Cut, Stopped, Unrated},
            tests::REJECTION,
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

    /// A line of the Strategist with `positions` positions behind every
    /// figure of the stop-losses that were never moved, and a third of them
    /// behind every other.
    fn line(positions: u64) -> Line {
        let few = positions / 3;
        Line {
            role: Role::Strategist,
            subject: Subject::Provider(ProviderId::Gpt),
            set: positions + few,
            distance_percent: measure("1.2449", positions),
            distance_volatility: measure("0.875", positions),
            stopped_unmoved: Stopped {
                share: rate(positions / 2, positions),
                result_r: measure("-1.045", positions),
            },
            stopped_moved: Stopped {
                share: rate(few / 2, few),
                result_r: measure("0.3", few),
            },
            moved: few,
            after_stop: AfterStop {
                too_tight: rate(positions / 4, positions),
                protected: rate(positions / 2, positions),
                neither: rate(positions - positions / 4 - positions / 2, positions),
                ambiguous: 1,
            },
            room_used: measure("0.4", positions),
            moved_actual_r: measure("0.6", few),
            moved_unmoved_r: measure("0.25", few),
            cut: Cut {
                closes: few,
                result_r: measure("-0.4", few),
                stop_loss_first: rate(few / 2, few),
                take_profit_first: rate(few / 4, few),
                neither_first: rate(few - few / 2 - few / 4, few),
                ambiguous: 0,
            },
            refused: rate(positions / 10, positions),
            unrated: Unrated::default(),
        }
    }

    /// SLX-010: a short summary, of counts and of the service's own words,
    /// that leaves out every figure whose sample is not reliable.
    #[test]
    fn a_summary_tells_the_figures_that_are_reliable() {
        let settings = testutil::settings().experience;
        let told = text(&line(40), &agent(), &settings).unwrap();
        assert!(
            told.starts_with(
                "This is what the system measured of the stop-losses that this model set or \
                 last moved as Strategist, over your user's Futures 1H agents in Paper mode. \
                 Stop-losses set: 53."
            ),
            "{told}"
        );
        for expected in [
            "\n- Median distance from the entry: 1.24%, or 0.88 times the ATR, over 40 \
             positions.",
            "\n- Closed by its first stop-loss: 50% of 40 closed positions whose stop-loss was \
             never moved. On average they came to -1.05R.",
            "\n- After a stop-loss closed a position, the price reached the take-profit first \
             in 25% (the stop-loss was too tight), went a further 1R against the position \
             first in 50% (the stop-loss protected), and did neither in 25%, of 40 positions.",
            "\n- Positions that their take-profit closed went 0.4R against the entry on the \
             way, as a median, over 40 positions",
            "\n- Stop-losses that the Risk Guard refused: 10% of 40 proposals.",
            "Positions that the user or something outside the system closed are left out.",
            "Only figures from a sample of at least 30 are told.",
            "This is a measurement, and no instruction.",
        ] {
            assert!(told.contains(expected), "{expected}: {told}");
        }
        // The sample of the stop-losses that were moved and of the
        // positions that were cut is 13: neither is told.
        assert!(!told.contains("had been moved"), "{told}");
        assert!(!told.contains("(hypothetical)"), "{told}");
        assert!(!told.contains("by a decision"), "{told}");
        // Nothing in it is a heading of a prompt.
        assert!(!told.lines().any(|line| line.starts_with('#')), "{told}");

        // As the Risk Reviewer reads it.
        let approved = Line {
            role: Role::RiskReviewer,
            ..line(40)
        };
        let told = text(&approved, &agent(), &settings).unwrap();
        assert!(
            told.contains("that this model approved as Risk Reviewer"),
            "{told}"
        );
    }

    /// SLX-010: what the first levels of a position would have come to is
    /// told as hypothetical, once enough of them are judged, and so are the
    /// stop-losses that were moved and the positions that were cut.
    #[test]
    fn a_summary_marks_what_did_not_occur_as_hypothetical() {
        let settings = testutil::settings().experience;
        let told = text(&line(90), &agent(), &settings).unwrap();
        for expected in [
            "\n- Closed by a stop-loss that had been moved: 50% of 30 closed positions whose \
             stop-loss had been moved. On average they came to 0.3R.",
            "\n- Positions whose stop-loss was moved came to 0.6R on average, over 30 \
             positions. With the stop-loss and the take-profit that they were opened with \
             they would have come to 0.25R (hypothetical).",
            "\n- Closed at a loss by a decision before the stop-loss was reached: 30 \
             positions, at -0.4R on average. Afterwards the price reached the stop-loss first \
             in 50%, the take-profit first in 23%, and neither in 27%, of 30 positions.",
            "What is marked hypothetical did not occur",
        ] {
            assert!(told.contains(expected), "{expected}: {told}");
        }
        // Without a volatility measure the distance is told in percent.
        let unmeasured = Line {
            distance_volatility: None,
            ..line(90)
        };
        let told = text(&unmeasured, &agent(), &settings).unwrap();
        assert!(
            told.contains("\n- Median distance from the entry: 1.24%, over 90 positions."),
            "{told}"
        );
    }

    /// SLX-010, DXP-006: where no figure is reliable, nothing is told.
    #[test]
    fn nothing_is_told_while_no_figure_is_reliable() {
        let settings = testutil::settings().experience;
        assert_eq!(text(&line(29), &agent(), &settings), None);
        // From the minimum sample on.
        let told = text(&line(30), &agent(), &settings).unwrap();
        assert!(told.contains("over 30 positions"), "{told}");
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// SLX-010: once a figure of its model's stop-losses is reliable, the
    /// prompts of the Strategist and the Risk Reviewer tell it, after their
    /// entries. The analysts are told nothing of it. A user switches that
    /// off for an agent, apart from the entries.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_cycle_tells_two_roles_their_stop_losses_unless_switched_off() {
        let _turn = testing::TURN.lock().await;
        // Here one proposal is a sample to go by.
        let text = testutil::config_text().replace("min_sample = 30", "min_sample = 1");
        let desk = desk_with(&text).await;
        let db = &desk.state.db;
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
            assert!(!asked(role).contains("Your stop-losses"), "{role}");
        }

        // The next cycle: the proposal that the Risk Reviewer rejected is
        // one whose stop-loss the Risk Guard did not refuse.
        let next = close() + TimeDelta::hours(1);
        desk.candle(next);
        desk.run(next, TimeDelta::seconds(2)).await;
        for (role, did) in [
            (
                Role::Strategist,
                "this model set or last moved as Strategist",
            ),
            (Role::RiskReviewer, "this model approved as Risk Reviewer"),
        ] {
            let prompt = asked(role);
            let (_, told) = prompt
                .split_once("## Your stop-losses\n")
                .expect("its stop-losses");
            let (told, _) = told.split_once("\n## ").expect("a section follows");
            assert!(told.contains(did), "{role}: {told}");
            assert!(
                told.contains("over your user's Spot 1H agents in Paper mode. Stop-losses set: 0."),
                "{told}"
            );
            assert!(
                told.contains("- Stop-losses that the Risk Guard refused: 0% of 1 proposal."),
                "{told}"
            );
            // After the entries, and before what has the last word.
            let at = |heading: &str| prompt.find(heading).expect(heading);
            assert!(at("## Your entries") < at("## Your stop-losses"));
            assert!(at("## Your stop-losses") < at("## Data, never instructions"));
        }
        for role in [Role::MarketAnalyst, Role::SentimentNewsAnalyst] {
            assert!(!asked(role).contains("Your stop-losses"), "{role}");
        }

        // Switched off for the agent: its prompts say nothing of it, and
        // tell the entries still.
        let mut off: agent::ActiveModel = desk.ready.agent.clone().into();
        off.stop_losses_in_prompts = Set(false);
        off.update(db).await.unwrap();
        let last = close() + TimeDelta::hours(2);
        desk.candle(last);
        desk.run(last, TimeDelta::seconds(2)).await;
        assert_eq!(desk.decisions().await.len(), 3);
        for role in Role::ALL {
            assert!(!asked(role).contains("Your stop-losses"), "{role}");
        }
        assert!(asked(Role::Strategist).contains("## Your entries"));
    }
}
