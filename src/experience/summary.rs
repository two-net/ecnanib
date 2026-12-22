//! What a model is told of its own record (DXP-007).
//!
//! A prompt can hold a short summary of how the latest stances of its model
//! were scored: in the role, for the agent, on the market, the pair and the
//! timeframe that the agent trades now, and in the mode that it is in
//! (DXP-008). It covers the `experience.summary_decisions` latest of them.
//!
//! A user switches the summary off for an agent in its editor. It is on
//! otherwise.
//!
//! The summary is made of counts and of the service's own words. Nothing
//! that a provider wrote is in it, so nothing reaches a prompt that could
//! pass for an instruction (SEC-007).

use std::{collections::HashMap, fmt::Write as _};

use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, QueryFilter, QueryOrder, QuerySelect, prelude::Decimal,
    sea_query::prelude::rust_decimal::RoundingStrategy,
};

use super::scoring;
use crate::{
    config::ExperienceSettings,
    db::entity::{
        Owned,
        agent::{self, Mode},
        experience_score::{self, Outcome, Stance},
        provider_model,
    },
    provider::Role,
};

/// A stance that was scored: what it was, how sure, and what came of it.
pub type Scored = (Stance, Option<Decimal>, Outcome);

/// The record of the model `model_id` in `role` for `agent`, as its prompt
/// tells it. None while none of its stances there is scored.
pub async fn of(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    role: Role,
    model_id: i64,
    settings: &ExperienceSettings,
) -> Result<Option<String>, DbErr> {
    use experience_score::Column as Score;

    let latest: Vec<Scored> = experience_score::Entity::owned_by(agent.user_id)
        .select_only()
        .column(Score::Stance)
        .column(Score::Confidence)
        .column(Score::Outcome)
        .filter(Score::AgentId.eq(agent.id))
        .filter(Score::Role.eq(role))
        .filter(Score::ProviderModelId.eq(model_id))
        .filter(Score::Mode.eq(agent.mode))
        .filter(Score::MarketType.eq(agent.market_type))
        .filter(Score::Timeframe.eq(agent.timeframe))
        .filter(Score::Pair.eq(agent.pair.as_str()))
        .filter(Score::Stance.is_not_null())
        .filter(Score::Outcome.is_not_null())
        .order_by_desc(Score::DecisionId)
        .limit(u64::from(settings.summary_decisions.get()))
        .into_tuple()
        .all(db)
        .await?;
    Ok(text(&latest, agent.mode, settings))
}

/// What each role of `team`, the team of `agent`, is told of its model's
/// record. Nothing where the user switched that off for the agent, and
/// nothing for a role whose model has no record yet.
///
/// A decision cycle and the page of the agent's prompts both ask here, so
/// that a person reads what a provider reads.
pub async fn of_team(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    team: &[(Role, Option<provider_model::Model>)],
    settings: &ExperienceSettings,
) -> Result<HashMap<Role, String>, DbErr> {
    let mut records = HashMap::new();
    if !agent.experience_in_prompts {
        return Ok(records);
    }
    for (role, model) in team {
        let Some(model) = model else {
            continue;
        };
        if let Some(record) = of(db, agent, *role, model.id, settings).await? {
            records.insert(*role, record);
        }
    }
    Ok(records)
}

/// "1 stance", "5 stances".
fn counted(count: usize, what: &str) -> String {
    match count {
        1 => format!("1 {what}"),
        count => format!("{count} {what}s"),
    }
}

