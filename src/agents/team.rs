//! The team of an agent (TEAM-004 to TEAM-008): how strong a model has
//! proved in a role, the team that the measurements recommend, and the team
//! that a new agent is proposed.
//!
//! # Strength, rule 1
//!
//! The strength of a model in a role is the share of what it did there that
//! turned out well (TEAM-006):
//!
//! ```text
//! (correct + neutral / 2 + wins) / (scored + trades)
//! ```
//!
//! - `scored` is the number of its stances in the role that were scored
//!   (DXP-002): `correct` of them as correct, `neutral` as neither.
//! - `trades` is the number of closed trades whose entry decision had the
//!   model in the role (TXP-001), and `wins` those that gained after fees and
//!   funding.
//!
//! A model has a score in a role once enough of its stances there are scored:
//! `team.min_scored_decisions` of the configuration file. Below that it has
//! none, and counts as not measured.
//!
//! The experience is the user's own (ACC-004), and Paper and Live stay apart
//! (DXP-008): an agent is measured by the experience of its own mode.
//!
//! # The recommended team
//!
//! A model can be recommended for a role if its provider still lists it, the
//! user holds a valid key for its provider (TEAM-005) and it has a score in
//! the role. A provider stands in a role with its strongest such model.
//!
//! The teams that are compared give the four roles to the four providers,
//! one each (TEAM-004), in every way there is. The team's own providers, as
//! they are, are compared too. A team differs from the one that is in a role
//! only where both the model that holds the role and the one that would take
//! it have a score there. What it gains is the sum of those differences. The
//! team that gains the most is recommended, if it gains anything, and of two
//! that gain the same the one that moves fewer roles.
//!
//! So nothing is recommended that is not measured, and no recommendation
//! gives one provider a second role (TEAM-008).
//!
//! # The team of a new agent
//!
//! A new agent is proposed the default team: the initial role map of the
//! configuration file with the default model of each provider, moved as the
//! measurements say (TEAM-004). Where the file names no default model for a
//! provider, a role is proposed its provider only, and the model is the
//! user's to choose. A user who does not hold a valid key for each of the
//! four providers cannot use the default team, so the form of a new agent
//! holds [`within_reach`] of it: a provider that the user can use in each
//! role (USE-001).
//!
//! Nothing here changes an agent: [`super::apply_recommended`] does.

use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
};

use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, JoinType, QueryFilter, QuerySelect,
    prelude::{Decimal, Expr},
    sea_query::ExprTrait,
};

use crate::{
    config,
    db::entity::{
        Owned,
        agent::{self, Mode},
        credential::{self, ValidationState},
        experience_score::{self, Outcome},
        provider_model, trade,
    },
    provider::{ProviderId, Role},
};

/// The version of the rule that gives a strength score. An event of the
/// audit trail that follows from a score names it.
pub const RULE_VERSION: i32 = 1;

/// What is measured of a model in a role: of one user, in one mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Strength {
    /// Its stances in the role that were scored (DXP-002).
    pub scored: u64,
    /// Those scored as correct.
    pub correct: u64,
    /// Those scored as neither correct nor incorrect.
    pub neutral: u64,
    /// The closed trades whose entry decision had the model in the role
    /// (TXP-001).
    pub trades: u64,
    /// Those that gained after fees and funding.
    pub wins: u64,
}

impl Strength {
    /// The strength score, from 0 to 1 (TEAM-006). None while fewer than
    /// `min_scored` of its stances are scored.
    pub fn score(&self, min_scored: NonZeroU32) -> Option<Decimal> {
        if self.scored < u64::from(min_scored.get()) {
            return None;
        }
        // In halves, so that a neutral outcome counts as half of a correct
        // one and nothing is rounded.
        let halves = 2 * self.correct + self.neutral + 2 * self.wins;
        let all = 2 * (self.scored + self.trades);
        Some(Decimal::from(halves) / Decimal::from(all))
    }
}

/// What is measured of each model in each role that it held.
pub type Strengths = HashMap<(Role, i64), Strength>;

/// What is measured of the models that decided for the user `user_id` in
/// `mode`, by role and model (TEAM-006).
pub async fn strengths(
    db: &impl ConnectionTrait,
    user_id: i64,
    mode: Mode,
) -> Result<Strengths, DbErr> {
    use experience_score::Column as Stance;

    let mut strengths = Strengths::new();
    let role = || Expr::col((experience_score::Entity, Stance::Role));
    let model = || Expr::col((experience_score::Entity, Stance::ProviderModelId));

    let scored: Vec<(Role, i64, Outcome, i64)> = experience_score::Entity::owned_by(user_id)
        .select_only()
        .column(Stance::Role)
        .column(Stance::ProviderModelId)
        .column(Stance::Outcome)
        .column_as(Stance::Id.count(), "stances")
        .filter(Stance::Mode.eq(mode))
        .filter(Stance::Outcome.is_not_null())
        .group_by(role())
        .group_by(model())
        .group_by(Expr::col((experience_score::Entity, Stance::Outcome)))
        .into_tuple()
        .all(db)
        .await?;
    for (role, model, outcome, stances) in scored {
        let stances = stances.unsigned_abs();
        let strength = strengths.entry((role, model)).or_default();
        strength.scored += stances;
        match outcome {
            Outcome::Correct => strength.correct += stances,
            Outcome::Neutral => strength.neutral += stances,
            Outcome::Incorrect => {}
        }
    }

    // A trade counts for each role of the decision that opened it: the
    // stances of that decision say which model held which role.
    let entered_by = experience_score::Entity::belongs_to(trade::Entity)
        .from(Stance::DecisionId)
        .to(trade::Column::EntryDecisionId)
        .into();
    let of_trade = |column| Expr::col((trade::Entity, column));
    let gained = of_trade(trade::Column::Result)
        .sub(of_trade(trade::Column::Fees))
        .sub(of_trade(trade::Column::Funding))
        .gt(Decimal::ZERO);
    let wins = Expr::expr(Expr::case(gained, 1).finally(0)).sum();
    let traded: Vec<(Role, i64, i64, i64)> = experience_score::Entity::owned_by(user_id)
        .select_only()
        .column(Stance::Role)
        .column(Stance::ProviderModelId)
        .column_as(of_trade(trade::Column::Id).count(), "trades")
        // PostgreSQL adds whole numbers up to a `bigint` or a `numeric`.
        .column_as(wins.cast_as("bigint"), "wins")
        .join(JoinType::InnerJoin, entered_by)
        .filter(Stance::Mode.eq(mode))
        .filter(trade::Column::UserId.eq(user_id))
        .filter(trade::Column::Mode.eq(mode))
        .filter(trade::Column::ClosedAt.is_not_null())
        .filter(trade::Column::Result.is_not_null())
        .group_by(role())
        .group_by(model())
        .into_tuple()
        .all(db)
        .await?;
    for (role, model, trades, wins) in traded {
        let strength = strengths.entry((role, model)).or_default();
        strength.trades += trades.unsigned_abs();
        strength.wins += wins.unsigned_abs();
    }
    Ok(strengths)
}

