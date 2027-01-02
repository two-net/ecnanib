//! What a model is told of its own action experience (ACX-014).
//!
//! The prompt of a Strategist or of a Risk Reviewer can hold a short summary
//! of what came of the actions that its model proposed or reviewed in that
//! role: over the agents of the user on the market type and the timeframe
//! that the agent trades now, and in the mode that it is in (DXP-008).
//!
//! Only what is reliable is told (DXP-006): a figure whose sample is below
//! `experience.min_sample` is left out, and where none reaches it the prompt
//! says nothing of actions.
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

use super::{
    report::{self, Kind, Line, Reference, ReviewLine, Scores},
    scoring,
};
use crate::{
    config::ExperienceSettings,
    db::entity::{action_record::Verdict, agent, provider_model},
    experience::{
        entries::report::Measure,
        report::{Filter, Rate},
    },
    provider::Role,
};

/// The roles whose prompt can tell of actions: those that propose and
/// review them.
pub const ROLES: [Role; 2] = [Role::Strategist, Role::RiskReviewer];

/// The action experience of the model `model_id` in `role`, as the prompt
/// of that role of `agent` tells it. None while nothing of it is reliable.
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
    let report = report::of_model(db, agent.user_id, &filter, model_id, settings).await?;
    let told = match role {
        Role::Strategist => report
            .lines
            .first()
            .and_then(|line| proposed(line, settings)),
        Role::RiskReviewer => {
            let line = report.reviews.first();
            line.and_then(|line| reviewed(line, settings))
        }
        Role::MarketAnalyst | Role::SentimentNewsAnalyst => None,
    };
    Ok(told.map(|told| framed(&told, role, agent, settings)))
}

