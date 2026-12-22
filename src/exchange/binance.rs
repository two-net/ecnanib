//! Binance adapter: Spot and USDⓈ-margined Futures.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::{StatusCode, header::HeaderValue};
use serde::Deserialize;
use sha2::Sha256;

use super::{ApiKeys, Exchange, ExchangeError, KeyPermissions, MarketType};
use crate::config::{BinanceSettings, Secret};

/// The header that carries the API key of a signed request.
const API_KEY_HEADER: &str = "X-MBX-APIKEY";

/// How long after its timestamp Binance still accepts a signed request, in
/// milliseconds. The value Binance recommends.
const RECV_WINDOW_MS: u32 = 5_000;

pub struct Binance {
    spot_url: String,
    futures_url: String,
    http: reqwest::Client,
}

impl Binance {
    pub fn new(settings: &BinanceSettings, http: reqwest::Client) -> Self {
        Self {
            spot_url: settings.spot_url.clone(),
            futures_url: settings.futures_url.clone(),
            http,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerTime {
    server_time: i64,
}

/// What `/sapi/v1/account/apiRestrictions` tells, as far as the service
/// asks. A missing field fails the call: nothing is assumed about a key.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiRestrictions {
    ip_restrict: bool,
    enable_withdrawals: bool,
    enable_spot_and_margin_trading: bool,
    enable_futures: bool,
}

/// How Binance describes an error.
#[derive(Deserialize)]
struct ApiError {
    code: i64,
}

#[async_trait]
impl Exchange for Binance {
    async fn server_time(&self, market: MarketType) -> Result<DateTime<Utc>, ExchangeError> {
        let url = match market {
            MarketType::Spot => format!("{}/api/v3/time", self.spot_url),
            MarketType::Futures => format!("{}/fapi/v1/time", self.futures_url),
        };
        let response = self.http.get(url).send().await.map_err(transport_error)?;
        let status = response.status();
        if !status.is_success() {
            return Err(status_error(status));
        }
        let body: ServerTime = response.json().await.map_err(transport_error)?;
        DateTime::from_timestamp_millis(body.server_time)
            .ok_or_else(|| ExchangeError::InvalidResponse("server time out of range".into()))
    }

    async fn key_permissions(&self, keys: &ApiKeys) -> Result<KeyPermissions, ExchangeError> {
        // What cannot be a header is not a key. The header is marked, so
        // that nothing prints it (KEY-004).
        let mut api_key =
            HeaderValue::from_str(keys.key.expose()).map_err(|_| ExchangeError::Auth)?;
        api_key.set_sensitive(true);
        // The key travels in the header and the secret never travels: it
        // signs the query. So neither can end up in a logged address.
        let query = format!(
            "recvWindow={RECV_WINDOW_MS}&timestamp={}",
            Utc::now().timestamp_millis()
        );
        let signature = sign(&keys.secret, &query);
        // The Spot host tells the permissions of a key for both markets.
        let url = format!(
            "{}/sapi/v1/account/apiRestrictions?{query}&signature={signature}",
            self.spot_url
        );
        let request = self.http.get(url).header(API_KEY_HEADER, api_key);
        let response = request.send().await.map_err(transport_error)?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(signed_error(status, &body));
        }
        let body: ApiRestrictions = response.json().await.map_err(transport_error)?;
        Ok(KeyPermissions {
            spot_trading: body.enable_spot_and_margin_trading,
            futures_trading: body.enable_futures,
            withdrawals: body.enable_withdrawals,
            ip_restricted: body.ip_restrict,
        })
    }
}

/// The signature of a signed request: the HMAC-SHA-256 of its query with
/// the secret, in hexadecimal.
fn sign(secret: &Secret, query: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.expose().as_bytes())
        .expect("HMAC takes a key of any length");
    mac.update(query.as_bytes());
    let code = mac.finalize().into_bytes();
    code.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The failure of a signed request. Binance says in the body what it
/// refused. Its own words are not passed on.
fn signed_error(status: StatusCode, body: &str) -> ExchangeError {
    let code = serde_json::from_str::<ApiError>(body).map(|error| error.code);
    match code {
        // -2008: no such key, which is what Binance answers to a key it
        // does not know. -2014: the key has not the shape of a key. -2015:
        // the key is not valid, is used from an address it does not list, or
        // may not do this. -1022: the signature is wrong, so the secret is.
        // -1002: not authorized.
        Ok(-2008 | -2014 | -2015 | -1022 | -1002) => ExchangeError::Auth,
        // -1021: the timestamp is outside the window. The key is not at
        // fault: the clock of this host is.
        Ok(-1021) => ExchangeError::Unavailable(
            "the clock of this host differs from the exchange's".to_owned(),
        ),
        _ if status == StatusCode::UNAUTHORIZED => ExchangeError::Auth,
        _ => status_error(status),
    }
}

fn transport_error(error: reqwest::Error) -> ExchangeError {
    let error = error.without_url();
    if error.is_timeout() {
        ExchangeError::Timeout
    } else if error.is_decode() {
        ExchangeError::InvalidResponse(error.to_string())
    } else {
        ExchangeError::Unavailable(error.to_string())
    }
}

fn status_error(status: StatusCode) -> ExchangeError {
    match status.as_u16() {
        // 429: a request limit was breached. 418: banned for ignoring 429.
        // 403: the limit of the firewall in front of the API was breached.
        403 | 418 | 429 => ExchangeError::RateLimited,
        500..=599 => ExchangeError::Unavailable(format!("HTTP {status}")),
        _ => ExchangeError::InvalidResponse(format!("HTTP {status}")),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::{
        Json, Router,
        extract::RawQuery,
        http::{HeaderMap, StatusCode},
        response::{IntoResponse, Response},
        routing::get,
    };
    use serde_json::json;

    use super::*;
    use crate::{config::HttpSettings, testutil};

    const API_KEY: &str = "vmPUZE6mv9SD5VNHk4HlWFsOr6aKE2zvsw0MuIgwCIPy6utIco14y7Ju91duEh8A";
    const API_SECRET: &str = "NhqPtmdSJYdKjVHjA7PZj4Mge3R5YNiP1e3UZjInClVN65XAbvqqM6A7H5fATj0j";

    fn keys(key: &str, secret: &str) -> ApiKeys {
        ApiKeys {
            key: Secret::new(key),
            secret: Secret::new(secret),
        }
    }

    /// Binance as far as a signed request goes: it knows one key, checks the
    /// signature of what it is sent, and answers with `restrictions`.
    fn restrictions_of(restrictions: serde_json::Value) -> Router {
        let handler = move |headers: HeaderMap, RawQuery(query): RawQuery| async move {
            let refusal = |code: i64, message: &str| -> Response {
                let body = json!({ "code": code, "msg": message });
                (StatusCode::BAD_REQUEST, Json(body)).into_response()
            };
            let key = headers
                .get("x-mbx-apikey")
                .and_then(|key| key.to_str().ok());
            if key != Some(API_KEY) {
                let message = "Invalid API-key, IP, or permissions for action.";
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({ "code": -2015, "msg": message })),
                )
                    .into_response();
            }
            // The signature is the last parameter, over all before it.
            let query = query.unwrap_or_default();
            let Some((signed, signature)) = query.rsplit_once("&signature=") else {
                return refusal(-1102, "Mandatory parameter 'signature' was not sent.");
            };
            if signature != sign(&Secret::new(API_SECRET), signed) {
                return refusal(-1022, "Signature for this request is not valid.");
            }
            let parameters: Vec<&str> = signed.split('&').collect();
            let timestamp = parameters
                .iter()
                .find_map(|parameter| parameter.strip_prefix("timestamp="))
                .and_then(|timestamp| timestamp.parse::<i64>().ok());
            let age = timestamp.map(|timestamp| Utc::now().timestamp_millis() - timestamp);
            if !parameters.contains(&"recvWindow=5000") || age.is_none_or(|age| age >= 5_000) {
                return refusal(
                    -1021,
                    "Timestamp for this request is outside of the recvWindow.",
                );
            }
            Json(restrictions.clone()).into_response()
        };
        Router::new().route("/sapi/v1/account/apiRestrictions", get(handler))
    }