/// The model that holds a role, and its score there if it has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holder {
    pub model: i64,
    pub provider: ProviderId,
    pub score: Option<Decimal>,
}

/// The strongest model of a provider that can be recommended for a role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub model: i64,
    pub score: Decimal,
}

/// The strongest model of each provider in each role, among those that can
/// be recommended.
pub type Strongest = HashMap<(Role, ProviderId), Candidate>;

/// The roles that the measurements would give to another model, with that
/// model, in the order of the roles (TEAM-006). None, if the team is as
/// strong as anything that is measured.
///
/// `current` holds the team as it is, in the order of the roles.
pub fn recommend(current: &[Option<Holder>; 4], strongest: &Strongest) -> Vec<(Role, i64)> {
    let as_it_is = current.map(|holder| holder.map(|holder| holder.provider));
    let layouts = [as_it_is]
        .into_iter()
        .chain(one_role_each().map(|layout| layout.map(Some)));

    let mut recommended: (Decimal, Vec<(Role, i64)>) = (Decimal::ZERO, Vec::new());
    for layout in layouts {
        let Some((gain, moves)) = compared(current, &layout, strongest) else {
            continue;
        };
        let (most, fewest) = (&recommended.0, recommended.1.len());
        if gain > *most || (gain == *most && gain > Decimal::ZERO && moves.len() < fewest) {
            recommended = (gain, moves);
        }
    }
    recommended.1
}

/// What the team gains with the providers of `layout` in the roles, and the
/// roles that move for it. None if the layout moves a role on no measurement.
fn compared(
    current: &[Option<Holder>; 4],
    layout: &[Option<ProviderId>; 4],
    strongest: &Strongest,
) -> Option<(Decimal, Vec<(Role, i64)>)> {
    let mut gain = Decimal::ZERO;
    let mut moves = Vec::new();
    for (index, role) in Role::ALL.into_iter().enumerate() {
        let Some(provider) = layout[index] else {
            continue;
        };
        let candidate = strongest.get(&(role, provider));
        match (current[index], candidate) {
            // The provider keeps the role. Its model gives way only to one
            // that is measured stronger.
            (Some(holder), candidate) if holder.provider == provider => {
                if let (Some(held), Some(candidate)) = (holder.score, candidate)
                    && candidate.model != holder.model
                    && candidate.score > held
                {
                    gain += candidate.score - held;
                    moves.push((role, candidate.model));
                }
            }
            // Another provider takes the role: on a measurement of both.
            (
                Some(Holder {
                    score: Some(held), ..
                }),
                Some(candidate),
            ) => {
                gain += candidate.score - held;
                moves.push((role, candidate.model));
            }
            // A role that no model holds goes to one that is measured.
            (None, Some(candidate)) => {
                gain += candidate.score;
                moves.push((role, candidate.model));
            }
            (None, None) => {}
            (Some(_), _) => return None,
        }
    }
    Some((gain, moves))
}

/// Every way to give the four roles to the four providers, one each
/// (TEAM-004), in the order of the roles.
fn one_role_each() -> impl Iterator<Item = [ProviderId; 4]> {
    let all = ProviderId::ALL;
    let any = move || all.into_iter();
    any()
        .flat_map(move |first| any().map(move |second| (first, second)))
        .flat_map(move |(first, second)| any().map(move |third| (first, second, third)))
        .flat_map(move |(first, second, third)| {
            any().map(move |fourth| [first, second, third, fourth])
        })
        .filter(|layout| shared_provider(*layout).is_none())
}

/// The provider that holds more than one role among `providers`, if one
/// does (TEAM-008): the first that does, in their order.
pub fn shared_provider(providers: impl IntoIterator<Item = ProviderId>) -> Option<ProviderId> {
    let providers: Vec<ProviderId> = providers.into_iter().collect();
    providers
        .iter()
        .enumerate()
        .find(|(index, provider)| providers[index + 1..].contains(provider))
        .map(|(_, provider)| *provider)
}

/// The providers that the user `user_id` holds a valid key for (TEAM-005).
pub async fn valid_keys(
    db: &impl ConnectionTrait,
    user_id: i64,
) -> Result<HashSet<ProviderId>, DbErr> {
    let keys = credential::Entity::owned_by(user_id)
        .filter(credential::Column::ValidationState.eq(ValidationState::Valid))
        .all(db)
        .await?;
    Ok(keys
        .into_iter()
        .filter_map(|key| key.service.provider())
        .collect())
}

/// A role of a team as it is, with what is measured of the model that holds
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub role: Role,
    pub model: Option<provider_model::Model>,
    pub strength: Strength,
    /// None while the model is not measured in the role.
    pub score: Option<Decimal>,
    /// The model that the measurements would give the role, where that is
    /// another one.
    pub recommended: Option<Recommended>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recommended {
    pub model: provider_model::Model,
    pub score: Decimal,
}

/// The team of an agent as it is and as the measurements recommend it
/// (TEAM-006), in the order of the roles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub members: Vec<Member>,
}

impl Review {
    /// The roles that the recommendation moves, each with the model that it
    /// gives the role. Empty if nothing is recommended.
    pub fn moves(&self) -> Vec<(Role, i64)> {
        let moved = |member: &Member| Some((member.role, member.recommended.as_ref()?.model.id));
        self.members.iter().filter_map(moved).collect()
    }
}

/// What is measured for a user in a mode, and the models that it names.
struct Measured {
    strengths: Strengths,
    /// The models of the catalog that have a strength, by identifier.
    models: HashMap<i64, provider_model::Model>,
    strongest: Strongest,
    min_scored: NonZeroU32,
}

impl Measured {
    async fn of(
        db: &impl ConnectionTrait,
        configuration: &config::Settings,
        user_id: i64,
        mode: Mode,
    ) -> Result<Self, DbErr> {
        let min_scored = configuration.team.min_scored_decisions;
        let strengths = strengths(db, user_id, mode).await?;
        let measured: HashSet<i64> = strengths.keys().map(|(_, model)| *model).collect();
        let models: HashMap<i64, provider_model::Model> = provider_model::Entity::find()
            .filter(provider_model::Column::Id.is_in(measured))
            .all(db)
            .await?
            .into_iter()
            .map(|model| (model.id, model))
            .collect();
        let keys = valid_keys(db, user_id).await?;

        let mut strongest = Strongest::new();
        for ((role, id), strength) in &strengths {
            let Some(model) = models.get(id) else {
                continue;
            };
            let Some(score) = strength.score(min_scored) else {
                continue;
            };
            if !model.status.is_usable() || !keys.contains(&model.provider) {
                continue;
            }
            let candidate = Candidate { model: *id, score };
            let place = strongest
                .entry((*role, model.provider))
                .or_insert(candidate);
            // Of two that score the same, the one that the catalog has held
            // for longer: the order does not depend on how they were read.
            if (score, place.model) > (place.score, *id) {
                *place = candidate;
            }
        }
        Ok(Self {
            strengths,
            models,
            strongest,
            min_scored,
        })
    }

