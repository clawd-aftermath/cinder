use crate::{
    account::{Account, AccountCap, Position},
    bigint::WireBigInt,
    candle::{Candle, CandleInterval, CandleUpdate},
    market::{MarketData, MarketPrice, MarketStats, OracleUpdate},
    orderbook::{OrderBook, OrderBookUpdate},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConnectionStatus {
    Syncing,
    Connected,
    Reconnecting { attempt: u32 },
    Disconnected,
}

impl ConnectionStatus {
    pub fn label(&self) -> String {
        match self {
            Self::Syncing => "syncing snapshot".to_owned(),
            Self::Connected => "live".to_owned(),
            Self::Reconnecting { attempt } => format!("reconnecting ({attempt})"),
            Self::Disconnected => "disconnected".to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarketSummary {
    pub market_id: String,
    pub price: MarketPrice,
    pub stats: Option<MarketStats>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarketSnapshot {
    pub market_id: String,
    pub price: MarketPrice,
    pub stats: Option<MarketStats>,
    pub orderbook: OrderBook,
    pub candles: Vec<Candle>,
}

#[derive(Debug)]
pub struct AppState {
    pub markets: Vec<MarketData>,
    pub selected: usize,
    pub snapshot: Option<MarketSnapshot>,
    pub status: ConnectionStatus,
    pub last_error: Option<String>,
    pub wallet_address: Option<String>,
    pub account_caps: Vec<AccountCap>,
    pub selected_account: usize,
    pub account: Option<Account>,
    pub account_error: Option<String>,
    stream_epoch: u64,
    account_refresh_epoch: u64,
}

impl AppState {
    pub fn new(markets: Vec<MarketData>) -> Self {
        Self {
            markets,
            selected: 0,
            snapshot: None,
            status: ConnectionStatus::Disconnected,
            last_error: None,
            wallet_address: None,
            account_caps: Vec::new(),
            selected_account: 0,
            account: None,
            account_error: None,
            stream_epoch: 0,
            account_refresh_epoch: 0,
        }
    }

    pub fn configure_wallet(&mut self, wallet_address: Option<String>) {
        self.wallet_address = wallet_address;
        self.account_caps.clear();
        self.selected_account = 0;
        self.account = None;
        self.account_error = None;
    }

    pub fn set_account_caps(&mut self, account_caps: Vec<AccountCap>) {
        self.account_caps = account_caps;
        self.selected_account = 0;
        self.account = None;
        self.account_error = None;
    }

    pub fn selected_account_cap(&self) -> Option<&AccountCap> {
        self.account_caps.get(self.selected_account)
    }

    pub fn selected_position(&self) -> Option<&Position> {
        let market_id = self.selected_market_id()?;
        self.account
            .as_ref()?
            .positions
            .iter()
            .find(|position| position.market_id == market_id)
    }

    pub fn cycle_account(&mut self) -> bool {
        if self.account_caps.len() < 2 {
            return false;
        }
        self.selected_account = (self.selected_account + 1) % self.account_caps.len();
        self.account = None;
        self.account_error = None;
        true
    }

    pub fn begin_account_refresh(&mut self) -> Option<(u64, WireBigInt)> {
        let account_id = self.selected_account_cap()?.account_id.clone();
        self.account_refresh_epoch = self
            .account_refresh_epoch
            .checked_add(1)
            .expect("account refresh epoch exhausted");
        Some((self.account_refresh_epoch, account_id))
    }

    pub fn apply_account_refresh(
        &mut self,
        epoch: u64,
        account_id: &WireBigInt,
        result: Result<Account, String>,
    ) -> bool {
        let is_current = epoch == self.account_refresh_epoch
            && self
                .selected_account_cap()
                .is_some_and(|cap| &cap.account_id == account_id);
        if !is_current {
            return false;
        }
        match result {
            Ok(account) if &account.account_id == account_id => {
                self.account = Some(account);
                self.account_error = None;
            }
            Ok(_) => {
                self.account_error = Some("account response ID did not match selection".to_owned());
            }
            Err(error) => self.account_error = Some(error),
        }
        true
    }

    pub fn set_account_error(&mut self, error: impl Into<String>) {
        self.account_error = Some(error.into());
    }

    pub fn begin_stream(&mut self) -> u64 {
        self.stream_epoch = self
            .stream_epoch
            .checked_add(1)
            .expect("stream epoch exhausted");
        self.snapshot = None;
        self.status = ConnectionStatus::Syncing;
        self.last_error = None;
        self.stream_epoch
    }

    pub fn stream_epoch(&self) -> u64 {
        self.stream_epoch
    }

    pub fn selected_market_id(&self) -> Option<&str> {
        self.markets
            .get(self.selected)
            .map(|entry| entry.market.object_id.as_str())
    }

    pub fn move_selection(&mut self, delta: isize) -> bool {
        if self.markets.is_empty() {
            return false;
        }
        let old = self.selected;
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.markets.len() - 1);
        old != self.selected
    }

    pub fn replace_snapshot(&mut self, snapshot: MarketSnapshot) {
        self.snapshot = Some(snapshot);
        self.last_error = None;
    }

    pub fn apply_oracle(&mut self, update: OracleUpdate) {
        if let Some(snapshot) = &mut self.snapshot
            && snapshot.market_id == update.market_id
        {
            snapshot.price.base_price = update.base_price;
            snapshot.price.collateral_price = update.collateral_price;
        }
    }

    pub fn apply_market_summary(
        &mut self,
        market_id: &str,
        price: MarketPrice,
        stats: Option<MarketStats>,
    ) -> bool {
        let Some(snapshot) = &mut self.snapshot else {
            return false;
        };
        if snapshot.market_id != market_id || price.market_id != market_id {
            return false;
        }
        snapshot.price = price;
        snapshot.stats = stats;
        true
    }

    pub fn apply_orderbook(&mut self, update: OrderBookUpdate) -> bool {
        let Some(snapshot) = &mut self.snapshot else {
            return false;
        };
        if snapshot.market_id != update.market_id {
            return false;
        }
        let Ok(current_nonce) = snapshot.orderbook.nonce.to_u128() else {
            self.last_error = Some("current order-book nonce exceeds u128".to_owned());
            return false;
        };
        let Ok(update_nonce) = update.orderbook_deltas.nonce.to_u128() else {
            self.last_error = Some("updated order-book nonce exceeds u128".to_owned());
            return false;
        };
        if update_nonce <= current_nonce {
            return false;
        }
        snapshot.orderbook = snapshot.orderbook.clone().applying(update.orderbook_deltas);
        true
    }

    pub fn apply_candle(&mut self, update: CandleUpdate) {
        if update.interval != CandleInterval::FifteenMinutes {
            return;
        }
        if let Some(snapshot) = &mut self.snapshot
            && snapshot.market_id == update.market_id
        {
            match snapshot.candles.last_mut() {
                Some(last) if last.timestamp == update.last_candle.timestamp => {
                    *last = update.last_candle;
                }
                Some(last) if last.timestamp > update.last_candle.timestamp => return,
                _ => snapshot.candles.push(update.last_candle),
            }
            if snapshot.candles.len() > 192 {
                let excess = snapshot.candles.len() - 192;
                snapshot.candles.drain(..excess);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use crate::{
        account::{AccountPositionsResponse, OwnedAccountsResponse},
        bigint::WireBigInt,
        market::{MarketPrice, MarketStats},
        orderbook::{Level, OrderBook},
    };

    use super::*;

    fn snapshot(nonce: &str, price: f64) -> MarketSnapshot {
        MarketSnapshot {
            market_id: "0xbtc".to_owned(),
            price: MarketPrice {
                market_id: "0xbtc".to_owned(),
                base_price: price,
                collateral_price: 1.0,
                mid_price: Some(price),
                mark_price: price,
            },
            stats: Some(MarketStats {
                volume_usd: 0.0,
                volume_base_asset_amount: 0.0,
                price_change: 0.0,
                price_change_percentage: 0.0,
                base_price: price,
                collateral_price: 1.0,
                mid_price: Some(price),
                mark_price: price,
            }),
            orderbook: OrderBook {
                asks: vec![Level {
                    price: price + 1.0,
                    size: 1.0,
                }],
                bids: vec![Level {
                    price: price - 1.0,
                    size: 1.0,
                }],
                asks_total_size: 1.0,
                bids_total_size: 1.0,
                best_bid_price: Some(price - 1.0),
                best_ask_price: Some(price + 1.0),
                mid_price: Some(price),
                nonce: WireBigInt::from_str(nonce).unwrap(),
            },
            candles: Vec::new(),
        }
    }

    #[test]
    fn reconnect_snapshot_replaces_stale_state_instead_of_merging() {
        let mut state = AppState::new(Vec::new());
        state.replace_snapshot(snapshot("1n", 100.0));
        state.snapshot.as_mut().unwrap().orderbook.bids.push(Level {
            price: 50.0,
            size: 999.0,
        });
        state.replace_snapshot(snapshot("9n", 110.0));
        assert_eq!(state.snapshot.as_ref().unwrap().orderbook.bids.len(), 1);
        assert_eq!(state.snapshot.as_ref().unwrap().price.base_price, 110.0);
    }

    #[test]
    fn account_selection_rejects_stale_refreshes() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/accounts.json")).unwrap();
        let mut owned: OwnedAccountsResponse =
            serde_json::from_value(serde_json::json!({ "accountCaps": fixture["accountCaps"] }))
                .unwrap();
        let mut second_cap = owned.account_caps[0].clone();
        second_cap.account_id = WireBigInt::from_str("43n").unwrap();
        owned.account_caps.push(second_cap);
        let accounts: AccountPositionsResponse =
            serde_json::from_value(serde_json::json!({ "accounts": fixture["accounts"] })).unwrap();

        let mut state = AppState::new(Vec::new());
        state.configure_wallet(Some(
            "0x1111111111111111111111111111111111111111111111111111111111111111".to_owned(),
        ));
        state.set_account_caps(owned.account_caps);
        let (old_epoch, old_id) = state.begin_account_refresh().unwrap();
        assert!(state.cycle_account());
        let (current_epoch, current_id) = state.begin_account_refresh().unwrap();

        assert!(
            !state.apply_account_refresh(old_epoch, &old_id, Ok(accounts.accounts[0].clone()),)
        );
        let mut current = accounts.accounts[0].clone();
        current.account_id = current_id.clone();
        assert!(state.apply_account_refresh(current_epoch, &current_id, Ok(current)));
        assert_eq!(
            state.account.as_ref().unwrap().account_id.digits(),
            current_id.digits()
        );
    }

    #[test]
    fn market_only_state_has_no_account_mode() {
        let state = AppState::new(Vec::new());
        assert_eq!(state.wallet_address, None);
        assert!(state.account_caps.is_empty());
        assert!(state.account.is_none());
        assert!(state.account_error.is_none());
    }

    #[test]
    fn candle_updates_reject_wrong_intervals_and_out_of_order_data() {
        let mut state = AppState::new(Vec::new());
        let mut initial = snapshot("1n", 100.0);
        initial.candles.push(Candle {
            timestamp: 200,
            open: 100.0,
            close: 101.0,
            high: 102.0,
            low: 99.0,
            volume: 1.0,
        });
        state.replace_snapshot(initial);

        for (interval, timestamp) in [
            (CandleInterval::OneMinute, 300),
            (CandleInterval::FifteenMinutes, 100),
        ] {
            state.apply_candle(CandleUpdate {
                market_id: "0xbtc".to_owned(),
                interval,
                last_candle: Candle {
                    timestamp,
                    open: 1.0,
                    close: 2.0,
                    high: 3.0,
                    low: 0.5,
                    volume: 4.0,
                },
            });
        }

        let candles = &state.snapshot.as_ref().unwrap().candles;
        assert_eq!(candles.len(), 1);
        assert_eq!(candles[0].timestamp, 200);
    }

    #[test]
    fn orderbook_updates_are_monotonic_by_numeric_nonce() {
        let mut state = AppState::new(Vec::new());
        state.replace_snapshot(snapshot("105n", 100.0));

        let mut stale: OrderBookUpdate =
            serde_json::from_str(include_str!("../tests/fixtures/ws-orderbook-delta.json"))
                .unwrap();
        stale.market_id = "0xbtc".to_owned();
        stale.orderbook_deltas.nonce = WireBigInt::from_str("100n").unwrap();
        assert!(!state.apply_orderbook(stale));
        assert_eq!(
            state.snapshot.as_ref().unwrap().orderbook.nonce.digits(),
            "105"
        );

        let mut current: OrderBookUpdate =
            serde_json::from_str(include_str!("../tests/fixtures/ws-orderbook-delta.json"))
                .unwrap();
        current.market_id = "0xbtc".to_owned();
        current.orderbook_deltas.nonce = WireBigInt::from_str("110n").unwrap();
        assert!(state.apply_orderbook(current));
        assert_eq!(
            state.snapshot.as_ref().unwrap().orderbook.nonce.digits(),
            "110"
        );
    }

    #[test]
    fn market_summary_refreshes_price_and_allows_missing_stats() {
        let mut state = AppState::new(Vec::new());
        state.replace_snapshot(snapshot("1n", 100.0));
        assert!(state.apply_market_summary(
            "0xbtc",
            MarketPrice {
                market_id: "0xbtc".to_owned(),
                base_price: 110.0,
                collateral_price: 1.0,
                mid_price: Some(109.0),
                mark_price: 108.0,
            },
            None,
        ));
        let snapshot = state.snapshot.as_ref().unwrap();
        assert_eq!(snapshot.price.mark_price, 108.0);
        assert!(snapshot.stats.is_none());
    }
}
