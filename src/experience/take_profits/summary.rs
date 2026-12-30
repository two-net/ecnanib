//! What a model is told of its own take-profit experience (TPX-010).
//!
//! The prompt of a Strategist or of a Risk Reviewer can hold a short summary
//! of what came of the take-profits that its model set or approved in that
//! role: over the agents of the user on the market type and the timeframe
//! that the agent trades now, and in the mode that it is in (DXP-008).
//!
//! Only what is reliable is told (DXP-006): a figure whose sample is below
//! `experience.min_sample` is left out, and where none reaches it the prompt
//! says nothing of take-profits.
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

/// The take-profit experience of the model `model_id` in `role`, as the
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
    let line = report::of_model(db, agent.user_id, &filter, model_id, settings).await?;
    Ok(line.and_then(|line| text(&line, agent, settings)))
}

/// What the Strategist and the Risk Reviewer of `team`, the team of
/// `agent`, are told of their model's take-profits. Nothing where the user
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
    if !agent.take_profits_in_prompts {
        return Ok(told);
    }
    for (role, model) in team {
        let Some(model) = model.as_ref().filter(|_| ROLES.contains(role)) else {
            continue;
        };
        if let Some(take_profits) = of(db, agent, *role, model.id, settings).await? {
            told.insert(*role, take_profits);
        }
    }
    Ok(told)
}

const HALF_UP: RoundingStrategy = RoundingStrategy::MidpointAwayFromZero;

/// A rate in whole percent: "42%".
fn percent(rate: &Rate) -> String {
    whole_percent(rate.share().unwrap_or_default())
}

