//! User: identity, role, theme and motion settings, acknowledgements.

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "users")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    /// In lower case.
    #[sea_orm(unique)]
    pub email: String,
    /// A salted hash from a deliberately slow algorithm (SEC-002).
    pub password_hash: String,
    pub role: Role,
    pub theme: Theme,
    pub motion: Motion,
    /// When the user accepted the terms of service (LEG-004).
    pub terms_accepted_at: Option<DateTimeUtc>,
    /// When the user acknowledged the risk disclosure (LEG-002).
    pub risk_acknowledged_at: Option<DateTimeUtc>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}

/// ACC-006. The configuration file designates the Administrators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Role {
    User,
    Administrator,
}

/// THM-001. `System` follows the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Theme {
    System,
    Dark,
    Light,
}

/// ANI-005. `System` follows the device's reduced-motion preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Motion {
    System,
    Off,
}