    fn strength(&self, role: Role, model: i64) -> Strength {
        let measured = self.strengths.get(&(role, model));
        measured.copied().unwrap_or_default()
    }

    fn score(&self, role: Role, model: i64) -> Option<Decimal> {
        self.strength(role, model).score(self.min_scored)
    }
}

/// The team that the measurements of the user `user_id` in `mode` recommend
/// to an agent that has none yet, in the order of the roles (TEAM-006), each
/// with what it is measured on. None where nothing is measured well enough.
pub async fn strongest(
    db: &impl ConnectionTrait,
    configuration: &config::Settings,
    user_id: i64,
    mode: Mode,
) -> Result<Vec<(Role, Option<(Recommended, Strength)>)>, DbErr> {
    let measured = Measured::of(db, configuration, user_id, mode).await?;
    let moves: HashMap<Role, i64> = recommend(&[None; 4], &measured.strongest)
        .into_iter()
        .collect();
    let of_role = |role: Role| {
        let id = *moves.get(&role)?;
        let recommended = Recommended {
            model: measured.models.get(&id)?.clone(),
            score: measured.score(role, id)?,
        };
        Some((recommended, measured.strength(role, id)))
    };
    Ok(Role::ALL.map(|role| (role, of_role(role))).to_vec())
}

/// The team of `agent` with its strengths, and what the measurements
/// recommend in its place (TEAM-006).
pub async fn review(
    db: &impl ConnectionTrait,
    configuration: &config::Settings,
    agent: &agent::Model,
) -> Result<Review, DbErr> {
    let measured = Measured::of(db, configuration, agent.user_id, agent.mode).await?;
    let team = super::team(db, agent.id).await?;

    let mut current = [None; 4];
    for (holder, (role, model)) in current.iter_mut().zip(&team) {
        *holder = model.as_ref().map(|model| Holder {
            model: model.id,
            provider: model.provider,
            score: measured.score(*role, model.id),
        });
    }
    let moves: HashMap<Role, i64> = recommend(&current, &measured.strongest)
        .into_iter()
        .collect();

    let members = team
        .into_iter()
        .map(|(role, model)| {
            let held = model.as_ref().map(|model| model.id);
            let recommended = moves.get(&role).and_then(|id| {
                Some(Recommended {
                    model: measured.models.get(id)?.clone(),
                    score: measured.score(role, *id)?,
                })
            });
            Member {
                role,
                strength: held.map_or_else(Strength::default, |id| measured.strength(role, id)),
                score: held.and_then(|id| measured.score(role, id)),
                model,
                recommended,
            }
        })
        .collect();
    Ok(Review { members })
}

/// A role of the team that a new agent is proposed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Proposed {
    pub role: Role,
    pub provider: ProviderId,
    /// None where the catalog holds no model to propose: the user chooses.
    pub model: Option<i64>,
}

/// The team that an agent of the user `user_id` in `mode` is proposed
/// (TEAM-004), in the order of the roles: all four providers, one for each
/// role.
///
/// Until experience exists it is the initial role map of the configuration
/// file, with the default model of each provider. What is measured since
/// moves the roles as [`recommend`] says.
pub async fn default_team(
    db: &impl ConnectionTrait,
    configuration: &config::Settings,
    user_id: i64,
    mode: Mode,
) -> Result<Vec<Proposed>, DbErr> {
    let measured = Measured::of(db, configuration, user_id, mode).await?;

    let mut proposed = Vec::with_capacity(Role::ALL.len());
    let mut current = [None; 4];
    for (holder, role) in current.iter_mut().zip(Role::ALL) {
        let provider = configuration.initial_roles.get(role);
        let model = match measured.strongest.get(&(role, provider)) {
            Some(candidate) => Some(candidate.model),
            None => default_model(db, configuration, provider).await?,
        };
        *holder = model.map(|model| Holder {
            model,
            provider,
            score: measured.score(role, model),
        });
        proposed.push(Proposed {
            role,
            provider,
            model,
        });
    }
    for (role, model) in recommend(&current, &measured.strongest) {
        let moved = proposed.iter_mut().find(|proposed| proposed.role == role);
        if let (Some(proposed), Some(to)) = (moved, measured.models.get(&model)) {
            proposed.provider = to.provider;
            proposed.model = Some(model);
        }
    }
    Ok(proposed)
}

/// What the form of a new agent holds in place of `proposed`, the default
/// team, for a user who holds a valid key for `keys` only (USE-001): the
/// roles that are proposed another provider, each with that provider and
/// with its default model, if it has one.
///
/// A role takes a model only of a provider that its user holds a valid key
/// for (TEAM-005), so the default team is of no use to a user who does not
/// hold all four: the form would be refused, one role after the other.
///
/// - A role whose provider the user holds a key for keeps what it is
///   proposed.
/// - Any other role is proposed a provider that the user does hold a key
///   for: the one that holds the fewest roles so far, and of two that hold
///   as many the first. A provider with a default model stands in before
///   one without: its role can be sent as it is.
/// - For a user who holds no key at all, the role keeps what it is proposed:
///   there is nothing that the user could use in its place.
///
/// One provider then holds more than one role, which stays the user's to
/// choose (TEAM-008): nothing here makes that choice.
pub async fn within_reach(
    db: &impl ConnectionTrait,
    configuration: &config::Settings,
    proposed: &[Proposed],
    keys: &HashSet<ProviderId>,
) -> Result<Vec<Proposed>, DbErr> {
    let kept = |role: &&Proposed| keys.contains(&role.provider);
    // The default team as it is: nothing is asked of the catalog.
    if proposed.iter().all(|role| kept(&role)) {
        return Ok(Vec::new());
    }
    let mut held: HashMap<ProviderId, usize> = HashMap::new();
    for role in proposed.iter().filter(kept) {
        *held.entry(role.provider).or_default() += 1;
    }
    let mut usable = Vec::new();
    for provider in ProviderId::ALL {
        if keys.contains(&provider) {
            usable.push((provider, default_model(db, configuration, provider).await?));
        }
    }
    if usable.iter().any(|(_, model)| model.is_some()) {
        usable.retain(|(_, model)| model.is_some());
    }
    let mut stand_ins = Vec::new();
    for role in proposed.iter().filter(|role| !kept(role)) {
        let roles = |provider: &ProviderId| held.get(provider).copied().unwrap_or_default();
        // Of two that hold as many, `min_by_key` takes the first.
        let fewest = usable.iter().min_by_key(|(provider, _)| roles(provider));
        let Some(&(provider, model)) = fewest else {
            break;
        };
        *held.entry(provider).or_default() += 1;
        stand_ins.push(Proposed {
            role: role.role,
            provider,
            model,
        });
    }
    Ok(stand_ins)
}

