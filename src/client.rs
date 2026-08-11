use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::StatusCode;
use serde::{Serialize, de::DeserializeOwned};

use crate::{
    account::{
        Account, AccountCap, AccountPositionsRequest, AccountPositionsResponse,
        OwnedAccountsRequest, OwnedAccountsResponse,
    },
    bigint::WireBigInt,
    candle::{CandleHistoryRequest, CandleHistoryResponse, CandleInterval},
    config::{Config, MAINNET_USDC_TYPE},
    error::{ApiFailure, Error},
    market::{
        AllMarketsRequest, AllMarketsResponse, MarketData, MarketIdsRequest, MarketPricesResponse,
        MarketStatsResponse, MarketsResponse,
    },
    orderbook::OrderBooksResponse,
    state::{MarketSnapshot, MarketSummary},
};

const USER_AGENT: &str = "aftermath-cinder/0.2";

#[derive(Clone, Debug)]
pub struct NativeClient {
    config: Config,
    http: reqwest::Client,
}

impl NativeClient {
    pub fn new(config: Config) -> Result<Self, Error> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .use_preconfigured_tls(crate::tls::client_config())
            .build()?;
        Ok(Self { config, http })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub async fn owned_mainnet_usdc_accounts(
        &self,
        wallet_address: &str,
    ) -> Result<Vec<AccountCap>, Error> {
        let collateral_coin_types = [MAINNET_USDC_TYPE];
        let response: OwnedAccountsResponse = self
            .post(
                "api/perpetuals/accounts/owned",
                &OwnedAccountsRequest {
                    wallet_address,
                    collateral_coin_types: &collateral_coin_types,
                },
            )
            .await?;
        Ok(response.account_caps)
    }

    pub async fn account_positions(
        &self,
        account_ids: &[WireBigInt],
    ) -> Result<Vec<Account>, Error> {
        let response: AccountPositionsResponse = self
            .post(
                "api/perpetuals/accounts/positions",
                &AccountPositionsRequest {
                    account_ids,
                    market_ids: None,
                },
            )
            .await?;
        Ok(response.accounts)
    }

    pub async fn discover_mainnet_usdc_markets(&self) -> Result<Vec<MarketData>, Error> {
        let response: AllMarketsResponse = self
            .post(
                "api/perpetuals/all-markets",
                &AllMarketsRequest {
                    collateral_coin_type: MAINNET_USDC_TYPE,
                },
            )
            .await?;
        let ids: Vec<String> = response
            .markets
            .iter()
            .map(|market| market.object_id.clone())
            .collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let enriched: MarketsResponse = self
            .post(
                "api/perpetuals/markets",
                &MarketIdsRequest { market_ids: &ids },
            )
            .await?;
        Ok(enriched.market_datas)
    }

    pub async fn market_snapshot(&self, market_id: &str) -> Result<MarketSnapshot, Error> {
        let ids = vec![market_id.to_owned()];
        let ids_request = MarketIdsRequest { market_ids: &ids };
        let summary = self.market_summary(market_id);
        let books =
            self.post::<_, OrderBooksResponse>("api/perpetuals/markets/orderbooks", &ids_request);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let candle_request = CandleHistoryRequest {
            market_id,
            from_timestamp: now.saturating_sub(24 * 60 * 60 * 1_000),
            to_timestamp: now,
            resolution: CandleInterval::FifteenMinutes,
        };
        let candles = self.post::<_, CandleHistoryResponse>(
            "api/perpetuals/market/candle-history",
            &candle_request,
        );

        let (summary, books, candles) = tokio::try_join!(summary, books, candles)?;
        let orderbook = books
            .orderbooks
            .into_iter()
            .find(|book| book.market_id == market_id)
            .ok_or_else(|| {
                Error::Config(format!(
                    "orderbook response omitted requested market {market_id}"
                ))
            })?
            .orderbook
            .normalized();
        Ok(MarketSnapshot {
            market_id: market_id.to_owned(),
            price: summary.price,
            stats: summary.stats,
            orderbook,
            candles: candles.candles,
        })
    }

    pub async fn market_summary(&self, market_id: &str) -> Result<MarketSummary, Error> {
        let ids = vec![market_id.to_owned()];
        let request = MarketIdsRequest { market_ids: &ids };
        let prices =
            self.post::<_, MarketPricesResponse>("api/perpetuals/markets/prices", &request);
        let stats =
            self.post::<_, MarketStatsResponse>("api/perpetuals/markets/24hr-stats", &request);
        let (prices, stats) = tokio::try_join!(prices, stats)?;
        let price = prices
            .markets_prices
            .into_iter()
            .find(|price| price.market_id == market_id)
            .ok_or_else(|| {
                Error::Config(format!(
                    "price response omitted requested market {market_id}"
                ))
            })?;
        let stats = optional_single_stats(stats.markets_stats, market_id)?;
        Ok(MarketSummary {
            market_id: market_id.to_owned(),
            price,
            stats,
        })
    }