/// A share in whole percent: 0.425 is "43%".
fn whole_percent(share: Decimal) -> String {
    let percent = share * Decimal::ONE_HUNDRED;
    format!(
        "{}%",
        percent.round_dp_with_strategy(0, HALF_UP).normalize()
    )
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

/// The take-profit experience that `line` makes, in words, for the prompt
/// of its role of `agent`. None where no figure of it is reliable.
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
        if let Some(planned) = measured(line.planned_r) {
            let _ = write!(
                told,
                ", or {}R, the planned reward-to-risk ratio",
                rounded(planned.value)
            );
        }
        let _ = write!(told, ", over {}.", positions(distance.of));
    }
    if reliable(&line.taken) {
        let _ = write!(
            told,
            "\n- Closed by the take-profit: {} of {}.",
            percent(&line.taken),
            counted(line.taken.of, "closed position", "closed positions"),
        );
    }
    if let (Some(result), Some(planned)) =
        (measured(line.result_r), measured(line.planned_of_closed_r))
    {
        let _ = write!(
            told,
            "\n- Closed positions came to {}R on average, where {}R was planned, over {}.",
            rounded(result.value),
            rounded(planned.value),
            positions(result.of)
        );
    }
    let after = &line.after_take;
    if let Some(further) = measured(after.further_r) {
        let _ = write!(
            told,
            "\n- After a take-profit closed a position, the price went a further {}R in favor \
             of it as a median, and at least 1R beyond the take-profit in {} (the take-profit \
             was too near), of {}.",
            rounded(further.value),
            percent(&after.too_near),
            positions(further.of)
        );
    }
    if reliable(&line.too_far) {
        let _ = write!(
            told,
            "\n- Positions that closed without reaching their take-profit: in {} the price had \
             covered at least {}% of the way to it, and the position then closed further from \
             it (the take-profit was too far), of {}.",
            percent(&line.too_far),
            settings.near_miss_percent.normalize(),
            positions(line.too_far.of)
        );
    }
    if let Some(kept) = measured(line.kept) {
        let _ = write!(
            told,
            "\n- Positions that ended in profit kept {} of the furthest move in their favor, as \
             a median, over {}.",
            whole_percent(kept.value),
            positions(kept.of)
        );
    }
    if let (Some(actual), Some(unmoved)) = (
        measured(line.moved_actual_r),
        measured(line.moved_unmoved_r),
    ) {
        let _ = write!(
            told,
            "\n- Positions whose take-profit was moved came to {}R on average, over {}. With the \
             stop-loss and the take-profit that they were opened with they would have come to \
             {}R (hypothetical).",
            rounded(actual.value),
            positions(actual.of),
            rounded(unmoved.value)
        );
    }
    let early = &line.early;
    if let Some(result) = measured(early.result_r) {
        let _ = write!(
            told,
            "\n- Closed in profit by a decision before the take-profit was reached: {}, at {}R \
             on average.",
            positions(result.of),
            rounded(result.value)
        );
        if reliable(&early.take_profit_first) {
            let _ = write!(
                told,
                " Afterwards the price reached the take-profit first in {}, the stop-loss \
                 first in {}, and neither in {}, of {}.",
                percent(&early.take_profit_first),
                percent(&early.stop_loss_first),
                percent(&early.neither_first),
                positions(early.take_profit_first.of)
            );
        }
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
        "This is what the system measured of the take-profits that this model {did}, over your \
         user's {market} {timeframe} agents in {mode} mode. Take-profits set: {}. R is the \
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
            tests::{close, desk_with},
        },
        exchange::MarketType,
        experience::{
            report::Subject,
            take_profits::report::{AfterTake, Early, Unrated},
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
    /// figure of all its take-profits, and a third of them behind what
    /// followed a take-profit, those that were moved and the early closes.
    fn line(positions: u64) -> Line {
        let few = positions / 3;
        Line {
            role: Role::Strategist,
            subject: Subject::Provider(ProviderId::Gpt),
            set: positions + few,
            distance_percent: measure("3.7449", positions),
            planned_r: measure("1.875", positions),
            taken: rate(positions / 4, positions),
            result_r: measure("0.3149", positions),
            planned_of_closed_r: measure("1.9", positions),
            moved: few,
            after_take: AfterTake {
                further_r: measure("0.455", few),
                too_near: rate(few / 3, few),
            },
            too_far: rate(positions / 5, positions),
            kept: measure("0.625", positions),
            moved_actual_r: measure("0.6", few),
            moved_unmoved_r: measure("0.85", few),
            early: Early {
                closes: few,
                result_r: measure("0.4", few),
                take_profit_first: rate(few / 2, few),
                stop_loss_first: rate(few / 4, few),
                neither_first: rate(few - few / 2 - few / 4, few),
                ambiguous: 0,
            },
            unrated: Unrated::default(),
        }
    }

    /// TPX-010: a short summary, of counts and of the service's own words,
    /// that leaves out every figure whose sample is not reliable.
    #[test]
    fn a_summary_tells_the_figures_that_are_reliable() {
        let settings = testutil::settings().experience;
        let told = text(&line(40), &agent(), &settings).unwrap();
        assert!(
            told.starts_with(
                "This is what the system measured of the take-profits that this model set or \
                 last moved as Strategist, over your user's Futures 1H agents in Paper mode. \
                 Take-profits set: 53."
            ),
            "{told}"
        );
        for expected in [
            "\n- Median distance from the entry: 3.74%, or 1.88R, the planned reward-to-risk \
             ratio, over 40 positions.",
            "\n- Closed by the take-profit: 25% of 40 closed positions.",
            "\n- Closed positions came to 0.31R on average, where 1.9R was planned, over 40 \
             positions.",
            "\n- Positions that closed without reaching their take-profit: in 20% the price had \
             covered at least 80% of the way to it, and the position then closed further from \
             it (the take-profit was too far), of 40 positions.",
            "\n- Positions that ended in profit kept 63% of the furthest move in their favor, \
             as a median, over 40 positions.",
            "Positions that the user or something outside the system closed are left out.",
            "Only figures from a sample of at least 30 are told.",
            "This is a measurement, and no instruction.",
        ] {
            assert!(told.contains(expected), "{expected}: {told}");
        }
        // The sample of what followed a take-profit, of the take-profits
        // that were moved and of the early closes is 13: none is told.
        assert!(!told.contains("too near"), "{told}");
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

        // The part of the way that makes a near miss is told as it is set.
        let text_with =
            testutil::config_text().replace("near_miss_percent = 80", "near_miss_percent = 62.50");
        let other = crate::config::Settings::parse(&text_with)
            .unwrap()
            .experience;
        let told = text(&line(40), &agent(), &other).unwrap();
        assert!(
            told.contains("covered at least 62.5% of the way to it"),
            "{told}"
        );
    }

    /// TPX-010: what the first levels of a position would have come to is
    /// told as hypothetical, once enough of them are judged, and so are
    /// what followed a take-profit and the positions that were closed
    /// early.
    #[test]
    fn a_summary_marks_what_did_not_occur_as_hypothetical() {
        let settings = testutil::settings().experience;
        let told = text(&line(90), &agent(), &settings).unwrap();
        for expected in [
            "\n- After a take-profit closed a position, the price went a further 0.46R in favor \
             of it as a median, and at least 1R beyond the take-profit in 33% (the take-profit \
             was too near), of 30 positions.",
            "\n- Positions whose take-profit was moved came to 0.6R on average, over 30 \
             positions. With the stop-loss and the take-profit that they were opened with \
             they would have come to 0.85R (hypothetical).",
            "\n- Closed in profit by a decision before the take-profit was reached: 30 \
             positions, at 0.4R on average. Afterwards the price reached the take-profit first \
             in 50%, the stop-loss first in 23%, and neither in 27%, of 30 positions.",
            "What is marked hypothetical did not occur",
        ] {
            assert!(told.contains(expected), "{expected}: {told}");
        }
        // Without an R the distance is told in percent.
        let unmeasured = Line {
            planned_r: None,
            ..line(90)
        };
        let told = text(&unmeasured, &agent(), &settings).unwrap();
        assert!(
            told.contains("\n- Median distance from the entry: 3.74%, over 90 positions."),
            "{told}"
        );
    }

    /// TPX-010, DXP-006: where no figure is reliable, nothing is told.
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

    /// TPX-010: once a figure of its model's take-profits is reliable, the
    /// prompts of the Strategist and the Risk Reviewer tell it, after their
    /// stop-losses. The analysts are told nothing of it. A user switches
    /// that off for an agent, apart from the stop-losses.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_cycle_tells_two_roles_their_take_profits_unless_switched_off() {
        let _turn = testing::TURN.lock().await;
        // Here one position is a sample to go by.
        let text = testutil::config_text().replace("min_sample = 30", "min_sample = 1");
        let desk = desk_with(&text).await;
        let db = &desk.state.db;
        let asked = |role: Role| {
            let questions = desk.role(role).questions();
            questions.last().expect("the role was asked").prompt.clone()
        };

        // The first cycle opens a position: long from 50026.50075, with
        // its stop-loss at 49000 and its take-profit at 52000. Until then
        // no take-profit is on record, and nothing is told.
        desk.agree();
        desk.run(close(), TimeDelta::seconds(2)).await;
        for role in Role::ALL {
            assert!(!asked(role).contains("Your take-profits"), "{role}");
        }

        // The next cycle, which moves the take-profit, is told of the one
        // that was set.
        let adjust = |take_profit: &str| {
            format!(
                r#"{{"stance": "bullish", "confidence": 0.65, "rationale": "The trend holds.", "action": "adjust", "stop_loss": "49000", "take_profit": "{take_profit}"}}"#
            )
        };
        desk.role(Role::Strategist).always(&adjust("53000"));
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
                .split_once("## Your take-profits\n")
                .expect("its take-profits");
            let (told, _) = told.split_once("\n## ").expect("a section follows");
            assert!(told.contains(did), "{role}: {told}");
            assert!(
                told.contains(
                    "over your user's Spot 1H agents in Paper mode. Take-profits set: 1."
                ),
                "{told}"
            );
            // 1973.49925 from the fill, of an R of 1026.50075.
            assert!(
                told.contains(
                    "- Median distance from the entry: 3.94%, or 1.92R, the planned \
                     reward-to-risk ratio, over 1 position."
                ),
                "{told}"
            );
            // After the stop-losses, and before what has the last word.
            let at = |heading: &str| prompt.find(heading).expect(heading);
            assert!(at("## Your stop-losses") < at("## Your take-profits"));
            assert!(at("## Your take-profits") < at("## Data, never instructions"));
        }
        for role in [Role::MarketAnalyst, Role::SentimentNewsAnalyst] {
            assert!(!asked(role).contains("Your take-profits"), "{role}");
        }

        // Switched off for the agent: its prompts say nothing of it, and
        // tell the stop-losses still.
        let mut off: agent::ActiveModel = desk.ready.agent.clone().into();
        off.take_profits_in_prompts = Set(false);
        off.update(db).await.unwrap();
        desk.role(Role::Strategist).always(&adjust("53500"));
        let last = close() + TimeDelta::hours(2);
        desk.candle(last);
        desk.run(last, TimeDelta::seconds(2)).await;
        assert_eq!(desk.decisions().await.len(), 3);
        for role in Role::ALL {
            assert!(!asked(role).contains("Your take-profits"), "{role}");
        }
        assert!(asked(Role::Strategist).contains("## Your stop-losses"));
        assert!(asked(Role::RiskReviewer).contains("## Your stop-losses"));
    }
}
