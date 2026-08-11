use std::{fmt, sync::Arc, time::Duration};

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_tungstenite::{
    Connector, connect_async_tls_with_config,
    tungstenite::{Message, client::IntoClientRequest},
};

use crate::{
    candle::{CandleInterval, CandleUpdate},
    client::NativeClient,
    market::{Market, OracleUpdate},
    orderbook::OrderBookUpdate,
    state::{ConnectionStatus, MarketSnapshot},
    tls,
};

const SOCKET_LIVENESS_TIMEOUT: Duration = Duration::from_secs(45);
const SOCKET_PONG_TIMEOUT: Duration = Duration::from_secs(10);
const SUBSCRIPTION_ACK_TIMEOUT: Duration = Duration::from_secs(10);
const STABLE_CONNECTION_WINDOW: Duration = Duration::from_secs(30);
const MAX_BUFFERED_FRAMES: usize = 4_096;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SubscriptionAction {
    Subscribe,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionMessage {
    pub action: SubscriptionAction,
    pub subscription_type: SubscriptionType,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SubscriptionType {
    Market {
        #[serde(rename = "marketId")]
        market_id: String,
    },
    Oracle {
        #[serde(rename = "marketId")]
        market_id: String,
    },
    Orderbook {
        #[serde(rename = "marketId")]
        market_id: String,
    },
    MarketCandles {
        #[serde(rename = "marketId")]
        market_id: String,
        interval: CandleInterval,
    },
}

impl SubscriptionMessage {
    pub fn market_streams(market_id: &str) -> Vec<Self> {
        [
            SubscriptionType::Market {
                market_id: market_id.to_owned(),
            },
            SubscriptionType::Oracle {
                market_id: market_id.to_owned(),
            },
            SubscriptionType::Orderbook {
                market_id: market_id.to_owned(),
            },
            SubscriptionType::MarketCandles {
                market_id: market_id.to_owned(),
                interval: CandleInterval::FifteenMinutes,
            },
        ]
        .into_iter()
        .map(|subscription_type| Self {
            action: SubscriptionAction::Subscribe,
            subscription_type,
        })
        .collect()
    }
}

#[derive(Clone, Debug)]
pub struct StreamEvent {
    pub epoch: u64,
    pub kind: StreamEventKind,
}

#[derive(Clone, Debug)]
pub enum StreamEventKind {
    Status(ConnectionStatus),
    Snapshot(Box<MarketSnapshot>),
    Market(Box<Market>),
    Oracle(OracleUpdate),
    Orderbook(OrderBookUpdate),
    Candle(CandleUpdate),
    Error(String),
}

#[derive(Debug, Deserialize)]
struct WsErrorFrame {
    error: String,
    detail: Option<String>,
}

pub async fn stream_market(
    client: NativeClient,
    market_id: String,
    epoch: u64,
    tx: mpsc::UnboundedSender<StreamEvent>,
) {
    let mut attempt = 0_u32;
    loop {
        if !send(
            &tx,
            epoch,
            StreamEventKind::Status(ConnectionStatus::Syncing),
        ) {
            return;
        }

        let endpoint = match client.config().websocket_endpoint() {
            Ok(endpoint) => endpoint,
            Err(error) => {
                let _ = send(&tx, epoch, StreamEventKind::Error(error.to_string()));
                return;
            }
        };
        let request = match endpoint.as_str().into_client_request() {
            Ok(request) => request,
            Err(error) => {
                let _ = send(&tx, epoch, StreamEventKind::Error(error.to_string()));
                return;
            }
        };
        let connector = Connector::Rustls(Arc::new(tls::client_config()));
        let (mut socket, _) =
            match connect_async_tls_with_config(request, None, false, Some(connector)).await {
                Ok(connection) => connection,
                Err(error) => {
                    let _ = send(&tx, epoch, StreamEventKind::Error(error.to_string()));
                    attempt = attempt.saturating_add(1);
                    if !reconnect_delay(attempt, epoch, &tx).await {
                        return;
                    }
                    continue;
                }
            };

        // Taking the snapshot factory (rather than a pre-created future) makes the ordering a
        // type-level boundary: the REST request cannot begin until every subscription is sent.
        let (snapshot, mut buffered_frames) =
            match subscribe_before_snapshot(&mut socket, &market_id, || {
                client.market_snapshot(&market_id)
            })
            .await
            {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    let _ = send(&tx, epoch, StreamEventKind::Error(error));
                    attempt = attempt.saturating_add(1);
                    if !reconnect_delay(attempt, epoch, &tx).await {
                        return;
                    }
                    continue;
                }
            };

        // Frames received while the snapshot is in flight are retained and applied only after
        // the snapshot is published.
        let mut snapshot = Box::pin(snapshot);
        let snapshot_result = loop {
            tokio::select! {
                result = &mut snapshot => break Some(result),
                frame = next_frame_with_timeout(&mut socket, SOCKET_LIVENESS_TIMEOUT) => {
                    match frame {
                        Err(_) => {
                            let _ = send(&tx, epoch, StreamEventKind::Error(
                                "websocket liveness timeout while fetching snapshot".to_owned(),
                            ));
                            break None;
                        }
                        Ok(None | Some(Ok(Message::Close(_)))) => break None,
                        Ok(Some(Err(error))) => {
                            let _ = send(&tx, epoch, StreamEventKind::Error(error.to_string()));
                            break None;
                        }
                        Ok(Some(Ok(Message::Text(text)))) => {
                            if buffered_frames.len() >= MAX_BUFFERED_FRAMES {
                                let _ = send(&tx, epoch, StreamEventKind::Error(
                                    "websocket update buffer filled while fetching snapshot".to_owned(),
                                ));
                                break None;
                            }
                            buffered_frames.push(text.to_string());
                        }
                        Ok(Some(Ok(Message::Ping(payload)))) => {
                            if socket.send(Message::Pong(payload)).await.is_err() {
                                break None;
                            }
                        }
                        Ok(Some(Ok(Message::Pong(_)))) => {}
                        Ok(Some(Ok(_))) => {}
                    }
                }
            }
        };

        let Some(snapshot_result) = snapshot_result else {
            attempt = attempt.saturating_add(1);
            if !reconnect_delay(attempt, epoch, &tx).await {
                return;
            }
            continue;
        };
        let snapshot = match snapshot_result {
            Ok(snapshot) => snapshot,
            Err(error) => {
                let _ = send(&tx, epoch, StreamEventKind::Error(error.to_string()));
                attempt = attempt.saturating_add(1);
                if !reconnect_delay(attempt, epoch, &tx).await {
                    return;
                }
                continue;
            }
        };
        if !emit_snapshot_and_buffered(snapshot, buffered_frames, epoch, &tx) {
            return;
        }
        if !send(
            &tx,
            epoch,
            StreamEventKind::Status(ConnectionStatus::Connected),
        ) {
            return;
        }
        let live_since = tokio::time::Instant::now();

        loop {
            let frame = match next_frame_with_timeout(&mut socket, SOCKET_LIVENESS_TIMEOUT).await {
                Ok(frame) => frame,
                Err(_) => {
                    if let Err(error) = socket.send(Message::Ping(Vec::new().into())).await {
                        let _ = send(&tx, epoch, StreamEventKind::Error(error.to_string()));
                        break;
                    }
                    match next_frame_with_timeout(&mut socket, SOCKET_PONG_TIMEOUT).await {
                        Ok(frame) => frame,
                        Err(_) => {
                            let _ = send(
                                &tx,
                                epoch,
                                StreamEventKind::Error("websocket ping timed out".to_owned()),
                            );
                            break;
                        }
                    }
                }
            };
            match frame {
                None | Some(Ok(Message::Close(_))) => break,
                Some(Err(error)) => {
                    let _ = send(&tx, epoch, StreamEventKind::Error(error.to_string()));
                    break;
                }
                Some(Ok(Message::Text(text))) => emit_frame(text.as_str(), epoch, &tx),
                Some(Ok(Message::Ping(payload))) => {
                    if socket.send(Message::Pong(payload)).await.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Pong(_))) => {}
                Some(Ok(_)) => {}
            }
        }

        if live_since.elapsed() >= STABLE_CONNECTION_WINDOW {
            attempt = 0;
        }
        attempt = attempt.saturating_add(1);
        if !reconnect_delay(attempt, epoch, &tx).await {
            return;
        }
    }
}

