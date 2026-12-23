//! User: identity, role, theme, motion and time settings, acknowledgements.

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
    /// Whether times are shown in the user's local time zone or in UTC
    /// (UI-003).
    pub times: Times,
    /// When the user accepted the terms of service (LEG-004).
    pub terms_accepted_at: Option<DateTimeUtc>,
    /// When the user acknowledged the risk disclosure (LEG-002).
    pub risk_acknowledged_at: Option<DateTimeUtc>,
    /// The SHA-256 of the recovery code, which resets a forgotten password
    /// (ACC-002). Null for an account that has none.
    pub recovery_code_hash: Option<Vec<u8>>,
    /// Failed attempts in a row at the password or the recovery code
    /// (SEC-004).
    pub failed_attempts: i32,
    /// Until when the account accepts no attempt (SEC-004).
    pub locked_until: Option<DateTimeUtc>,
    /// Since when an Administrator has the account suspended (ADM-001). Null
    /// for an account that is not.
    pub suspended_at: Option<DateTimeUtc>,
    /// Why, in one line, as the Administrator gave it. The holder of the
    /// account reads it at sign-in.
    #[sea_orm(column_type = "Text", nullable)]
    pub suspension_reason: Option<String>,
    /// When the user deleted the account (ACC-007). The retention job removes
    /// the row, and what it owns, once its period has passed.
    pub deleted_at: Option<DateTimeUtc>,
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

/// UI-003. `Local` is the time zone of the user's browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Times {
    Local,
    Utc,
}