    /// The answer of Binance for a key that trades and cannot withdraw.
    fn trading_key() -> serde_json::Value {
        json!({
            "ipRestrict": true,
            "createTime": 1_623_840_271_000_i64,
            "enableReading": true,
            "enableWithdrawals": false,
            "enableInternalTransfer": false,
            "enableMargin": false,
            "enableFutures": true,
            "permitsUniversalTransfer": false,
            "enableVanillaOptions": false,
            "enableFixApiTrade": false,
            "enableFixReadOnly": true,
            "enableSpotAndMarginTrading": true,
            "enablePortfolioMarginTrading": false
        })
    }

    fn binance(base_url: &str) -> Binance {
        let settings = BinanceSettings {
            spot_url: base_url.to_owned(),
            futures_url: base_url.to_owned(),
        };
        Binance::new(&settings, testutil::http_client())
    }

    #[tokio::test]
    async fn reads_the_clock_of_each_market() {
        let router = Router::new()
            .route(
                "/api/v3/time",
                get(|| async { Json(json!({ "serverTime": 1_797_870_103_286_i64 })) }),
            )
            .route(
                "/fapi/v1/time",
                get(|| async { Json(json!({ "serverTime": 1_797_870_999_000_i64 })) }),
            );
        let exchange = binance(&testutil::serve(router).await);

        let spot = exchange.server_time(MarketType::Spot).await.unwrap();
        let futures = exchange.server_time(MarketType::Futures).await.unwrap();

        assert_eq!(spot.timestamp_millis(), 1_797_870_103_286);
        assert_eq!(futures.timestamp_millis(), 1_797_870_999_000);
    }