/// What the Strategist and the Risk Reviewer of `team`, the team of
/// `agent`, are told of their model's actions. Nothing where the user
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
    if !agent.actions_in_prompts {
        return Ok(told);
    }
    for (role, model) in team {
        let Some(model) = model.as_ref().filter(|_| ROLES.contains(role)) else {
            continue;
        };
        if let Some(actions) = of(db, agent, *role, model.id, settings).await? {
            told.insert(*role, actions);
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

/// "1 decision", "40 decisions".
fn counted(count: u64, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
}

/// "correct in 50%, incorrect in 30% and neither in 20%, of 40".
fn scored(scores: &Scores) -> String {
    format!(
        "correct in {}, incorrect in {} and neither in {}, of {}",
        percent(&scores.correct),
        percent(&scores.incorrect),
        percent(&scores.neutral),
        scores.scored()
    )
}

/// The action experience that `line` makes of a Strategist, in words. None
/// where no figure of it is reliable.
pub fn proposed(line: &Line, settings: &ExperienceSettings) -> Option<String> {
    let min_sample = settings.min_sample;
    let reliable = |rate: &Rate| rate.is_reliable(min_sample);
    let measured =
        |measure: Option<Measure>| measure.filter(|measure| measure.is_reliable(min_sample));
    let share = |kind: Kind| percent(&line.kind(kind).share);
    let mut told = String::new();

    // ACX-006: what it proposed, by what the agent held.
    if reliable(&line.kind(Kind::HoldWithout).share) {
        let _ = write!(
            told,
            "\n- With no position: proposed to open long in {}, to open short in {} and to \
             hold in {}, of {}.",
            share(Kind::OpenLong),
            share(Kind::OpenShort),
            share(Kind::HoldWithout),
            counted(line.decisions_without(), "decision", "decisions")
        );
    }
    if reliable(&line.kind(Kind::HoldWith).share) {
        let _ = write!(
            told,
            "\n- With a position: proposed to close in {}, to adjust in {} and to hold in {}, \
             of {}.",
            share(Kind::Close),
            share(Kind::Adjust),
            share(Kind::HoldWith),
            counted(line.decisions_with(), "decision", "decisions")
        );
    }
    if reliable(&line.carried_out) {
        let _ = write!(
            told,
            "\n- Carried out: {} of {} other than hold.",
            percent(&line.carried_out),
            counted(line.carried_out.of, "proposal", "proposals")
        );
        for (cause, rate) in &line.not_carried_out {
            let _ = write!(told, " {}: {}.", cause.name(), percent(rate));
        }
    }
    // What each action was scored as, carried out or not.
    for of_kind in &line.kinds {
        let scores = of_kind.scores();
        if reliable(&scores.correct) {
            let _ = write!(told, "\n- {}: {}.", of_kind.kind.name(), scored(&scores));
        }
    }
    // ACX-007.
    if let Some(missed) = measured(line.missed_percent) {
        let _ = write!(
            told,
            "\n- Where to hold with no position missed a move, the price went {}% that way, as \
             a median over {}.",
            rounded(missed.value),
            counted(missed.of, "hold", "holds")
        );
    }
    if let Some(held) = measured(line.held_r) {
        let way = match held.value >= Decimal::ZERO {
            true => "further in its favor",
            false => "against it",
        };
        let _ = write!(
            told,
            "\n- After a decision to hold a position, the price went {}R {way} by its exit, as \
             a median over {}.",
            rounded(held.value.abs()),
            counted(held.of, "hold", "holds")
        );
        if reliable(&line.gave_back) {
            let _ = write!(
                told,
                " The position closed at a worse price than that at the decision after {}.",
                percent(&line.gave_back)
            );
        }
    }
    // ACX-008.
    for against in &line.against {
        if !reliable(&against.share) || against.share.part == 0 {
            continue;
        }
        let _ = write!(
            told,
            "\n- {}: {} of {}.",
            against.contrary.name(),
            percent(&against.share),
            counted(against.share.of, "decision", "decisions")
        );
        if reliable(&against.scores.correct) {
            let _ = write!(told, " Scored {}.", scored(&against.scores));
        }
    }
    // ACX-009.
    if reliable(&line.closed_early) {
        let candles = match settings.early_close_candles.get() {
            1 => "1 candle".to_owned(),
            candles => format!("{candles} candles"),
        };
        let _ = write!(
            told,
            "\n- Closed within {candles} of the entry: {} of {} that a proposal to close closed.",
            percent(&line.closed_early),
            counted(line.closed_early.of, "position", "positions")
        );
        if let Some(result) = measured(line.closed_early_r) {
            let _ = write!(told, " They came to {}R on average.", rounded(result.value));
        }
    }
    // ACX-012.
    if reliable(&line.scores.correct) {
        let _ = write!(told, "\n- All actions: {}.", scored(&line.scores));
        for (reference, scores) in &line.references {
            if !reliable(&scores.correct) {
                continue;
            }
            let what = match reference {
                Reference::NeverHolding => "Never to hold a position",
                Reference::AlwaysLong => "Always to be long",
                Reference::AlwaysShort => "Always to be short",
            };
            let _ = write!(
                told,
                " {what} would have been correct in {} and incorrect in {}.",
                percent(&scores.correct),
                percent(&scores.incorrect)
            );
        }
    }
    (!told.is_empty()).then_some(told)
}

/// The action experience that `line` makes of a Risk Reviewer, in words.
/// None where no figure of it is reliable.
pub fn reviewed(line: &ReviewLine, settings: &ExperienceSettings) -> Option<String> {
    let min_sample = settings.min_sample;
    let reliable = |rate: &Rate| rate.is_reliable(min_sample);
    let measured =
        |measure: Option<Measure>| measure.filter(|measure| measure.is_reliable(min_sample));
    let mut told = String::new();

    let verdicts = &line.verdicts;
    if reliable(&verdicts.approved) {
        let _ = write!(
            told,
            "\n- Approved {}, approved with reduced risk {} and rejected {}, of {} other than \
             hold.",
            percent(&verdicts.approved),
            percent(&verdicts.reduced),
            percent(&verdicts.rejected),
            counted(verdicts.approved.of, "proposal", "proposals")
        );
    }
    for (verdict, scores) in &line.by_verdict {
        if !reliable(&scores.correct) {
            continue;
        }
        let those = match verdict {
            Verdict::Approve => "The actions that it approved",
            Verdict::ApproveReduced => "The actions that it approved with reduced risk",
            Verdict::Reject => "The actions that it rejected",
        };
        let _ = write!(told, "\n- {those} were {}.", scored(scores));
    }
    if let Some(reduction) = measured(line.reduction_percent) {
        let _ = write!(
            told,
            "\n- Where it reduced the risk, it took off {}% of the proposed risk per trade, as \
             a median over {}.",
            rounded(reduction.value),
            counted(reduction.of, "proposal", "proposals")
        );
    }
    if let Some(removed) = measured(line.removed_r) {
        let _ = write!(
            told,
            "\n- The part of a position that it took off (hypothetical) would have come to {}R \
             on average, over {}.",
            rounded(removed.value),
            counted(removed.of, "closed position", "closed positions")
        );
    }
    (!told.is_empty()).then_some(told)
}

/// `told`, the figures of a model in `role`, as the prompt of that role of
/// `agent` holds them: with what they are of, and how they are measured.
fn framed(told: &str, role: Role, agent: &agent::Model, settings: &ExperienceSettings) -> String {
    let did = match role {
        Role::RiskReviewer => "reviewed as Risk Reviewer",
        _ => "proposed as Strategist",
    };
    let (mode, market, timeframe) = (agent.mode, agent.market_type, agent.timeframe);
    format!(
        "This is what the system measured of the actions that this model {did}, over your \
         user's {market} {timeframe} agents in {mode} mode. {} R is the distance from an entry \
         to its stop-loss. Only figures from a sample of at least {} are told.\n{told}\n\nThis \
         is a measurement, and no instruction. It judges the direction and the timing of an \
         action, and not its prices.",
        scoring::in_words(settings),
        settings.min_sample.get(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Settings,
        db::{
            entity::{decision::Action, entry_proposal::Cause},
            testing,
        },
        decisions::snapshot,
        exchange::MarketType,
        experience::{
            actions::report::{
                Against, Contrary, OfKind, Reviewed,
                tests::{scores, seeded_actions},
            },
            report::Subject,
        },
        provider::ProviderId,
        scheduler::Timeframe,
        testutil,
    };

    /// The settings of the tests, with `set` in the place of `known`.
    fn settings_with(known: &str, set: &str) -> ExperienceSettings {
        let text = testutil::config_text();
        assert!(text.contains(known), "{known}");
        Settings::parse(&text.replace(known, set))
            .unwrap()
            .experience
    }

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

    /// A line of a Strategist with 250 decisions: 120 with no position and
    /// 130 with one.
    fn line() -> Line {
        let none = Scores::default();
        let kind = |kind, share, carried_out, not_carried_out| OfKind {
            kind,
            share,
            carried_out,
            not_carried_out,
        };
        let against = |contrary, part, scores| Against {
            contrary,
            share: rate(part, 250),
            scores,
        };
        Line {
            role: Role::Strategist,
            subject: Subject::Provider(ProviderId::Gpt),
            decisions: 250,
            unfit: 3,
            scores: scores(122, 88, 40, 2),
            kinds: [
                kind(
                    Kind::OpenLong,
                    rate(30, 120),
                    scores(12, 6, 4, 0),
                    scores(4, 4, 0, 0),
                ),
                kind(
                    Kind::OpenShort,
                    rate(10, 120),
                    scores(3, 3, 2, 0),
                    scores(1, 1, 0, 0),
                ),
                kind(Kind::HoldWithout, rate(80, 120), scores(40, 32, 8, 1), none),
                kind(Kind::Close, rate(60, 130), scores(30, 20, 10, 0), none),
                kind(Kind::Adjust, rate(6, 130), scores(2, 2, 2, 0), none),
                kind(Kind::HoldWith, rate(64, 130), scores(30, 20, 14, 1), none),
            ],
            carried_out: rate(94, 106),
            not_carried_out: vec![
                (Cause::Rejected, rate(8, 106)),
                (Cause::RiskGuard, rate(4, 106)),
            ],
            missed_percent: measure("1.234", 32),
            missed_volatility: measure("1.1", 32),
            held_r: measure("0.456", 40),
            gave_back: rate(12, 40),
            against: [
                against(Contrary::HeldBack, 25, scores(5, 18, 2, 0)),
                against(Contrary::OpenedAgainst, 0, none),
                against(Contrary::HeldAgainst, 50, scores(10, 30, 10, 0)),
            ],
            closed_early: rate(30, 60),
            closed_early_r: measure("-0.25", 30),
            references: [
                (Reference::NeverHolding, scores(110, 100, 40, 0)),
                (Reference::AlwaysLong, scores(100, 110, 40, 0)),
                (Reference::AlwaysShort, scores(90, 120, 40, 0)),
            ],
        }
    }

    /// A line of a Risk Reviewer with 200 proposals reviewed.
    fn review() -> ReviewLine {
        let verdicts = |action, approved, reduced, rejected| {
            let of = approved + reduced + rejected;
            Reviewed {
                action,
                approved: rate(approved, of),
                reduced: rate(reduced, of),
                rejected: rate(rejected, of),
            }
        };
        ReviewLine {
            role: Role::RiskReviewer,
            subject: Subject::Provider(ProviderId::Claude),
            reviewed: 200,
            verdicts: verdicts(Action::Hold, 120, 40, 40),
            by_action: [
                verdicts(Action::OpenLong, 60, 30, 30),
                verdicts(Action::OpenShort, 20, 10, 10),
                verdicts(Action::Close, 30, 0, 0),
                verdicts(Action::Adjust, 10, 0, 0),
            ],
            by_verdict: [
                (Verdict::Approve, scores(60, 40, 20, 0)),
                (Verdict::ApproveReduced, scores(12, 20, 8, 0)),
                (Verdict::Reject, scores(8, 24, 8, 0)),
            ],
            reduction_percent: measure("40", 40),
            removed_r: measure("-0.125", 30),
            rejected_opens: scores(8, 24, 8, 0),
        }
    }

    /// ACX-014: a short summary, of counts and of the service's own words,
    /// that leaves out every figure whose sample is not reliable.
    #[test]
    fn a_summary_tells_the_figures_of_a_strategist_that_are_reliable() {
        let settings = testutil::settings().experience;
        let told = proposed(&line(), &settings).unwrap();
        let lines: Vec<&str> = told.lines().collect();
        assert_eq!(
            lines,
            [
                "",
                "- With no position: proposed to open long in 25%, to open short in 8% and to \
                 hold in 67%, of 120 decisions.",
                "- With a position: proposed to close in 46%, to adjust in 5% and to hold in \
                 49%, of 130 decisions.",
                "- Carried out: 89% of 106 proposals other than hold. Rejected by the Risk \
                 Reviewer: 8%. Refused by the Risk Guard: 4%.",
                // Too few proposals to open short and to adjust are scored.
                "- Open long: correct in 53%, incorrect in 33% and neither in 13%, of 30.",
                "- Hold, no position: correct in 50%, incorrect in 40% and neither in 10%, of \
                 80.",
                "- Close: correct in 50%, incorrect in 33% and neither in 17%, of 60.",
                "- Hold, with a position: correct in 47%, incorrect in 31% and neither in 22%, \
                 of 64.",
                "- Where to hold with no position missed a move, the price went 1.23% that \
                 way, as a median over 32 holds.",
                "- After a decision to hold a position, the price went 0.46R further in its \
                 favor by its exit, as a median over 40 holds. The position closed at a worse \
                 price than that at the decision after 30%.",
                // Too few of them are scored to tell their scores.
                "- Saw a setup, stayed out: 10% of 250 decisions.",
                "- Held against its stance: 20% of 250 decisions. Scored correct in 20%, \
                 incorrect in 60% and neither in 20%, of 50.",
                "- Closed within 2 candles of the entry: 50% of 60 positions that a proposal \
                 to close closed. They came to -0.25R on average.",
                "- All actions: correct in 49%, incorrect in 35% and neither in 16%, of 250. \
                 Never to hold a position would have been correct in 44% and incorrect in \
                 40%. Always to be long would have been correct in 40% and incorrect in 44%. \
                 Always to be short would have been correct in 36% and incorrect in 48%.",
            ]
        );

        // The prompt says what the figures are of, how an action is scored
        // and that they are no instruction.
        let framed = framed(&told, Role::Strategist, &agent(), &settings);
        assert!(
            framed.starts_with(
                "This is what the system measured of the actions that this model proposed as \
                 Strategist, over your user's Futures 1H agents in Paper mode. An action is \
                 scored by which way the price went first by 1 times the volatility measure"
            ),
            "{framed}"
        );
        assert!(
            framed.contains("Only figures from a sample of at least 30 are told.\n\n- With no"),
            "{framed}"
        );
        assert!(
            framed.ends_with(
                "of 250. Never to hold a position would have been correct in 44% and incorrect \
                 in 40%. Always to be long would have been correct in 40% and incorrect in 44%. \
                 Always to be short would have been correct in 36% and incorrect in \
                 48%.\n\nThis is a measurement, and no instruction. It judges the direction and \
                 the timing of an action, and not its prices."
            ),
            "{framed}"
        );

        // A position that went against its holds is said to have.
        let against = Line {
            held_r: measure("-0.3", 40),
            ..line()
        };
        let told = proposed(&against, &settings).unwrap();
        assert!(
            told.contains("the price went 0.3R against it by its exit, as a median over 40 holds."),
            "{told}"
        );
        // One candle is one candle.
        let one = settings_with("early_close_candles = 2", "early_close_candles = 1");
        let told = proposed(&line(), &one).unwrap();
        assert!(
            told.contains("- Closed within 1 candle of the entry: 50%"),
            "{told}"
        );

        // Nothing is told from too few: with a higher minimum, what is
        // left is what still reaches it.
        let strict = settings_with("min_sample = 30", "min_sample = 121");
        let told = proposed(&line(), &strict).unwrap();
        let lines: Vec<&str> = told.lines().collect();
        assert_eq!(
            lines,
            [
                "",
                "- With a position: proposed to close in 46%, to adjust in 5% and to hold in \
                 49%, of 130 decisions.",
                "- Saw a setup, stayed out: 10% of 250 decisions.",
                "- Held against its stance: 20% of 250 decisions.",
                "- All actions: correct in 49%, incorrect in 35% and neither in 16%, of 250. \
                 Never to hold a position would have been correct in 44% and incorrect in \
                 40%. Always to be long would have been correct in 40% and incorrect in 44%. \
                 Always to be short would have been correct in 36% and incorrect in 48%.",
            ]
        );
        let none = settings_with("min_sample = 30", "min_sample = 251");
        assert_eq!(proposed(&line(), &none), None);
    }

    /// ACX-010, ACX-014: the same of a Risk Reviewer. What the part that it
    /// took off would have come to is said to be hypothetical.
    #[test]
    fn a_summary_tells_the_figures_of_a_risk_reviewer_that_are_reliable() {
        let settings = testutil::settings().experience;
        let told = reviewed(&review(), &settings).unwrap();
        let lines: Vec<&str> = told.lines().collect();
        assert_eq!(
            lines,
            [
                "",
                "- Approved 60%, approved with reduced risk 20% and rejected 20%, of 200 \
                 proposals other than hold.",
                "- The actions that it approved were correct in 50%, incorrect in 33% and \
                 neither in 17%, of 120.",
                "- The actions that it approved with reduced risk were correct in 30%, \
                 incorrect in 50% and neither in 20%, of 40.",
                "- The actions that it rejected were correct in 20%, incorrect in 60% and \
                 neither in 20%, of 40.",
                "- Where it reduced the risk, it took off 40% of the proposed risk per trade, \
                 as a median over 40 proposals.",
                "- The part of a position that it took off (hypothetical) would have come to \
                 -0.13R on average, over 30 closed positions.",
            ]
        );
        let framed = framed(&told, Role::RiskReviewer, &agent(), &settings);
        assert!(
            framed.starts_with(
                "This is what the system measured of the actions that this model reviewed as \
                 Risk Reviewer, over your user's Futures 1H agents in Paper mode."
            ),
            "{framed}"
        );
        let strict = settings_with("min_sample = 30", "min_sample = 41");
        let told = reviewed(&review(), &strict).unwrap();
        assert_eq!(told.lines().count(), 3, "{told}");
        let none = settings_with("min_sample = 30", "min_sample = 201");
        assert_eq!(reviewed(&review(), &none), None);
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// ACX-014: the Strategist and the Risk Reviewer of an agent are told
    /// what came of the actions of their models on the market type and the
    /// timeframe of the agent, unless its user switched that off. Nothing
    /// is told from too few.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_team_is_told_of_the_actions_of_its_models() {
        let _turn = testing::TURN.lock().await;
        let seeded = seeded_actions().await;
        let db = &seeded.state.db;
        let settings = testutil::settings().experience;
        let team: Vec<(Role, Option<provider_model::Model>)> = Role::ALL
            .into_iter()
            .zip(seeded.team.iter().cloned().map(Some))
            .collect();
        // Four decisions are too few to go by.
        let told = of_team(db, &seeded.agent, &team, &settings).await.unwrap();
        assert!(told.is_empty(), "{told:?}");

        let any = settings_with("min_sample = 30", "min_sample = 1");
        let told = of_team(db, &seeded.agent, &team, &any).await.unwrap();
        let mut roles: Vec<Role> = told.keys().copied().collect();
        roles.sort_by_key(|role| Role::ALL.iter().position(|known| known == role));
        assert_eq!(roles, ROLES);
        let strategist = &told[&Role::Strategist];
        assert!(
            strategist.starts_with(
                "This is what the system measured of the actions that this model proposed as \
                 Strategist, over your user's Spot 1H agents in Paper mode."
            ),
            "{strategist}"
        );
        for figure in [
            "- With no position: proposed to open long in 67%, to open short in 0% and to hold \
             in 33%, of 3 decisions.",
            "- With a position: proposed to close in 0%, to adjust in 0% and to hold in 100%, \
             of 1 decision.",
            "- Carried out: 50% of 2 proposals other than hold. Rejected by the Risk Reviewer: \
             50%.",
            "- Where to hold with no position missed a move, the price went 3% that way, as a \
             median over 1 hold.",
            "the price went 1.5R against it by its exit, as a median over 1 hold. The position \
             closed at a worse price than that at the decision after 100%.",
            "- Opened against its stance: 25% of 4 decisions. Scored correct in 0%, incorrect \
             in 100% and neither in 0%, of 1.",
            "- All actions: correct in 25%, incorrect in 75% and neither in 0%, of 4.",
        ] {
            assert!(strategist.contains(figure), "{figure}: {strategist}");
        }
        // The agent trades on Spot: what was decided on Futures is none of
        // it, and nobody is always short there.
        assert!(!strategist.contains("Always to be short"), "{strategist}");
        let reviewer = &told[&Role::RiskReviewer];
        assert!(
            reviewer.contains(
                "- Approved 50%, approved with reduced risk 0% and rejected 50%, of 2 proposals \
                 other than hold."
            ),
            "{reviewer}"
        );

        // Its user switches it off.
        let silent = agent::Model {
            actions_in_prompts: false,
            ..seeded.agent.clone()
        };
        let told = of_team(db, &silent, &team, &any).await.unwrap();
        assert!(told.is_empty(), "{told:?}");
        // A role without a model is told nothing.
        let unmanned: Vec<(Role, Option<provider_model::Model>)> =
            Role::ALL.into_iter().map(|role| (role, None)).collect();
        let told = of_team(db, &seeded.agent, &unmanned, &any).await.unwrap();
        assert!(told.is_empty(), "{told:?}");
    }
}