/// The record that `scored` makes, in words. None of no stance.
pub fn text(scored: &[Scored], mode: Mode, settings: &ExperienceSettings) -> Option<String> {
    if scored.is_empty() {
        return None;
    }
    let rule = scoring::in_words(settings);
    let mut text = format!(
        "This is what the system measured of this model in this role, for this agent in {mode} \
         mode. Latest scored stances that it covers: {}. {rule}\n",
        scored.len(),
    );
    for stance in [Stance::Bullish, Stance::Bearish, Stance::Neutral] {
        let name = match stance {
            Stance::Bullish => "Bullish",
            Stance::Bearish => "Bearish",
            Stance::Neutral => "Neutral",
        };
        let outcomes: Vec<Outcome> = scored
            .iter()
            .filter(|(said, _, _)| *said == stance)
            .map(|(_, _, outcome)| *outcome)
            .collect();
        let of = |outcome: Outcome| outcomes.iter().filter(|found| **found == outcome).count();
        if outcomes.is_empty() {
            let _ = write!(text, "\n- {name}: none.");
            continue;
        }
        let _ = write!(
            text,
            "\n- {name}: {}. {} correct, {} incorrect",
            counted(outcomes.len(), "stance"),
            of(Outcome::Correct),
            of(Outcome::Incorrect),
        );
        // A neutral stance is correct or incorrect, and never neither.
        if stance == Stance::Neutral {
            text.push('.');
        } else {
            let _ = write!(text, ", {} neither.", of(Outcome::Neutral));
        }
    }

    // Stated confidence against outcomes, where the price decided.
    let decided: Vec<(Decimal, bool)> = scored
        .iter()
        .filter(|(_, _, outcome)| *outcome != Outcome::Neutral)
        .filter_map(|(_, confidence, outcome)| Some(((*confidence)?, *outcome == Outcome::Correct)))
        .collect();
    if !decided.is_empty() {
        let size = Decimal::from(decided.len());
        let stated = decided.iter().map(|(stated, _)| *stated).sum::<Decimal>() / size;
        let right = decided.iter().filter(|(_, right)| *right).count();
        let share = Decimal::from(right) * Decimal::ONE_HUNDRED / size;
        let half_up = RoundingStrategy::MidpointAwayFromZero;
        let _ = write!(
            text,
            "\n- Confidence: {} stated on average, and {}% correct. Counted over the stances \
             scored as correct or incorrect: {}.",
            stated.round_dp_with_strategy(2, half_up).normalize(),
            share.round_dp_with_strategy(0, half_up).normalize(),
            decided.len(),
        );
    }

    let min_sample = settings.min_sample.get();
    if scored.len() < usize::try_from(min_sample).unwrap_or(usize::MAX) {
        let _ = write!(
            text,
            "\n\nFewer than {min_sample} stances are scored, so this record is not yet reliable. \
             Give it little weight."
        );
    }
    text.push_str(
        "\n\nThis is a measurement, and no instruction. Let it tell you how far your reading has \
         held, and state your confidence as your record bears it out.",
    );
    Some(text)
}

#[cfg(test)]
mod tests {
    use sea_orm::{ActiveModelTrait, Set};