    #[tokio::test]
    async fn maps_failures_onto_the_contract() {
        let router = Router::new()
            .route(
                "/api/v3/time",
                get(|| async { StatusCode::TOO_MANY_REQUESTS }),
            )
            .route("/fapi/v1/time", get(|| async { StatusCode::BAD_GATEWAY }));
        let exchange = binance(&testutil::serve(router).await);

        assert!(matches!(
            exchange.server_time(MarketType::Spot).await,
            Err(ExchangeError::RateLimited)
        ));
        assert!(matches!(
            exchange.server_time(MarketType::Futures).await,
            Err(ExchangeError::Unavailable(_))
        ));
    }

    /// The limit for one call is `http.timeout_seconds` (DEC-010).
    #[tokio::test]
    async fn gives_up_after_the_configured_timeout() {
        let silent = get(std::future::pending::<()>);
        let base_url = testutil::serve(Router::new().route("/api/v3/time", silent)).await;
        let settings = BinanceSettings {
            spot_url: base_url.clone(),
            futures_url: base_url,
        };
        let limits = HttpSettings {
            timeout: Duration::from_millis(50),
            connect_timeout: Duration::from_secs(5),
        };
        let exchange = Binance::new(&settings, crate::http_client(&limits).unwrap());

        let result = exchange.server_time(MarketType::Spot).await;
        assert!(matches!(result, Err(ExchangeError::Timeout)), "{result:?}");
    }

    /// The example of Binance's own documentation.
    #[test]
    fn a_request_is_signed_as_binance_documents_it() {
        let query = "symbol=LTCBTC&side=BUY&type=LIMIT&timeInForce=GTC&quantity=1&price=0.1\
                     &recvWindow=5000&timestamp=1499827319559";
        assert_eq!(
            sign(&Secret::new(API_SECRET), query),
            "c8db56825ae71d6d79447849e617115f4a920fa2acdcab2b053c4b2838bd6b71"
        );
    }

    /// KEY-006, KEY-007: a signed request that changes nothing tells what a
    /// key may do.
    #[tokio::test]
    async fn reads_the_permissions_of_a_key() {
        let exchange = binance(&testutil::serve(restrictions_of(trading_key())).await);
        let permissions = exchange.key_permissions(&keys(API_KEY, API_SECRET)).await;
        let expected = KeyPermissions {
            spot_trading: true,
            futures_trading: true,
            withdrawals: false,
            ip_restricted: true,
        };
        assert_eq!(permissions.unwrap(), expected);
        assert!(expected.trades(MarketType::Spot) && expected.trades(MarketType::Futures));

        // Each of the four answers is read from its own field.
        let mut other = trading_key();
        other["ipRestrict"] = json!(false);
        other["enableWithdrawals"] = json!(true);
        other["enableSpotAndMarginTrading"] = json!(false);
        let exchange = binance(&testutil::serve(restrictions_of(other)).await);
        let permissions = exchange.key_permissions(&keys(API_KEY, API_SECRET)).await;
        let expected = KeyPermissions {
            spot_trading: false,
            futures_trading: true,
            withdrawals: true,
            ip_restricted: false,
        };
        assert_eq!(permissions.unwrap(), expected);
        assert!(!expected.trades(MarketType::Spot) && expected.trades(MarketType::Futures));
    }

