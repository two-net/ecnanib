//! Application settings, read from the one configuration file (CFG-001).
//!
//! Nothing here reads an environment variable (CFG-002). This is the slice of
//! settings the application skeleton needs; issue #2 owns the rest.

use std::{fmt, net::SocketAddr, path::Path};

use anyhow::{Context, anyhow};
use sea_orm::sqlx::postgres::PgSslMode;
use serde::{Deserialize, Deserializer, de::Error as _};

use crate::provider::ProviderId;

/// A value that must never appear in a log or an error message (LOG-004).
#[derive(Clone, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    #[cfg(test)]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The secret itself. Pass it straight to the call that needs it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub server: ServerSettings,
    pub database: DatabaseSettings,
    pub logging: LoggingSettings,
    pub exchange: ExchangeSettings,
    pub providers: ProvidersSettings,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerSettings {
    pub listen: SocketAddr,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseSettings {
    pub host: String,
    pub port: u16,
    pub name: String,
    pub user: String,
    pub password: Secret,
    #[serde(deserialize_with = "ssl_mode")]
    pub ssl_mode: PgSslMode,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoggingSettings {
    #[serde(deserialize_with = "log_level")]
    pub level: tracing::Level,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExchangeSettings {
    pub binance: BinanceSettings,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BinanceSettings {
    #[serde(deserialize_with = "base_url")]
    pub spot_url: String,
    #[serde(deserialize_with = "base_url")]
    pub futures_url: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvidersSettings {
    pub claude: ProviderSettings,
    pub gemini: ProviderSettings,
    pub gpt: ProviderSettings,
    pub grok: ProviderSettings,
}

impl ProvidersSettings {
    pub fn get(&self, id: ProviderId) -> &ProviderSettings {
        match id {
            ProviderId::Claude => &self.claude,
            ProviderId::Gemini => &self.gemini,
            ProviderId::Gpt => &self.gpt,
            ProviderId::Grok => &self.grok,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSettings {
    #[serde(deserialize_with = "base_url")]
    pub base_url: String,
    /// The operator's key. It lists models and makes no decision (CAT-008).
    pub catalog_api_key: Secret,
}

impl Settings {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read configuration file {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("invalid configuration file {}", path.display()))
    }

    /// Errors name the setting and never repeat a value from the file, which
    /// may be a secret.
    pub(crate) fn parse(text: &str) -> anyhow::Result<Self> {
        let document = toml::Deserializer::parse(text).map_err(|error| {
            let line = error
                .span()
                .and_then(|span| text.get(..span.start))
                .map(|before| before.matches('\n').count() + 1);
            match line {
                Some(line) => anyhow!("not valid TOML at line {line}: {}", error.message()),
                None => anyhow!("not valid TOML: {}", error.message()),
            }
        })?;
        serde_path_to_error::deserialize(document).map_err(|error| {
            let reason = without_value(error.inner().message());
            match error.path().to_string().as_str() {
                // The top level of the file: the message names the missing section.
                "." => anyhow!("{reason}"),
                path => anyhow!("setting `{path}`: {reason}"),
            }
        })
    }
}

/// serde reports a mismatch as `invalid type: string "…", expected …`, which
/// repeats the value. Keep what was expected and drop what was found.
fn without_value(message: &str) -> String {
    for kind in ["invalid type", "invalid value", "unknown variant"] {
        if message.starts_with(kind) {
            return match message.rfind(", expected") {
                Some(at) => format!("{kind}{}", &message[at..]),
                None => kind.to_owned(),
            };
        }
    }
    message.to_owned()
}

fn log_level<'de, D: Deserializer<'de>>(deserializer: D) -> Result<tracing::Level, D::Error> {
    String::deserialize(deserializer)?
        .parse()
        .map_err(|_| D::Error::custom("expected error, warn, info, debug or trace"))
}

fn ssl_mode<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PgSslMode, D::Error> {
    String::deserialize(deserializer)?.parse().map_err(|_| {
        D::Error::custom("expected disable, allow, prefer, require, verify-ca or verify-full")
    })
}

/// An `http` or `https` address, returned without a trailing slash so that
/// adapters can append a path. It carries no credential: those have their own
/// settings.
fn base_url<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let value = String::deserialize(deserializer)?;
    match reqwest::Url::parse(&value) {
        Ok(url)
            if matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none() =>
        {
            Ok(value.trim_end_matches('/').to_owned())
        }
        _ => Err(D::Error::custom(
            "expected an http or https URL without a user name or password",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../config.example.toml");

    #[test]
    fn example_file_is_valid() {
        let settings = Settings::parse(EXAMPLE).unwrap();
        assert_eq!(settings.server.listen.port(), 8080);
        assert_eq!(settings.logging.level, tracing::Level::INFO);
        assert_eq!(settings.database.port, 5432);
        assert!(matches!(settings.database.ssl_mode, PgSslMode::Prefer));
        assert_eq!(
            settings.exchange.binance.spot_url,
            "https://api.binance.com"
        );
        assert!(
            settings
                .providers
                .get(ProviderId::Grok)
                .catalog_api_key
                .is_empty()
        );
    }

    #[test]
    fn unknown_setting_is_rejected() {
        let text = EXAMPLE.replace("[logging]", "[logging]\ncolour = true");
        let error = Settings::parse(&text).unwrap_err().to_string();
        assert!(error.contains("colour"), "{error}");
    }

    #[test]
    fn missing_setting_is_named() {
        let text = EXAMPLE.replace("listen = \"127.0.0.1:8080\"", "");
        let error = Settings::parse(&text).unwrap_err().to_string();
        assert!(
            error.contains("server") && error.contains("listen"),
            "{error}"
        );

        let error = Settings::parse("[server]\nlisten = \"127.0.0.1:8080\"\n")
            .unwrap_err()
            .to_string();
        assert_eq!(error, "missing field `database`");
    }

    #[test]
    fn a_syntax_error_is_located() {
        let error = Settings::parse("[server]\nlisten = \n")
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("not valid TOML at line 2"), "{error}");
    }

    #[test]
    fn errors_name_the_setting_but_never_its_value() {
        let text = EXAMPLE.replacen("catalog_api_key = \"\"", "catalog_api_key = 424242", 1);
        let error = Settings::parse(&text).unwrap_err().to_string();
        assert!(
            error.contains("providers.claude.catalog_api_key"),
            "{error}"
        );
        assert!(!error.contains("424242"), "{error}");

        for address in [
            "ftp://hunter2@example.com",
            "https://me:hunter2@example.com",
        ] {
            let text = EXAMPLE.replace("https://api.binance.com", address);
            let error = Settings::parse(&text).unwrap_err().to_string();
            assert!(error.contains("exchange.binance.spot_url"), "{error}");
            assert!(!error.contains("hunter2"), "{error}");
        }

        let text = EXAMPLE.replace("ssl_mode = \"prefer\"", "ssl_mode = \"hunter2\"");
        let error = Settings::parse(&text).unwrap_err().to_string();
        assert!(error.contains("database.ssl_mode"), "{error}");
        assert!(!error.contains("hunter2"), "{error}");
    }

    #[test]
    fn base_url_loses_its_trailing_slash() {
        let text = EXAMPLE.replace("https://api.openai.com", "https://api.openai.com/");
        let settings = Settings::parse(&text).unwrap();
        assert_eq!(settings.providers.gpt.base_url, "https://api.openai.com");
    }

    #[test]
    fn secret_is_redacted_in_debug_output() {
        let secret = Secret::new("hunter2");
        assert_eq!(format!("{secret:?}"), "Secret(***)");
        assert_eq!(secret.expose(), "hunter2");
    }
}
