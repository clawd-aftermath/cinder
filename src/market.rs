use serde::{Deserialize, Serialize};

use crate::bigint::WireBigInt;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Market {
    pub package_id: String,
    pub object_id: String,
    pub collateral_coin_type: String,
    pub market_params: MarketParams,
    pub market_state: MarketState,
    pub collateral_price: f64,
    pub index_price: f64,
    pub estimated_funding_rate: f64,
    pub next_funding_timestamp_ms: WireBigInt,
}

impl Market {
    pub fn symbol(&self) -> &str {
        &self.market_params.base_asset_symbol
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MarketParams {
    pub margin_ratio_initial: f64,
    pub margin_ratio_maintenance: f64,
    pub base_asset_symbol: String,
    pub base_price_feed_id: u32,
    pub collateral_price_feed_id: u32,
    pub funding_frequency_ms: WireBigInt,
    pub funding_period_ms: WireBigInt,
    pub premium_twap_frequency_ms: WireBigInt,
    pub premium_twap_period_ms: WireBigInt,
    pub spread_twap_frequency_ms: WireBigInt,
    pub spread_twap_period_ms: WireBigInt,
    pub maker_fee: f64,
    pub taker_fee: f64,
    pub liquidation_fee: f64,
    pub insurance_fund_fee: f64,
    pub min_order_usd_value: f64,
    pub lot_size: WireBigInt,
    pub tick_size: WireBigInt,
    pub scaling_factor: f64,
    pub priority_taker_fee: Option<f64>,
    pub max_pending_orders: WireBigInt,
    pub base_oracle_tolerance: WireBigInt,
    pub collateral_oracle_tolerance: WireBigInt,
    pub max_open_interest: f64,
    pub max_open_interest_threshold: f64,
    pub max_open_interest_position_percent: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MarketState {
    pub cum_funding_rate_long: f64,
    pub cum_funding_rate_short: f64,
    pub funding_last_update_timestamp: u64,
    pub premium_twap: f64,
    pub premium_twap_last_update_timestamp: u64,
    pub spread_twap: f64,
    pub spread_twap_last_update_timestamp: u64,
    pub open_interest: f64,
    pub fees_accrued: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MarketMetadata {
    pub symbol: String,
    pub display_name: Option<String>,
    pub category: String,
    pub image: String,
    pub collateral_symbol: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct AllMarketsResponse {
    pub markets: Vec<MarketIdentifier>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MarketIdentifier {
    pub object_id: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AllMarketsRequest<'a> {
    pub collateral_coin_type: &'a str,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MarketData {
    pub market: Market,
    pub metadata: Option<MarketMetadata>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MarketsResponse {
    pub market_datas: Vec<MarketData>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketIdsRequest<'a> {
    pub market_ids: &'a [String],
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MarketPrice {
    pub market_id: String,
    pub base_price: f64,
    pub collateral_price: f64,
    pub mid_price: Option<f64>,
    pub mark_price: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MarketPricesResponse {
    pub markets_prices: Vec<MarketPrice>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MarketStats {
    pub volume_usd: f64,
    pub volume_base_asset_amount: f64,
    pub price_change: f64,
    pub price_change_percentage: f64,
    pub base_price: f64,
    pub collateral_price: f64,
    pub mid_price: Option<f64>,
    pub mark_price: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MarketStatsResponse {
    pub markets_stats: Vec<MarketStats>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OracleUpdate {
    pub market_id: String,
    pub base_price: f64,
    pub collateral_price: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_current_market_and_metadata_shape() {
        let fixture = include_str!("../tests/fixtures/markets.json");
        let response: MarketsResponse = serde_json::from_str(fixture).unwrap();
        assert_eq!(response.market_datas[0].market.symbol(), "BTCUSD");
        assert_eq!(
            response.market_datas[0].metadata.as_ref().unwrap().symbol,
            "BTC"
        );
        assert_eq!(
            response.market_datas[0]
                .market
                .market_params
                .funding_frequency_ms
                .digits(),
            "3600000"
        );
    }

    #[test]
    fn deserializes_current_price_and_stats_shapes() {
        let prices: MarketPricesResponse =
            serde_json::from_str(include_str!("../tests/fixtures/prices.json")).unwrap();
        let stats: MarketStatsResponse =
            serde_json::from_str(include_str!("../tests/fixtures/stats.json")).unwrap();
        assert_eq!(prices.markets_prices[0].market_id, "0xbtc");
        assert_eq!(stats.markets_stats[0].volume_usd, 123.4);
        assert!(stats.markets_stats[0].price_change_percentage < 0.0);
    }

    #[test]
    fn discovery_only_requires_market_object_ids() {
        let response: AllMarketsResponse = serde_json::from_value(serde_json::json!({
            "markets": [{
                "objectId": "0xbtc",
                "futureField": { "can": "change" }
            }]
        }))
        .unwrap();
        assert_eq!(response.markets[0].object_id, "0xbtc");
    }
}