    async fn post<B, R>(&self, path: &str, body: &B) -> Result<R, Error>
    where
        B: Serialize + ?Sized,
        R: DeserializeOwned,
    {
        let payload = serde_json::to_vec(body)?;
        let url = self.config.endpoint(path)?;
        for attempt in 0..3 {
            let response = self
                .http
                .post(url.clone())
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(payload.clone())
                .send()
                .await;
            match response {
                Ok(response) => {
                    let status = response.status();
                    let headers = response.headers().clone();
                    let text = response.text().await?;
                    if !status.is_success() {
                        let failure = ApiFailure::from_response(status, &headers, text);
                        if attempt < 2 && retryable_status(status) {
                            tokio::time::sleep(backoff(attempt)).await;
                            continue;
                        }
                        return Err(failure.into());
                    }
                    let value: serde_json::Value = serde_json::from_str(&text)?;
                    if value
                        .as_object()
                        .and_then(|object| object.get("error"))
                        .and_then(serde_json::Value::as_str)
                        .is_some()
                    {
                        return Err(ApiFailure::from_response(status, &headers, text).into());
                    }
                    return Ok(serde_json::from_value(value)?);
                }
                Err(error) if attempt < 2 && (error.is_connect() || error.is_timeout()) => {
                    tokio::time::sleep(backoff(attempt)).await;
                }
                Err(error) => return Err(error.into()),
            }
        }
        unreachable!("three-attempt loop always returns")
    }
}

fn optional_single_stats(
    stats: Vec<crate::market::MarketStats>,
    market_id: &str,
) -> Result<Option<crate::market::MarketStats>, Error> {
    match stats.as_slice() {
        [] => Ok(None),
        [stats] => Ok(Some(stats.clone())),
        values => Err(Error::Config(format!(
            "stats response returned {} entries for one requested market {market_id}",
            values.len()
        ))),
    }
}

fn retryable_status(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

fn backoff(attempt: usize) -> Duration {
    Duration::from_millis(250 * (1 << attempt))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        net::{TcpListener, TcpStream},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
    };

    use serde_json::{Value, json};

    use super::*;

    fn client_for_server(listener: &TcpListener) -> NativeClient {
        let address = listener.local_addr().unwrap();
        NativeClient::new(Config::new(&format!("http://{address}")).unwrap()).unwrap()
    }

    fn request_path(stream: &TcpStream) -> String {
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut line)
            .unwrap();
        line.split_whitespace().nth(1).unwrap_or("/").to_owned()
    }

    fn respond(mut stream: TcpStream, status: u16, body: &str) {
        let reason = if status == 200 { "OK" } else { "Error" };
        write!(
            stream,
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }

    #[tokio::test]
    async fn retries_server_errors_three_times_but_not_client_errors() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = client_for_server(&listener);
        let attempts = Arc::new(AtomicUsize::new(0));
        let server_attempts = Arc::clone(&attempts);
        let server = thread::spawn(move || {
            for (index, stream) in listener.incoming().take(3).enumerate() {
                let stream = stream.unwrap();
                let _ = request_path(&stream);
                server_attempts.fetch_add(1, Ordering::SeqCst);
                if index < 2 {
                    respond(stream, 503, r#"{"error":"retry"}"#);
                } else {
                    respond(stream, 200, r#"{"ok":true}"#);
                }
            }
        });
        let value: Value = client.post("test", &json!({})).await.unwrap();
        assert_eq!(value, json!({ "ok": true }));
        server.join().unwrap();
        assert_eq!(attempts.load(Ordering::SeqCst), 3);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = client_for_server(&listener);
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _ = request_path(&stream);
            respond(stream, 400, r#"{"error":"bad request"}"#);
        });
        assert!(client.post::<_, Value>("test", &json!({})).await.is_err());
        server.join().unwrap();
    }

    #[tokio::test]
    async fn rejects_success_status_with_api_error_payload() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = client_for_server(&listener);
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _ = request_path(&stream);
            respond(stream, 200, r#"{"error":"logical failure"}"#);
        });
        assert!(client.post::<_, Value>("test", &json!({})).await.is_err());
        server.join().unwrap();
    }

    #[test]
    fn accepts_missing_stats_and_rejects_ambiguous_stats() {
        let response: MarketStatsResponse =
            serde_json::from_str(include_str!("../tests/fixtures/stats.json")).unwrap();
        assert!(
            optional_single_stats(Vec::new(), "0xbtc")
                .unwrap()
                .is_none()
        );
        assert!(
            optional_single_stats(response.markets_stats.clone(), "0xbtc")
                .unwrap()
                .is_some()
        );
        let duplicated = [response.markets_stats.clone(), response.markets_stats].concat();
        assert!(optional_single_stats(duplicated, "0xbtc").is_err());
    }

    #[tokio::test]
    async fn preserves_server_scoped_accounts_without_refiltering_coin_type() {
        let fixture: Value =
            serde_json::from_str(include_str!("../tests/fixtures/accounts.json")).unwrap();
        let mut cap = fixture["accountCaps"][0].clone();
        cap["collateralCoinType"] = json!("normalized-by-server");
        let body = json!({ "accountCaps": [cap] }).to_string();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = client_for_server(&listener);
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _ = request_path(&stream);
            respond(stream, 200, &body);
        });
        let accounts = client
            .owned_mainnet_usdc_accounts(
                "0x1111111111111111111111111111111111111111111111111111111111111111",
            )
            .await
            .unwrap();
        server.join().unwrap();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].collateral_coin_type, "normalized-by-server");
    }
}
