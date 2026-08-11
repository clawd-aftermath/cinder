use serde::Deserialize;

use crate::bigint::WireBigInt;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Level {
    pub size: f64,
    pub price: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OrderBook {
    pub asks: Vec<Level>,
    pub bids: Vec<Level>,
    pub asks_total_size: f64,
    pub bids_total_size: f64,
    pub best_bid_price: Option<f64>,
    pub best_ask_price: Option<f64>,
    pub mid_price: Option<f64>,
    pub nonce: WireBigInt,
}

impl OrderBook {
    pub fn normalized(mut self) -> Self {
        self.asks = aggregate(self.asks, false);
        self.bids = aggregate(self.bids, true);
        self.asks_total_size = self.asks.iter().map(|level| level.size).sum();
        self.bids_total_size = self.bids.iter().map(|level| level.size).sum();
        self.best_ask_price = self.asks.first().map(|level| level.price);
        self.best_bid_price = self.bids.first().map(|level| level.price);
        self.mid_price = self
            .best_bid_price
            .zip(self.best_ask_price)
            .map(|(bid, ask)| (bid + ask) / 2.0);
        self
    }

    pub fn applying(mut self, deltas: OrderBookDeltas) -> Self {
        apply_level_deltas(&mut self.asks, deltas.asks_deltas);
        apply_level_deltas(&mut self.bids, deltas.bids_deltas);
        self.nonce = deltas.nonce;
        self.normalized()
    }
}

fn apply_level_deltas(levels: &mut Vec<Level>, deltas: Vec<Level>) {
    for delta in deltas {
        if let Some(level) = levels.iter_mut().find(|level| level.price == delta.price) {
            level.size += delta.size;
        } else if delta.size > 0.0 {
            levels.push(delta);
        }
    }
}

fn aggregate(mut levels: Vec<Level>, descending: bool) -> Vec<Level> {
    levels.retain(|level| level.price.is_finite() && level.size.is_finite() && level.size > 0.0);
    levels.sort_by(|left, right| {
        let order = left.price.total_cmp(&right.price);
        if descending { order.reverse() } else { order }
    });
    let mut result: Vec<Level> = Vec::with_capacity(levels.len());
    for level in levels {
        if let Some(last) = result.last_mut()
            && last.price == level.price
        {
            last.size += level.size;
            continue;
        }
        result.push(level);
    }
    result
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MarketOrderBook {
    pub orderbook: OrderBook,
    pub market_id: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OrderBookUpdate {
    pub market_id: String,
    pub orderbook_deltas: OrderBookDeltas,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OrderBookDeltas {
    pub asks_deltas: Vec<Level>,
    pub bids_deltas: Vec<Level>,
    pub asks_total_size_delta: f64,
    pub bids_total_size_delta: f64,
    pub nonce: WireBigInt,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct OrderBooksResponse {
    pub orderbooks: Vec<MarketOrderBook>,
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    #[test]
    fn deserializes_preview_orderbook_fixture() {
        let response: OrderBooksResponse =
            serde_json::from_str(include_str!("../tests/fixtures/orderbooks.json")).unwrap();
        assert_eq!(response.orderbooks[0].orderbook.nonce.digits(), "307309197");
        assert_eq!(response.orderbooks[0].orderbook.asks.len(), 2);
    }

    #[test]
    fn aggregates_duplicate_price_levels_and_sorts_sides() {
        let book = OrderBook {
            asks: vec![
                Level {
                    price: 102.0,
                    size: 1.0,
                },
                Level {
                    price: 101.0,
                    size: 2.0,
                },
                Level {
                    price: 101.0,
                    size: 3.0,
                },
            ],
            bids: vec![
                Level {
                    price: 99.0,
                    size: 1.0,
                },
                Level {
                    price: 100.0,
                    size: 2.0,
                },
                Level {
                    price: 100.0,
                    size: 4.0,
                },
            ],
            asks_total_size: 0.0,
            bids_total_size: 0.0,
            best_bid_price: None,
            best_ask_price: None,
            mid_price: None,
            nonce: WireBigInt::from_str("1n").unwrap(),
        }
        .normalized();
        assert_eq!(
            book.asks,
            vec![
                Level {
                    price: 101.0,
                    size: 5.0
                },
                Level {
                    price: 102.0,
                    size: 1.0
                }
            ]
        );
        assert_eq!(
            book.bids,
            vec![
                Level {
                    price: 100.0,
                    size: 6.0
                },
                Level {
                    price: 99.0,
                    size: 1.0
                }
            ]
        );
        assert_eq!(book.mid_price, Some(100.5));
    }

    #[test]
    fn applies_signed_deltas_and_removes_empty_levels() {
        let mut book: OrderBooksResponse =
            serde_json::from_str(include_str!("../tests/fixtures/orderbooks.json")).unwrap();
        let update: OrderBookUpdate =
            serde_json::from_str(include_str!("../tests/fixtures/ws-orderbook-delta.json"))
                .unwrap();
        let removed_price = update.orderbook_deltas.asks_deltas[0].price;
        book.orderbooks[0].orderbook.asks[0] = Level {
            price: update.orderbook_deltas.asks_deltas[0].price,
            size: 0.00015,
        };
        let updated = book
            .orderbooks
            .remove(0)
            .orderbook
            .applying(update.orderbook_deltas);
        assert_eq!(updated.nonce.digits(), "307309237");
        assert!(
            updated
                .asks
                .iter()
                .all(|level| level.price != removed_price)
        );
        assert_eq!(
            updated
                .bids
                .iter()
                .find(|level| level.price == 63952.5988)
                .map(|level| level.size),
            Some(0.00015)
        );
    }
}