async fn subscribe_before_snapshot<S, F, Fut, E>(
    socket: &mut S,
    market_id: &str,
    snapshot_factory: F,
) -> Result<(Fut, Vec<String>), String>
where
    S: futures_util::Sink<Message, Error = E>
        + futures_util::Stream<Item = Result<Message, E>>
        + Unpin,
    F: FnOnce() -> Fut,
    E: fmt::Display,
{
    for subscription in SubscriptionMessage::market_streams(market_id) {
        let payload = serde_json::to_string(&subscription).map_err(|error| error.to_string())?;
        socket
            .send(Message::Text(payload.into()))
            .await
            .map_err(|error| error.to_string())?;
    }
    let mut acknowledgements = 0;
    let mut buffered_frames = Vec::new();
    while acknowledgements < 4 {
        let frame = next_frame_with_timeout(socket, SUBSCRIPTION_ACK_TIMEOUT)
            .await
            .map_err(|_| {
                "timed out waiting for websocket subscription acknowledgement".to_owned()
            })?;
        match frame {
            None | Some(Ok(Message::Close(_))) => {
                return Err("websocket closed before subscriptions were acknowledged".to_owned());
            }
            Some(Err(error)) => return Err(error.to_string()),
            Some(Ok(Message::Text(text))) if is_subscription_ack(text.as_str()) => {
                acknowledgements += 1;
            }
            Some(Ok(Message::Text(text))) => {
                if buffered_frames.len() >= MAX_BUFFERED_FRAMES {
                    return Err(
                        "websocket update buffer filled before subscriptions were acknowledged"
                            .to_owned(),
                    );
                }
                buffered_frames.push(text.to_string());
            }
            Some(Ok(Message::Ping(payload))) => socket
                .send(Message::Pong(payload))
                .await
                .map_err(|error| error.to_string())?,
            Some(Ok(Message::Pong(_))) => {}
            Some(Ok(_)) => {}
        }
    }
    Ok((snapshot_factory(), buffered_frames))
}