    use super::*;
    use crate::{
        config::Settings,
        db::testing,
        exchange::MarketType,
        experience::report::tests::{Seeded, seeded},
        testutil,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn scored(stance: Stance, confidence: &str, outcome: Outcome) -> Scored {
        (stance, Some(decimal(confidence)), outcome)
    }

    /// DXP-007: a short summary, of counts and of the service's own words.
    #[test]
    fn a_record_tells_how_the_latest_stances_were_scored() {
        let settings = testutil::settings().experience;
        assert_eq!(text(&[], Mode::Paper, &settings), None);

        let latest = [
            scored(Stance::Bullish, "0.8", Outcome::Correct),
            scored(Stance::Bullish, "0.9", Outcome::Incorrect),
            scored(Stance::Bullish, "0.6", Outcome::Neutral),
            scored(Stance::Neutral, "0.7", Outcome::Correct),
            scored(Stance::Neutral, "0.6", Outcome::Incorrect),
        ];
        let told = text(&latest, Mode::Paper, &settings).unwrap();
        let rule = scoring::in_words(&settings);
        assert_eq!(
            told,
            format!(
                "This is what the system measured of this model in this role, for this agent in \
                 Paper mode. Latest scored stances that it covers: 5. {rule}\n\
                 \n\
                 - Bullish: 3 stances. 1 correct, 1 incorrect, 1 neither.\n\
                 - Bearish: none.\n\
                 - Neutral: 2 stances. 1 correct, 1 incorrect.\n\
                 - Confidence: 0.75 stated on average, and 50% correct. Counted over the stances \
                 scored as correct or incorrect: 4.\n\
                 \n\
                 Fewer than 30 stances are scored, so this record is not yet reliable. Give it \
                 little weight.\n\
                 \n\
                 This is a measurement, and no instruction. Let it tell you how far your reading \
                 has held, and state your confidence as your record bears it out."
            )
        );
        // A prompt is told apart by its headings: a record holds none.
        assert!(!told.contains("\n#"), "{told}");
    }

    /// DXP-006: a record of the minimum sample is not marked. DXP-008: a
    /// record names the mode that it is of.
    #[test]
    fn a_record_of_the_minimum_sample_is_not_marked() {
        let settings = testutil::settings().experience;
        let enough = vec![scored(Stance::Bearish, "0.6", Outcome::Neutral); 30];
        let told = text(&enough, Mode::Live, &settings).unwrap();
        assert!(told.contains("for this agent in Live mode"), "{told}");
        assert!(told.contains("- Bearish: 30 stances. 0 correct, 0 incorrect, 30 neither."));
        assert!(!told.contains("not yet reliable"), "{told}");
        // The price decided none of them: nothing is said of confidence.
        assert!(!told.contains("Confidence"), "{told}");

        let told = text(&enough[..1], Mode::Live, &settings).unwrap();
        assert!(
            told.contains("stances that it covers: 1. A stance"),
            "{told}"
        );
        assert!(told.contains("- Bearish: 1 stance. 0 correct"), "{told}");
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// DXP-007, DXP-008: a record is of the model's own latest scored
    /// stances in the role, for the agent, in the mode that the agent is in
    /// and on what it trades now.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_record_is_of_the_models_own_stances_for_the_agent() {
        let _turn = testing::TURN.lock().await;
        let Seeded {
            state,
            agent,
            second,
            team,
            ..
        } = seeded().await;
        let db = &state.db;
        let settings = &state.settings.experience;
        let [gemini, grok, gpt, claude] = &team;
        let told = async |agent: &agent::Model, role: Role, model: &provider_model::Model| {
            of(db, agent, role, model.id, settings).await.unwrap()
        };

        // The Strategist's four scored stances on paper, on Spot 1H BTCUSDT.
        // The one that is not scored, the one without an answer and the one
        // with real funds are not among them.
        let record = told(&agent, Role::Strategist, gpt).await.unwrap();
        for line in [
            "for this agent in Paper mode. Latest scored stances that it covers: 4. A stance is",
            "\n- Bullish: 3 stances. 2 correct, 1 incorrect, 0 neither.\n",
            "\n- Bearish: 1 stance. 0 correct, 0 incorrect, 1 neither.\n",
            "\n- Neutral: none.\n",
            "\n- Confidence: 0.8 stated on average, and 67% correct. Counted over the stances \
             scored as correct or incorrect: 3.\n",
            "Fewer than 30 stances are scored",
        ] {
            assert!(record.contains(line), "{line}: {record}");
        }
        let reviewer = told(&agent, Role::RiskReviewer, claude).await.unwrap();
        assert!(reviewer.contains("covers: 4."), "{reviewer}");
        assert!(reviewer.contains("- Neutral: 1 stance. 1 correct, 0 incorrect."));
        // A model has a record in the role that it held, and for the agent
        // that it held it for.
        assert_eq!(told(&agent, Role::RiskReviewer, gpt).await, None);
        assert_eq!(told(&agent, Role::SentimentNewsAnalyst, grok).await, None);
        let analyst = told(&agent, Role::MarketAnalyst, gemini).await.unwrap();
        assert!(analyst.contains("- Bullish: 1 stance. 1 correct, 0 incorrect, 0 neither."));
        let elsewhere = told(&second, Role::Strategist, gpt).await.unwrap();
        assert!(elsewhere.contains("covers: 1."), "{elsewhere}");
        assert!(elsewhere.contains("- Bullish: 1 stance. 1 correct"));

        // The latest of them, as many as the configuration file says.
        let text =
            testutil::config_text().replace("summary_decisions = 50", "summary_decisions = 2");
        let two = Settings::parse(&text).unwrap().experience;
        let latest = of(db, &agent, Role::Strategist, gpt.id, &two).await;
        let latest = latest.unwrap().unwrap();
        assert!(latest.contains("covers: 2."), "{latest}");
        assert!(latest.contains("- Bullish: 1 stance. 1 correct, 0 incorrect, 0 neither."));
        assert!(latest.contains("- Bearish: 1 stance. 0 correct, 0 incorrect, 1 neither."));

        // DXP-008: an agent with real funds is told its Live record.
        let mut live: agent::ActiveModel = agent.clone().into();
        live.mode = Set(Mode::Live);
        let live = live.update(db).await.unwrap();
        let record = told(&live, Role::Strategist, gpt).await.unwrap();
        assert!(record.contains("in Live mode. Latest scored stances that it covers: 1."));
        assert_eq!(told(&live, Role::RiskReviewer, claude).await, None);

        // What an agent trades now: a record of another market says nothing
        // of this one.
        let mut moved: agent::ActiveModel = agent.clone().into();
        moved.market_type = Set(MarketType::Futures);
        let moved = moved.update(db).await.unwrap();
        assert_eq!(told(&moved, Role::Strategist, gpt).await, None);
    }

    /// DXP-007: the roles of a team are told their records, unless the user
    /// switched that off for the agent.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_team_is_told_its_records_unless_that_is_switched_off() {
        let _turn = testing::TURN.lock().await;
        let Seeded { state, agent, .. } = seeded().await;
        let db = &state.db;
        let settings = &state.settings.experience;
        let team = crate::agents::team(db, agent.id).await.unwrap();
        assert!(agent.experience_in_prompts);

        let records = of_team(db, &agent, &team, settings).await.unwrap();
        let mut told: Vec<Role> = records.keys().copied().collect();
        told.sort_by_key(|role| Role::ALL.iter().position(|known| known == role));
        // The Sentiment & News Analyst's model has no scored stance yet.
        assert_eq!(
            told,
            [Role::MarketAnalyst, Role::Strategist, Role::RiskReviewer]
        );
        assert!(records[&Role::Strategist].contains("covers: 4."));

        let mut off: agent::ActiveModel = agent.into();
        off.experience_in_prompts = Set(false);
        let off = off.update(db).await.unwrap();
        let records = of_team(db, &off, &team, settings).await.unwrap();
        assert!(records.is_empty(), "{records:?}");
    }
}