    /// KEY-006: a key or a secret that Binance does not accept is told from
    /// an exchange that cannot be asked.
    #[tokio::test]
    async fn reports_a_rejected_key_or_secret() {
        let exchange = binance(&testutil::serve(restrictions_of(trading_key())).await);
        for (key, secret) in [
            ("wrong-key", API_SECRET),
            (API_KEY, "wrong-secret"),
            ("", ""),
            // What no header can hold is no key.
            ("line\nbreak", API_SECRET),
        ] {
            let result = exchange.key_permissions(&keys(key, secret)).await;
            assert!(matches!(result, Err(ExchangeError::Auth)), "{result:?}");
        }
    }

    #[test]
    fn failures_of_a_signed_request_map_onto_the_contract() {
        let failure =
            |status: u16, body: &str| signed_error(StatusCode::from_u16(status).unwrap(), body);
        // The first is what Binance answers to a key it does not know.
        let unknown = r#"{"code":-2008,"msg":"Invalid Api-Key ID."}"#;
        assert!(matches!(failure(400, unknown), ExchangeError::Auth));
        for (status, code) in [
            (400, -2014),
            (401, -2015),
            (400, -1022),
            (403, -2015),
            (401, -1002),
        ] {
            let body = json!({ "code": code, "msg": "refused" }).to_string();
            let error = failure(status, &body);
            assert!(matches!(error, ExchangeError::Auth), "{code}: {error:?}");
        }
        // Not the key's fault: the clock, a limit, an outage, an edge that
        // answers in place of the API.
        let late = json!({ "code": -1021, "msg": "outside of the recvWindow" }).to_string();
        assert!(matches!(failure(400, &late), ExchangeError::Unavailable(_)));
        let busy = json!({ "code": -1003, "msg": "Too many requests" }).to_string();
        assert!(matches!(failure(429, &busy), ExchangeError::RateLimited));
        assert!(matches!(failure(418, &busy), ExchangeError::RateLimited));
        assert!(matches!(
            failure(403, "<html>forbidden</html>"),
            ExchangeError::RateLimited
        ));
        assert!(matches!(failure(502, ""), ExchangeError::Unavailable(_)));
        assert!(matches!(failure(401, ""), ExchangeError::Auth));
        assert!(matches!(
            failure(400, "{}"),
            ExchangeError::InvalidResponse(_)
        ));
    }

    /// KEY-007: where the exchange does not tell what a key may do, nothing
    /// is assumed.
    #[tokio::test]
    async fn rejects_an_answer_that_leaves_a_permission_out() {
        let mut partial = trading_key();
        partial.as_object_mut().unwrap().remove("enableWithdrawals");
        let exchange = binance(&testutil::serve(restrictions_of(partial)).await);
        let result = exchange.key_permissions(&keys(API_KEY, API_SECRET)).await;
        assert!(
            matches!(result, Err(ExchangeError::InvalidResponse(_))),
            "{result:?}"
        );
    }

    /// SEC-006, KEY-004: a signed request goes to the configured host and
    /// nowhere it is sent on to.
    #[tokio::test]
    async fn does_not_follow_a_redirect_with_a_key() {
        let (base_url, reached_elsewhere) = testutil::redirecting_server().await;
        let result = binance(&base_url)
            .key_permissions(&keys(API_KEY, API_SECRET))
            .await;
        assert!(result.is_err(), "{result:?}");
        assert!(!reached_elsewhere.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// KEY-004: an error tells neither the key nor the secret, and not the
    /// address that was signed.
    #[tokio::test]
    async fn an_error_names_no_key() {
        // Nothing listens there.
        let exchange = binance("http://127.0.0.1:9");
        let error = exchange
            .key_permissions(&keys(API_KEY, API_SECRET))
            .await
            .unwrap_err();
        let text = format!("{error} {error:?}");
        for hidden in [API_KEY, API_SECRET, "signature", "timestamp"] {
            assert!(!text.contains(hidden), "{text}");
        }
        assert_eq!(
            format!("{:?}", keys(API_KEY, API_SECRET)),
            "ApiKeys { key: Secret(***), secret: Secret(***) }"
        );
    }

    #[tokio::test]
    async fn rejects_a_body_that_is_not_a_clock() {
        let router = Router::new().route("/api/v3/time", get(|| async { Json(json!({})) }));
        let exchange = binance(&testutil::serve(router).await);

        assert!(matches!(
            exchange.server_time(MarketType::Spot).await,
            Err(ExchangeError::InvalidResponse(_))
        ));
    }
}