fn is_subscription_ack(text: &str) -> bool {
    text.trim()
        .trim_matches('"')
        .starts_with("Subscription established")
}

async fn next_frame_with_timeout<S>(
    socket: &mut S,
    timeout: Duration,
) -> Result<Option<S::Item>, tokio::time::error::Elapsed>
where
    S: futures_util::Stream + Unpin,
{
    tokio::time::timeout(timeout, socket.next()).await
}

fn emit_snapshot_and_buffered(
    snapshot: MarketSnapshot,
    buffered_frames: Vec<String>,
    epoch: u64,
    tx: &mpsc::UnboundedSender<StreamEvent>,
) -> bool {
    if !send(tx, epoch, StreamEventKind::Snapshot(Box::new(snapshot))) {
        return false;
    }
    for frame in buffered_frames {
        emit_frame(&frame, epoch, tx);
    }
    true
}

fn emit_frame(text: &str, epoch: u64, tx: &mpsc::UnboundedSender<StreamEvent>) {
    for kind in parse_frame(text) {
        let _ = send(tx, epoch, kind);
    }
}

fn parse_frame(text: &str) -> Vec<StreamEventKind> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    if value.is_string() {
        return Vec::new();
    }
    let Some(object) = value.as_object() else {
        return Vec::new();
    };

    let mut events = Vec::new();
    let mut recognized = parse_payload::<Market, _>(
        object.get("market"),
        "market",
        |market| StreamEventKind::Market(Box::new(market)),
        &mut events,
    );
    recognized |= parse_payload::<OracleUpdate, _>(
        object.get("oracle"),
        "oracle",
        StreamEventKind::Oracle,
        &mut events,
    );
    recognized |= parse_payload::<CandleUpdate, _>(
        object.get("marketCandles"),
        "marketCandles",
        StreamEventKind::Candle,
        &mut events,
    );
    recognized |= parse_payload::<OrderBookUpdate, _>(
        object.get("orderbook"),
        "orderbook",
        StreamEventKind::Orderbook,
        &mut events,
    );
    if object.contains_key("error") {
        recognized = true;
        match serde_json::from_value::<WsErrorFrame>(value.clone()) {
            Ok(error) => events.push(StreamEventKind::Error(
                error
                    .detail
                    .map(|detail| format!("{}: {detail}", error.error))
                    .unwrap_or(error.error),
            )),
            Err(error) => events.push(StreamEventKind::Error(format!(
                "invalid error websocket payload: {error}"
            ))),
        }
    }
    if !recognized {
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        events.push(StreamEventKind::Error(format!(
            "unrecognized websocket payload keys: {}",
            keys.join(", ")
        )));
    }
    events
}

