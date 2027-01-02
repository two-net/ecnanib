//! The migrations that create and change the schema (DB-002).
//!
//! No schema object is created anywhere else. `db::migrate` applies the
//! pending ones at start-up (DB-003).
//!
//! To change the schema: change the entity in `db::entity`, add a module
//! here named `mYYYYMMDD_NNNNNN_what_it_does` that makes the same change, and
//! append it to [`Migrator::migrations`]. A migration that has been released
//! is never edited.

use sea_orm_migration::{MigrationTrait, MigratorTrait};

mod m20261222_000001_initial_schema;
mod m20261222_000002_accounts;
mod m20261222_000003_credentials;
mod m20261222_000004_catalog;
mod m20261222_000005_agents;
mod m20261222_000006_team;
mod m20261222_000007_risk;
mod m20261222_000008_exchange;
mod m20261223_000009_experience;
mod m20261223_000010_trading_experience;
mod m20261223_000011_cost_tracking;
mod m20261223_000012_notifications;
mod m20261223_000013_administration;
mod m20261223_000014_interface;
mod m20261224_000015_security;
mod m20261224_000016_performance;
mod m20261224_000017_reliability;
mod m20261225_000018_live_interface;
mod m20261225_000019_key_models;
mod m20261229_000020_model_effort;
mod m20261230_000021_entry_experience;
mod m20261230_000022_stop_loss_experience;
mod m20261230_000023_take_profit_experience;
mod m20270102_000024_action_experience;

pub struct Migrator;

impl MigratorTrait for Migrator {
    /// In the order they are applied.
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20261222_000001_initial_schema::Migration),
            Box::new(m20261222_000002_accounts::Migration),
            Box::new(m20261222_000003_credentials::Migration),
            Box::new(m20261222_000004_catalog::Migration),
            Box::new(m20261222_000005_agents::Migration),
            Box::new(m20261222_000006_team::Migration),
            Box::new(m20261222_000007_risk::Migration),
            Box::new(m20261222_000008_exchange::Migration),
            Box::new(m20261223_000009_experience::Migration),
            Box::new(m20261223_000010_trading_experience::Migration),
            Box::new(m20261223_000011_cost_tracking::Migration),
            Box::new(m20261223_000012_notifications::Migration),
            Box::new(m20261223_000013_administration::Migration),
            Box::new(m20261223_000014_interface::Migration),
            Box::new(m20261224_000015_security::Migration),
            Box::new(m20261224_000016_performance::Migration),
            Box::new(m20261224_000017_reliability::Migration),
            Box::new(m20261225_000018_live_interface::Migration),
            Box::new(m20261225_000019_key_models::Migration),
            Box::new(m20261229_000020_model_effort::Migration),
            Box::new(m20261230_000021_entry_experience::Migration),
            Box::new(m20261230_000022_stop_loss_experience::Migration),
            Box::new(m20261230_000023_take_profit_experience::Migration),
            Box::new(m20270102_000024_action_experience::Migration),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A migration is recorded by its name, and names sort in the order the
    /// migrations are applied.
    #[test]
    fn migrations_are_named_in_the_order_they_are_applied() {
        let names: Vec<String> = Migrator::migrations()
            .iter()
            .map(|migration| migration.name().to_owned())
            .collect();
        assert_eq!(names.first().unwrap(), "m20261222_000001_initial_schema");
        assert!(
            names.windows(2).all(|pair| pair[0] < pair[1]),
            "not in order, or a name twice: {names:?}"
        );
    }
}