/// The model of `provider` that the configuration file names as its default,
/// if the catalog holds it and its provider still lists it.
async fn default_model(
    db: &impl ConnectionTrait,
    configuration: &config::Settings,
    provider: ProviderId,
) -> Result<Option<i64>, DbErr> {
    let named = &configuration.providers.get(provider).default_model;
    if named.is_empty() {
        return Ok(None);
    }
    let model = provider_model::Entity::find()
        .filter(provider_model::Column::Provider.eq(provider))
        .filter(provider_model::Column::ModelId.eq(named.as_str()))
        .one(db)
        .await?;
    Ok(model
        .filter(|model| model.status.is_usable())
        .map(|model| model.id))
}

#[cfg(test)]
pub mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use chrono::TimeDelta;
    use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};

    use super::*;
    use crate::{
        agents::{
            self,
            tests::{PROVIDERS, Ready, config_with, keys, now, ready, restarted, service_with},
        },
        db::{
            entity::{decision, prompt_version, user},
            testing,
        },
    };

    use ProviderId::{Claude, Gemini, Gpt, Grok};
    use Role::{MarketAnalyst, RiskReviewer, SentimentNewsAnalyst, Strategist};

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn at_least(count: u32) -> NonZeroU32 {
        NonZeroU32::new(count).unwrap()
    }

    /// TEAM-006: the share of what a model did in a role that turned out
    /// well, once enough of it is scored.
    #[test]
    fn a_strength_is_the_share_that_turned_out_well() {
        let strength = Strength {
            scored: 10,
            correct: 6,
            neutral: 2,
            trades: 0,
            wins: 0,
        };
        // Six correct, and two that count half: seven of ten.
        assert_eq!(strength.score(at_least(10)), Some(decimal("0.7")));
        assert_eq!(strength.score(at_least(1)), Some(decimal("0.7")));
        // Below the minimum there is no score, whatever was scored.
        assert_eq!(strength.score(at_least(11)), None);

        // Trades count with the stances: 6 + 1 + 3 of 10 + 4.
        let traded = Strength {
            trades: 4,
            wins: 3,
            ..strength
        };
        let score = traded.score(at_least(10)).unwrap();
        assert_eq!(score.round_dp(4), decimal("0.7143"));
        // The minimum is of scored decisions: trades do not make up for it.
        assert_eq!(traded.score(at_least(11)), None);

        let all_wrong = Strength {
            scored: 5,
            ..Default::default()
        };
        assert_eq!(all_wrong.score(at_least(5)), Some(Decimal::ZERO));
        let all_right = Strength {
            scored: 5,
            correct: 5,
            trades: 2,
            wins: 2,
            ..Default::default()
        };
        assert_eq!(all_right.score(at_least(5)), Some(Decimal::ONE));
        let neither = Strength {
            scored: 5,
            neutral: 5,
            ..Default::default()
        };
        assert_eq!(neither.score(at_least(5)), Some(decimal("0.5")));
        // Nothing is measured of a model that never held the role.
        assert_eq!(Strength::default().score(at_least(1)), None);
        assert_eq!(RULE_VERSION, 1);
    }

    /// TEAM-004: every way to give four roles to four providers, one each.
    #[test]
    fn the_four_providers_take_one_role_each_in_every_way() {
        let layouts: Vec<[ProviderId; 4]> = one_role_each().collect();
        assert_eq!(layouts.len(), 24);
        let distinct: HashSet<[ProviderId; 4]> = layouts.iter().copied().collect();
        assert_eq!(distinct.len(), 24);
        for layout in &layouts {
            for provider in ProviderId::ALL {
                assert!(layout.contains(&provider), "{layout:?}");
            }
        }
        assert_eq!(layouts[0], ProviderId::ALL);
    }

    /// TEAM-008.
    #[test]
    fn a_provider_in_more_than_one_role_is_found() {
        assert_eq!(shared_provider([Gemini, Grok, Gpt, Claude]), None);
        assert_eq!(
            shared_provider([Gemini, Grok, Gemini, Claude]),
            Some(Gemini)
        );
        assert_eq!(shared_provider([Gpt, Claude, Claude, Claude]), Some(Claude));
        // The first that does, in the order of the roles.
        assert_eq!(shared_provider([Grok, Gpt, Gpt, Grok]), Some(Grok));
        assert_eq!(shared_provider([]), None);
        assert_eq!(shared_provider([Gpt]), None);
    }

    /// The model `model` of `provider` in a role, with its score there.
    fn holder(model: i64, provider: ProviderId, score: Option<&str>) -> Option<Holder> {
        Some(Holder {
            model,
            provider,
            score: score.map(decimal),
        })
    }

    /// The team of the initial role map: the models 1 to 4, with `scores`.
    fn team(scores: [Option<&str>; 4]) -> [Option<Holder>; 4] {
        [
            holder(1, Gemini, scores[0]),
            holder(2, Grok, scores[1]),
            holder(3, Gpt, scores[2]),
            holder(4, Claude, scores[3]),
        ]
    }

    fn strongest(candidates: &[(Role, ProviderId, i64, &str)]) -> Strongest {
        candidates
            .iter()
            .map(|(role, provider, model, score)| {
                let candidate = Candidate {
                    model: *model,
                    score: decimal(score),
                };
                ((*role, *provider), candidate)
            })
            .collect()
    }

    /// TEAM-004, TEAM-006: nothing is recommended that is not measured.
    #[test]
    fn nothing_is_recommended_on_no_measurement() {
        let none: Vec<(Role, i64)> = Vec::new();
        // No experience at all: the team stays as it is.
        assert_eq!(recommend(&team([None; 4]), &Strongest::new()), none);

        // Each model is measured where it is, and nowhere else.
        let measured = team([Some("0.4"), Some("0.5"), Some("0.6"), Some("0.7")]);
        let where_they_are = strongest(&[
            (MarketAnalyst, Gemini, 1, "0.4"),
            (SentimentNewsAnalyst, Grok, 2, "0.5"),
            (Strategist, Gpt, 3, "0.6"),
            (RiskReviewer, Claude, 4, "0.7"),
        ]);
        assert_eq!(recommend(&measured, &where_they_are), none);

        // Claude is strong as Strategist, but the model that holds the role
        // is not measured there: nothing says that Claude is stronger.
        let unmeasured = team([Some("0.4"), Some("0.5"), None, Some("0.7")]);
        let elsewhere = strongest(&[
            (Strategist, Claude, 4, "0.9"),
            (RiskReviewer, Gpt, 3, "0.9"),
            (RiskReviewer, Claude, 4, "0.7"),
        ]);
        assert_eq!(recommend(&unmeasured, &elsewhere), none);

        // GPT is strong as Risk Reviewer, but is not measured anywhere that
        // Claude would leave it room: one provider takes no second role.
        let one_sided = strongest(&[
            (Strategist, Gpt, 3, "0.6"),
            (RiskReviewer, Gpt, 3, "0.9"),
            (RiskReviewer, Claude, 4, "0.7"),
        ]);
        assert_eq!(recommend(&measured, &one_sided), none);
    }

    /// TEAM-006: two providers change roles where both are measured in both
    /// and the team gains by it.
    #[test]
    fn a_measured_exchange_is_recommended() {
        let current = team([Some("0.4"), Some("0.5"), Some("0.55"), Some("0.6")]);
        let both = strongest(&[
            (Strategist, Gpt, 3, "0.55"),
            (Strategist, Claude, 4, "0.7"),
            (RiskReviewer, Claude, 4, "0.6"),
            (RiskReviewer, Gpt, 3, "0.65"),
        ]);
        assert_eq!(
            recommend(&current, &both),
            [(Strategist, 4), (RiskReviewer, 3)]
        );

        // One role may lose, if the team gains: 0.15 against 0.05.
        let uneven = strongest(&[
            (Strategist, Gpt, 3, "0.55"),
            (Strategist, Claude, 4, "0.7"),
            (RiskReviewer, Claude, 4, "0.6"),
            (RiskReviewer, Gpt, 3, "0.55"),
        ]);
        assert_eq!(
            recommend(&current, &uneven),
            [(Strategist, 4), (RiskReviewer, 3)]
        );

        // Nothing is gained: the team stays as it is.
        let even = strongest(&[
            (Strategist, Claude, 4, "0.7"),
            (RiskReviewer, Gpt, 3, "0.45"),
        ]);
        let none: Vec<(Role, i64)> = Vec::new();
        assert_eq!(recommend(&current, &even), none);
        let worse = strongest(&[
            (Strategist, Claude, 4, "0.5"),
            (RiskReviewer, Gpt, 3, "0.5"),
        ]);
        assert_eq!(recommend(&current, &worse), none);

        // Three providers move in a ring, with another model of one.
        let ring = strongest(&[
            (MarketAnalyst, Gpt, 3, "0.8"),
            (Strategist, Claude, 9, "0.75"),
            (RiskReviewer, Gemini, 1, "0.7"),
        ]);
        assert_eq!(
            recommend(&current, &ring),
            [(MarketAnalyst, 3), (Strategist, 9), (RiskReviewer, 1)]
        );
    }

    /// TEAM-006: a provider keeps its role and takes a stronger model of its
    /// own, also in a team that it holds two roles of (TEAM-008).
    #[test]
    fn a_stronger_model_of_the_same_provider_is_recommended() {
        let current = team([Some("0.4"), Some("0.5"), Some("0.55"), Some("0.6")]);
        let newer = strongest(&[(Strategist, Gpt, 30, "0.65")]);
        assert_eq!(recommend(&current, &newer), [(Strategist, 30)]);
        // Not for one that scores the same, or lower.
        let none: Vec<(Role, i64)> = Vec::new();
        let same = strongest(&[(Strategist, Gpt, 30, "0.55")]);
        assert_eq!(recommend(&current, &same), none);
        // Not while the model that holds the role is not measured there.
        let unmeasured = team([Some("0.4"), Some("0.5"), None, Some("0.6")]);
        assert_eq!(recommend(&unmeasured, &newer), none);

        // The user gave GPT two roles. It keeps both, each with its
        // strongest model there.
        let shared = [
            holder(3, Gpt, Some("0.5")),
            holder(2, Grok, Some("0.5")),
            holder(3, Gpt, Some("0.55")),
            holder(4, Claude, Some("0.6")),
        ];
        assert_eq!(recommend(&shared, &newer), [(Strategist, 30)]);
        // A team of four providers that is measured stronger is recommended
        // in its place: no recommendation gives a provider a second role.
        let four = strongest(&[
            (MarketAnalyst, Gemini, 1, "0.7"),
            (Strategist, Gpt, 30, "0.65"),
        ]);
        assert_eq!(
            recommend(&shared, &four),
            [(MarketAnalyst, 1), (Strategist, 30)]
        );
    }

    /// Of two teams that gain the same, the one that moves fewer roles.
    #[test]
    fn of_two_equal_gains_the_fewer_moves_are_recommended() {
        let current = team([Some("0.4"), Some("0.5"), Some("0.5"), Some("0.5")]);
        // A stronger model of GPT gains 0.2. So does the exchange of GPT and
        // Claude with it: 0.1 and 0.1.
        let equal = strongest(&[
            (Strategist, Gpt, 30, "0.7"),
            (Strategist, Claude, 4, "0.6"),
            (RiskReviewer, Claude, 4, "0.5"),
            (RiskReviewer, Gpt, 30, "0.6"),
        ]);
        assert_eq!(recommend(&current, &equal), [(Strategist, 30)]);
    }

    /// A role that no model holds goes to one that is measured there.
    #[test]
    fn an_empty_role_goes_to_a_measured_model() {
        let mut current = team([Some("0.4"), Some("0.5"), Some("0.5"), Some("0.5")]);
        current[2] = None;
        let measured = strongest(&[(Strategist, Gpt, 3, "0.3")]);
        assert_eq!(recommend(&current, &measured), [(Strategist, 3)]);
        let none: Vec<(Role, i64)> = Vec::new();
        assert_eq!(recommend(&current, &Strongest::new()), none);
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// A candle for each decision of the tests: an agent has one decision
    /// for each candle.
    static CANDLE: AtomicI64 = AtomicI64::new(0);

    async fn prompt(db: &DatabaseConnection, agent: &agent::Model, role: Role) -> i64 {
        let stored = prompt_version::Entity::find()
            .filter(prompt_version::Column::MarketType.eq(agent.market_type))
            .filter(prompt_version::Column::Timeframe.eq(agent.timeframe))
            .filter(prompt_version::Column::Role.eq(role))
            .one(db)
            .await
            .unwrap();
        if let Some(stored) = stored {
            return stored.id;
        }
        prompt_version::ActiveModel {
            market_type: Set(agent.market_type),
            timeframe: Set(agent.timeframe),
            role: Set(role),
            version: Set(1),
            text: Set("Decide.".to_owned()),
            created_by: Set(None),
            created_at: Set(now()),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap()
        .id
    }

    /// Records `count` decisions of `agent` in which `model` held `role`,
    /// each with its stance scored as `outcome`, and returns them.
    pub async fn scored(
        db: &DatabaseConnection,
        agent: &agent::Model,
        role: Role,
        model: &provider_model::Model,
        outcome: Option<Outcome>,
        count: usize,
    ) -> Vec<decision::Model> {
        let prompt = prompt(db, agent, role).await;
        let mut decisions = Vec::with_capacity(count);
        for _ in 0..count {
            let candle = now() + TimeDelta::minutes(CANDLE.fetch_add(1, Ordering::SeqCst));
            let decision = decision::ActiveModel {
                user_id: Set(agent.user_id),
                agent_id: Set(agent.id),
                mode: Set(agent.mode),
                candle_close_at: Set(candle),
                status: Set(decision::Status::Completed),
                action: Set(Some(decision::Action::Hold)),
                final_decision: Set(None),
                computed: Set(None),
                made: Set(None),
                risk_guard: Set(None),
                ai_cost: Set(None),
                started_at: Set(candle),
                finished_at: Set(Some(candle)),
                ..Default::default()
            }
            .insert(db)
            .await
            .unwrap();
            experience_score::ActiveModel {
                user_id: Set(agent.user_id),
                agent_id: Set(agent.id),
                decision_id: Set(decision.id),
                role: Set(role),
                provider: Set(model.provider),
                provider_model_id: Set(model.id),
                prompt_version_id: Set(prompt),
                mode: Set(agent.mode),
                market_type: Set(agent.market_type),
                timeframe: Set(agent.timeframe),
                pair: Set(agent.pair.clone()),
                stance: Set(Some(experience_score::Stance::Bullish)),
                confidence: Set(Some(decimal("0.7"))),
                outcome: Set(outcome),
                rule_version: Set(outcome.map(|_| 1)),
                scored_at: Set(outcome.map(|_| candle)),
                ..Default::default()
            }
            .insert(db)
            .await
            .unwrap();
            decisions.push(decision);
        }
        decisions
    }

    /// Records a trade of `agent` that `decision` opened. It is closed with
    /// `result` before the fees of 1 and the funding of 0.5, or still open.
    pub async fn traded(
        db: &DatabaseConnection,
        agent: &agent::Model,
        decision: &decision::Model,
        result: Option<&str>,
    ) {
        trade::ActiveModel {
            user_id: Set(agent.user_id),
            agent_id: Set(agent.id),
            mode: Set(agent.mode),
            market_type: Set(agent.market_type),
            pair: Set(agent.pair.clone()),
            direction: Set(trade::Direction::Long),
            entry_decision_id: Set(Some(decision.id)),
            strategist_model_id: Set(None),
            risk_reviewer_model_id: Set(None),
            quantity: Set(decimal("0.015")),
            entry_price: Set(decimal("67123.4")),
            exit_price: Set(result.map(|_| decimal("67500"))),
            result: Set(result.map(decimal)),
            fees: Set(decimal("1")),
            funding: Set(decimal("0.5")),
            opened_at: Set(decision.candle_close_at),
            closed_at: Set(result.map(|_| decision.candle_close_at)),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap();
    }

    /// Records that `model` proved itself in `role` for `agent`: `correct`
    /// of `count` scored stances were correct, and the rest incorrect.
    pub async fn proved(
        db: &DatabaseConnection,
        agent: &agent::Model,
        role: Role,
        model: &provider_model::Model,
        correct: usize,
        count: usize,
    ) {
        scored(db, agent, role, model, Some(Outcome::Correct), correct).await;
        let rest = count - correct;
        scored(db, agent, role, model, Some(Outcome::Incorrect), rest).await;
    }

    /// The configuration file with a minimum of `count` scored decisions.
    pub fn config_with_minimum(count: u32) -> String {
        config_with(
            "min_scored_decisions = 30",
            &format!("min_scored_decisions = {count}"),
        )
    }

    /// The configuration file `text` with each of `models` as the default
    /// model of its provider, as an operator names it.
    pub fn with_default_models(mut text: String, models: &[provider_model::Model]) -> String {
        const EMPTY: &str = "default_model = \"\"";
        for model in models {
            let section = format!("[providers.{}]", model.provider);
            let section = text.find(&section).expect("the provider has a section");
            let at = section + text[section..].find(EMPTY).expect("no default model yet");
            let named = format!("default_model = \"{}\"", model.model_id);
            text.replace_range(at..at + EMPTY.len(), &named);
        }
        text
    }

    async fn set_mode(db: &DatabaseConnection, agent: &agent::Model, mode: Mode) -> agent::Model {
        let mut changed: agent::ActiveModel = agent.clone().into();
        changed.mode = Set(mode);
        changed.update(db).await.unwrap()
    }

    /// TEAM-006: what is measured is the user's own experience, of one mode,
    /// by role and model.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn strengths_are_the_users_own_of_one_mode() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service_with(&config_with_minimum(4)).await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        let [gemini, grok, gpt, claude] = &team;
        assert_eq!(
            strengths(db, user.id, Mode::Paper).await.unwrap(),
            HashMap::new()
        );

        // Four stances of GPT as Strategist: two correct, one neither and
        // one incorrect. One that is not scored yet does not count.
        let correct = scored(db, &agent, Strategist, gpt, Some(Outcome::Correct), 2).await;
        scored(db, &agent, Strategist, gpt, Some(Outcome::Neutral), 1).await;
        let wrong = scored(db, &agent, Strategist, gpt, Some(Outcome::Incorrect), 1).await;
        scored(db, &agent, Strategist, gpt, None, 3).await;
        // Its trades: one that gained after fees and funding, one that the
        // fees ate, one that lost and one that is still open.
        traded(db, &agent, &correct[0], Some("12.5")).await;
        traded(db, &agent, &correct[1], Some("1.5")).await;
        traded(db, &agent, &wrong[0], Some("-8")).await;
        traded(db, &agent, &wrong[0], None).await;
        // Claude held another role in the first of those decisions.
        experience_score::ActiveModel {
            user_id: Set(user.id),
            agent_id: Set(agent.id),
            decision_id: Set(correct[0].id),
            role: Set(RiskReviewer),
            provider: Set(Claude),
            provider_model_id: Set(claude.id),
            prompt_version_id: Set(prompt(db, &agent, RiskReviewer).await),
            mode: Set(Mode::Paper),
            market_type: Set(agent.market_type),
            timeframe: Set(agent.timeframe),
            pair: Set(agent.pair.clone()),
            stance: Set(Some(experience_score::Stance::Neutral)),
            confidence: Set(Some(decimal("0.5"))),
            outcome: Set(Some(Outcome::Incorrect)),
            rule_version: Set(Some(1)),
            scored_at: Set(Some(now())),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap();

        let measured = strengths(db, user.id, Mode::Paper).await.unwrap();
        let strategist = Strength {
            scored: 4,
            correct: 2,
            neutral: 1,
            trades: 3,
            wins: 1,
        };
        let reviewer = Strength {
            scored: 1,
            correct: 0,
            neutral: 0,
            trades: 1,
            wins: 1,
        };
        let expected: Strengths = HashMap::from([
            ((Strategist, gpt.id), strategist),
            ((RiskReviewer, claude.id), reviewer),
        ]);
        assert_eq!(measured, expected);
        // 2 + 0.5 + 1 of 4 + 3.
        assert_eq!(strategist.score(at_least(4)), Some(decimal("0.5")));

        // DXP-008: what was measured on paper says nothing about Live.
        assert_eq!(
            strengths(db, user.id, Mode::Live).await.unwrap(),
            HashMap::new()
        );
        let live = set_mode(db, &agent, Mode::Live).await;
        proved(db, &live, MarketAnalyst, gemini, 1, 2).await;
        let live_only = Strength {
            scored: 2,
            correct: 1,
            ..Default::default()
        };
        assert_eq!(
            strengths(db, user.id, Mode::Live).await.unwrap(),
            HashMap::from([((MarketAnalyst, gemini.id), live_only)])
        );
        assert_eq!(strengths(db, user.id, Mode::Paper).await.unwrap(), expected);

        // ACC-004: another user's experience is no experience of this one.
        let other = testing::account(db, "bob", now()).await;
        assert_eq!(
            strengths(db, other.id, Mode::Paper).await.unwrap(),
            HashMap::new()
        );
        keys(&state, &other, &PROVIDERS).await;
        let form = agents::tests::form(&state, &team);
        let theirs = agents::create(&state, &other, &form, now()).await.unwrap();
        proved(db, &theirs, SentimentNewsAnalyst, grok, 3, 3).await;
        assert_eq!(strengths(db, user.id, Mode::Paper).await.unwrap(), expected);
        assert_eq!(strengths(db, other.id, Mode::Paper).await.unwrap().len(), 1);
    }

    /// The models that hold the roles, as a review shows them.
    fn recommended(review: &Review) -> Vec<(Role, i64)> {
        review.moves()
    }

    /// Gives `user` everything that an exchange of GPT and Claude between
    /// the Strategist and the Risk Reviewer is recommended on: both are
    /// measured in both roles, and each is stronger in the other's.
    pub async fn measured_exchange(
        db: &DatabaseConnection,
        agent: &agent::Model,
        team: &[provider_model::Model; 4],
    ) {
        let [_, _, gpt, claude] = team;
        proved(db, agent, Strategist, gpt, 2, 4).await;
        proved(db, agent, Strategist, claude, 4, 4).await;
        proved(db, agent, RiskReviewer, claude, 2, 4).await;
        proved(db, agent, RiskReviewer, gpt, 3, 4).await;
    }

    /// TEAM-005, TEAM-006: the team of an agent with its strengths, and the
    /// recommendation, which names only what can take the role.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_review_shows_strengths_and_recommends_what_can_take_a_role() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service_with(&config_with_minimum(4)).await;
        let db = &state.db;
        let Ready { user, team, agent } = ready(&state).await;
        let [gemini, _, gpt, claude] = &team;
        let reviewed = || async { review(db, &state.settings, &agent).await.unwrap() };

        // Nothing is measured: every role is as it is, with no score.
        let review = reviewed().await;
        let roles: Vec<Role> = review.members.iter().map(|member| member.role).collect();
        assert_eq!(roles, Role::ALL);
        for (member, model) in review.members.iter().zip(&team) {
            assert_eq!(member.model.as_ref(), Some(model));
            assert_eq!(member.strength, Strength::default());
            assert_eq!((member.score, &member.recommended), (None, &None));
        }
        assert_eq!(recommended(&review), []);

        // Three stances are fewer than the minimum of four.
        proved(db, &agent, MarketAnalyst, gemini, 3, 3).await;
        let review = reviewed().await;
        assert_eq!(review.members[0].strength.scored, 3);
        assert_eq!(review.members[0].score, None);

        measured_exchange(db, &agent, &team).await;
        let review = reviewed().await;
        assert_eq!(review.members[2].score, Some(decimal("0.5")));
        assert_eq!(review.members[3].score, Some(decimal("0.5")));
        assert_eq!(
            recommended(&review),
            [(Strategist, claude.id), (RiskReviewer, gpt.id)]
        );
        let to = review.members[2].recommended.as_ref().unwrap();
        assert_eq!((&to.model, to.score), (claude, Decimal::ONE));
        let to = review.members[3].recommended.as_ref().unwrap();
        assert_eq!((&to.model, to.score), (gpt, decimal("0.75")));
        assert_eq!(review.members[0].recommended, None);

        // For an agent that has no team yet, each role with what its best
        // model is measured on. A role that nothing is measured well enough
        // in has none.
        let best = super::strongest(db, &state.settings, user.id, Mode::Paper).await;
        let best: Vec<_> = best
            .unwrap()
            .into_iter()
            .map(|(role, found)| {
                (
                    role,
                    found.map(|(to, strength)| (to.model.id, to.score, strength.scored)),
                )
            })
            .collect();
        assert_eq!(
            best,
            [
                (MarketAnalyst, None),
                (SentimentNewsAnalyst, None),
                (Strategist, Some((claude.id, Decimal::ONE, 4))),
                (RiskReviewer, Some((gpt.id, decimal("0.75"), 4))),
            ]
        );
        // What is measured is the user's own, and of one mode (DXP-008).
        for (user, mode) in [(user.id, Mode::Live), (user.id + 1_000, Mode::Paper)] {
            let none = super::strongest(db, &state.settings, user, mode)
                .await
                .unwrap();
            assert!(none.iter().all(|(_, found)| found.is_none()), "{none:?}");
        }

        // TEAM-005: without a valid key for GPT, none of its models is
        // recommended for a role.
        agents::tests::set_validity(
            db,
            &user,
            credential::Service::Gpt,
            ValidationState::Invalid,
        )
        .await;
        assert_eq!(recommended(&reviewed().await), []);
        agents::tests::set_validity(db, &user, credential::Service::Gpt, ValidationState::Valid)
            .await;
        assert_eq!(recommended(&reviewed().await).len(), 2);

        // CAT-007: nor is a model that its provider no longer lists.
        agents::tests::set_status(db, claude, provider_model::Status::Removed).await;
        assert_eq!(recommended(&reviewed().await), []);
        agents::tests::set_status(db, claude, provider_model::Status::Deprecated).await;
        assert_eq!(recommended(&reviewed().await).len(), 2);

        // DXP-008: a Live agent is measured by Live experience, and has
        // none yet.
        let live = set_mode(db, &agent, Mode::Live).await;
        let review = super::review(db, &state.settings, &live).await.unwrap();
        assert_eq!(recommended(&review), []);
        assert_eq!(review.members[2].strength, Strength::default());
    }

    /// The team that `user` is proposed on paper: the provider and the model
    /// of each role.
    async fn proposed(
        state: &crate::AppState,
        user: &user::Model,
    ) -> Vec<(ProviderId, Option<i64>)> {
        let team = default_team(&state.db, &state.settings, user.id, Mode::Paper).await;
        let team = team.unwrap();
        let roles: Vec<Role> = team.iter().map(|proposed| proposed.role).collect();
        assert_eq!(roles, Role::ALL);
        team.into_iter()
            .map(|proposed| (proposed.provider, proposed.model))
            .collect()
    }

    /// TEAM-004: the default team uses all four providers, one for each
    /// role: the initial role map until experience exists, and then what is
    /// measured.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_default_team_is_the_role_map_until_strength_is_measured() {
        let _turn = testing::TURN.lock().await;
        // The template names no default model: a provider is proposed for
        // each role, and the model is the user's to choose.
        let (state, _) = service_with(&config_with_minimum(4)).await;
        let Ready { user, team, agent } = ready(&state).await;
        let [gemini, grok, gpt, claude] = &team;
        assert_eq!(
            proposed(&state, &user).await,
            [(Gemini, None), (Grok, None), (Gpt, None), (Claude, None)]
        );

        // With a default model for each provider, as an operator names it.
        // Another role map: any assignment of the four is followed.
        let text = with_default_models(config_with_minimum(4), &team)
            .replace("strategist = \"gpt\"", "strategist = \"claude\"")
            .replace("risk_reviewer = \"claude\"", "risk_reviewer = \"gpt\"");
        let state = restarted(&state, &text);
        let db = &state.db;
        let by_the_map = [
            (Gemini, Some(gemini.id)),
            (Grok, Some(grok.id)),
            (Claude, Some(claude.id)),
            (Gpt, Some(gpt.id)),
        ];
        assert_eq!(proposed(&state, &user).await, by_the_map);
        // It needs no key: a user who has none is proposed the same team.
        let keyless = testing::account(db, "bob", now()).await;
        assert_eq!(proposed(&state, &keyless).await, by_the_map);

        // A default model that the catalog does not hold, or that its
        // provider no longer lists, is not proposed.
        agents::tests::set_status(db, grok, provider_model::Status::Removed).await;
        let without = proposed(&state, &user).await;
        assert_eq!(without[1], (Grok, None));
        agents::tests::set_status(db, grok, provider_model::Status::Active).await;

        // Another model of Gemini proves itself as Market Analyst: it is
        // proposed in place of the default model, which is not measured.
        let newer = agents::tests::model(db, Gemini, "gemini-test-2").await;
        proved(db, &agent, MarketAnalyst, &newer, 3, 4).await;
        let measured = proposed(&state, &user).await;
        assert_eq!(measured[0], (Gemini, Some(newer.id)));
        assert_eq!(measured[1..], by_the_map[1..]);

        // GPT and Claude are measured in both roles, and each is stronger
        // where the map does not put it: the default team follows that.
        proved(db, &agent, Strategist, claude, 2, 4).await;
        proved(db, &agent, Strategist, gpt, 4, 4).await;
        proved(db, &agent, RiskReviewer, gpt, 2, 4).await;
        proved(db, &agent, RiskReviewer, claude, 3, 4).await;
        let followed = [
            (Gemini, Some(newer.id)),
            (Grok, Some(grok.id)),
            (Gpt, Some(gpt.id)),
            (Claude, Some(claude.id)),
        ];
        assert_eq!(proposed(&state, &user).await, followed);
        // Another user has none of this experience.
        assert_eq!(proposed(&state, &keyless).await, by_the_map);
    }

    /// What the form of a new agent proposes `user` in place of the default
    /// team: the roles that take another provider, each with that provider
    /// and its model.
    async fn stand_ins(state: &crate::AppState, user: &user::Model) -> Vec<Proposed> {
        let db = &state.db;
        let team = default_team(db, &state.settings, user.id, Mode::Paper).await;
        let keys = valid_keys(db, user.id).await.unwrap();
        within_reach(db, &state.settings, &team.unwrap(), &keys)
            .await
            .unwrap()
    }

    /// The same, of stand-ins that each have a model: the role and the model.
    async fn reached(state: &crate::AppState, user: &user::Model) -> Vec<(Role, i64)> {
        let stand_ins = stand_ins(state, user).await;
        let with_model = |role: Proposed| (role.role, role.model.expect("a default model"));
        stand_ins.into_iter().map(with_model).collect()
    }

    /// USE-001, TEAM-005: the form of a new agent proposes a provider that
    /// its user holds a key for in each role, with its default model, so
    /// that it can be sent as it is. A role whose provider the user holds a
    /// key for keeps the default team. Any other is given to the provider
    /// with a key that holds the fewest roles.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_new_agent_is_proposed_models_that_its_user_holds_a_key_for() {
        use credential::Service;

        let _turn = testing::TURN.lock().await;
        let (state, _) = service_with(&crate::testutil::config_text()).await;
        let db = &state.db;
        let team = agents::tests::catalog(db).await;
        let [gemini, _, gpt, claude] = &team;
        let user = testing::account(db, "ada", now()).await;
        keys(&state, &user, &[Service::Claude]).await;

        // The template names no default model: the provider with a key
        // takes every role, and the model is the user's to choose.
        let only = |role| Proposed {
            role,
            provider: Claude,
            model: None,
        };
        assert_eq!(
            stand_ins(&state, &user).await,
            [MarketAnalyst, SentimentNewsAnalyst, Strategist].map(only)
        );

        // With a default model for each provider, as an operator names it.
        // The role map gives the roles to Gemini, Grok, GPT and Claude.
        let named = with_default_models(crate::testutil::config_text(), &team);
        let state = restarted(&state, &named);
        // One key: its provider takes every role.
        assert_eq!(
            reached(&state, &user).await,
            [
                (MarketAnalyst, claude.id),
                (SentimentNewsAnalyst, claude.id),
                (Strategist, claude.id),
            ]
        );
        // No key: nothing is within reach, and the default team stays.
        let keyless = testing::account(db, "bob", now()).await;
        assert_eq!(reached(&state, &keyless).await, []);

        // Two keys: the Strategist and the Risk Reviewer keep GPT and
        // Claude. The two other roles go one to each, to the first of two
        // that hold as many.
        keys(&state, &user, &[Service::Gpt]).await;
        assert_eq!(
            reached(&state, &user).await,
            [(MarketAnalyst, claude.id), (SentimentNewsAnalyst, gpt.id)]
        );

        // Three keys: only the role of Grok is given to another.
        keys(&state, &user, &[Service::Gemini]).await;
        let without_grok = [(SentimentNewsAnalyst, claude.id)];
        assert_eq!(reached(&state, &user).await, without_grok);

        // A key that is not valid is no key.
        keys(&state, &user, &[Service::Grok]).await;
        assert_eq!(reached(&state, &user).await, []);
        agents::tests::set_validity(db, &user, Service::Grok, ValidationState::Invalid).await;
        assert_eq!(reached(&state, &user).await, without_grok);

        // A provider whose default model is gone stands in after those
        // that have one: the next one does. Its own role keeps what it is
        // proposed, which is its provider, and the user chooses the model.
        agents::tests::set_status(db, claude, provider_model::Status::Removed).await;
        assert_eq!(
            reached(&state, &user).await,
            [(SentimentNewsAnalyst, gemini.id)]
        );
    }
}