fn parse_payload<T, F>(
    payload: Option<&Value>,
    key: &str,
    wrap: F,
    events: &mut Vec<StreamEventKind>,
) -> bool
where
    T: DeserializeOwned,
    F: FnOnce(T) -> StreamEventKind,
{
    let Some(payload) = payload else {
        return false;
    };
    match serde_json::from_value(payload.clone()) {
        Ok(payload) => events.push(wrap(payload)),
        Err(error) => events.push(StreamEventKind::Error(format!(
            "invalid {key} websocket payload: {error}"
        ))),
    }
    true
}

fn send(tx: &mpsc::UnboundedSender<StreamEvent>, epoch: u64, kind: StreamEventKind) -> bool {
    tx.send(StreamEvent { epoch, kind }).is_ok()
}

async fn reconnect_delay(
    attempt: u32,
    epoch: u64,
    tx: &mpsc::UnboundedSender<StreamEvent>,
) -> bool {
    if !send(
        tx,
        epoch,
        StreamEventKind::Status(ConnectionStatus::Reconnecting { attempt }),
    ) {
        return false;
    }
    let seconds = 2_u64.saturating_pow(attempt.min(4));
    tokio::time::sleep(Duration::from_secs(seconds)).await;
    true
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        convert::Infallible,
        pin::Pin,
        str::FromStr,
        sync::atomic::{AtomicUsize, Ordering},
        task::{Context, Poll},
    };

    use futures_util::{Sink, Stream};

    use crate::{
        bigint::WireBigInt,
        market::{MarketPrice, MarketStats},
        orderbook::OrderBook,
    };

    use super::*;

    fn snapshot() -> MarketSnapshot {
        MarketSnapshot {
            market_id: "0xbtc".to_owned(),
            price: MarketPrice {
                market_id: "0xbtc".to_owned(),
                base_price: 10.0,
                collateral_price: 1.0,
                mid_price: Some(10.0),
                mark_price: 10.0,
            },
            stats: Some(MarketStats {
                volume_usd: 0.0,
                volume_base_asset_amount: 0.0,
                price_change: 0.0,
                price_change_percentage: 0.0,
                base_price: 10.0,
                collateral_price: 1.0,
                mid_price: Some(10.0),
                mark_price: 10.0,
            }),
            orderbook: OrderBook {
                asks: Vec::new(),
                bids: Vec::new(),
                asks_total_size: 0.0,
                bids_total_size: 0.0,
                best_bid_price: None,
                best_ask_price: None,
                mid_price: None,
                nonce: WireBigInt::from_str("1n").unwrap(),
            },
            candles: Vec::new(),
        }
    }

    #[test]
    fn serializes_native_multiplexed_subscriptions() {
        let messages = SubscriptionMessage::market_streams("0xbtc");
        assert_eq!(
            serde_json::to_value(&messages[2]).unwrap(),
            serde_json::json!({
                "action": "subscribe",
                "subscriptionType": { "orderbook": { "marketId": "0xbtc" } }
            })
        );
        assert_eq!(
            serde_json::to_value(&messages[3]).unwrap(),
            serde_json::json!({
                "action": "subscribe",
                "subscriptionType": {
                    "marketCandles": { "marketId": "0xbtc", "interval": "15m" }
                }
            })
        );
    }

    #[test]
    fn ignores_text_acknowledgements_and_parses_oracle_frames() {
        assert!(parse_frame(r#""Subscription established""#).is_empty());
        let events = parse_frame(
            r#"{"oracle":{"marketId":"0xbtc","basePrice":12.0,"collateralPrice":1.0}}"#,
        );
        assert!(matches!(events.as_slice(), [StreamEventKind::Oracle(_)]));
    }

    #[test]
    fn parses_live_market_envelope() {
        let market = &serde_json::from_str::<Value>(include_str!("../tests/fixtures/markets.json"))
            .unwrap()["marketDatas"][0]["market"];
        let events = parse_frame(&serde_json::json!({ "market": market }).to_string());
        assert!(matches!(events.as_slice(), [StreamEventKind::Market(_)]));
    }

    #[test]
    fn parses_orderbook_and_candle_envelopes() {
        let orderbook = serde_json::from_str::<Value>(include_str!(
            "../tests/fixtures/ws-orderbook-delta.json"
        ))
        .unwrap();
        let events = parse_frame(&serde_json::json!({ "orderbook": orderbook }).to_string());
        assert!(matches!(events.as_slice(), [StreamEventKind::Orderbook(_)]));

        let candle = serde_json::json!({
            "marketId": "0xbtc",
            "interval": "15m",
            "lastCandle": {
                "timestamp": 1_786_403_200_000_u64,
                "open": 64_000.0,
                "close": 64_010.0,
                "high": 64_020.0,
                "low": 63_990.0,
                "volume": 1.5
            }
        });
        let events = parse_frame(&serde_json::json!({ "marketCandles": candle }).to_string());
        assert!(matches!(events.as_slice(), [StreamEventKind::Candle(_)]));
    }

    #[test]
    fn recognized_malformed_payloads_surface_errors() {
        for frame in [
            r#"{"market":{"objectId":42}}"#,
            r#"{"oracle":{"marketId":"0xbtc"}}"#,
            r#"{"marketCandles":null}"#,
            r#"{"orderbook":[]}"#,
            r#"{"error":42}"#,
        ] {
            let events = parse_frame(frame);
            assert!(
                matches!(events.as_slice(), [StreamEventKind::Error(_)]),
                "frame was silently ignored: {frame}"
            );
        }
        assert!(matches!(
            parse_frame(r#"{"unknown":{"anything":true}}"#).as_slice(),
            [StreamEventKind::Error(_)]
        ));
    }

    #[test]
    fn buffered_updates_are_emitted_after_snapshot_without_loss() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let frames = vec![
            r#"{"oracle":{"marketId":"0xbtc","basePrice":11.0,"collateralPrice":1.0}}"#.to_owned(),
            r#"{"oracle":{"marketId":"0xbtc","basePrice":12.0,"collateralPrice":1.0}}"#.to_owned(),
        ];
        assert!(emit_snapshot_and_buffered(snapshot(), frames, 7, &tx));
        let first = rx.try_recv().unwrap();
        let second = rx.try_recv().unwrap();
        let third = rx.try_recv().unwrap();
        assert_eq!(first.epoch, 7);
        assert!(matches!(first.kind, StreamEventKind::Snapshot(_)));
        assert!(matches!(second.kind, StreamEventKind::Oracle(_)));
        assert!(matches!(third.kind, StreamEventKind::Oracle(_)));
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn sends_every_subscription_before_starting_snapshot() {
        let sent = Arc::new(AtomicUsize::new(0));
        let mut incoming = VecDeque::new();
        incoming.push_back(Ok(Message::Text(
            r#"{"oracle":{"marketId":"0xbtc","basePrice":11.0,"collateralPrice":1.0}}"#.into(),
        )));
        for _ in 0..4 {
            incoming.push_back(Ok(Message::Text("Subscription established".into())));
        }
        let mut socket = MockSocket {
            sent: Arc::clone(&sent),
            incoming,
        };

        let snapshot_started = Arc::new(AtomicUsize::new(0));
        let marker = Arc::clone(&snapshot_started);
        let (snapshot, buffered) = subscribe_before_snapshot(&mut socket, "0xbtc", || {
            assert_eq!(sent.load(Ordering::SeqCst), 4);
            marker.store(1, Ordering::SeqCst);
            futures_util::future::ready(())
        })
        .await
        .unwrap();

        assert_eq!(snapshot_started.load(Ordering::SeqCst), 1);
        assert_eq!(buffered.len(), 1);
        snapshot.await;
    }

    struct MockSocket {
        sent: Arc<AtomicUsize>,
        incoming: VecDeque<Result<Message, Infallible>>,
    }

    impl Sink<Message> for MockSocket {
        type Error = Infallible;

        fn poll_ready(
            self: Pin<&mut Self>,
            _context: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn start_send(self: Pin<&mut Self>, _item: Message) -> Result<(), Self::Error> {
            self.sent.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn poll_flush(
            self: Pin<&mut Self>,
            _context: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn poll_close(
            self: Pin<&mut Self>,
            _context: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }
    }

    impl Stream for MockSocket {
        type Item = Result<Message, Infallible>;

        fn poll_next(
            mut self: Pin<&mut Self>,
            _context: &mut Context<'_>,
        ) -> Poll<Option<Self::Item>> {
            Poll::Ready(self.incoming.pop_front())
        }
    }

    #[tokio::test]
    async fn pending_socket_read_hits_liveness_timeout() {
        let mut socket = futures_util::stream::pending::<Result<Message, Infallible>>();
        let result = next_frame_with_timeout(&mut socket, Duration::from_millis(1)).await;
        assert!(result.is_err());
    }
}
