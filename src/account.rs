use serde::{Deserialize, Serialize};

use crate::bigint::WireBigInt;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountCap {
    pub wallet_address: String,
    pub account_id: WireBigInt,
    pub collateral_coin_type: String,
    pub collateral: WireBigInt,
    pub object_version: f64,
    pub object_digest: String,
    pub object_id: String,
    pub account_object_id: String,
    pub is_agent: bool,
    pub account_object_initial_shared_version: WireBigInt,
    pub whitelisted_agent_cap_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub account_id: WireBigInt,
    pub total_equity_usd: f64,
    pub available_collateral: f64,
    pub available_collateral_usd: f64,
    pub total_unrealized_fundings_usd: f64,
    pub total_unrealized_pnl_usd: f64,
    pub positions: Vec<Position>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub collateral: f64,
    pub base_asset_amount: f64,
    pub quote_asset_notional_amount: f64,
    pub cum_funding_rate_long: f64,
    pub cum_funding_rate_short: f64,
    pub asks_quantity: f64,
    pub bids_quantity: f64,
    pub market_id: String,
    pub pending_orders: Vec<PendingOrder>,
    pub leverage: f64,
    pub collateral_usd: f64,
    pub margin_ratio: f64,
    pub free_margin_usd: f64,
    pub free_collateral: f64,
    pub unrealized_fundings_usd: f64,
    pub unrealized_pnl_usd: f64,
    pub entry_price: f64,
    pub liquidation_price: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PendingOrder {
    pub order_id: WireBigInt,
    pub side: OrderSide,
    pub current_size: WireBigInt,
    pub initial_size: WireBigInt,
    pub client_order_id: Option<WireBigInt>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrderSide {
    Bid,
    Ask,
}

impl<'de> Deserialize<'de> for OrderSide {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        match u8::deserialize(deserializer)? {
            0 => Ok(Self::Bid),
            1 => Ok(Self::Ask),
            side => Err(serde::de::Error::custom(format!(
                "pending order side must be 0 or 1, received {side}"
            ))),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedAccountsResponse {
    pub account_caps: Vec<AccountCap>,
}

#[derive(Debug, Deserialize)]
pub struct AccountPositionsResponse {
    pub accounts: Vec<Account>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OwnedAccountsRequest<'a> {
    pub wallet_address: &'a str,
    pub collateral_coin_types: &'a [&'a str],
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AccountPositionsRequest<'a> {
    pub account_ids: &'a [WireBigInt],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub market_ids: Option<&'a [String]>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_owned_caps_and_account_positions() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/accounts.json")).unwrap();
        let owned: OwnedAccountsResponse =
            serde_json::from_value(serde_json::json!({ "accountCaps": fixture["accountCaps"] }))
                .unwrap();
        let positions: AccountPositionsResponse =
            serde_json::from_value(serde_json::json!({ "accounts": fixture["accounts"] })).unwrap();

        assert_eq!(owned.account_caps[0].account_id.digits(), "42");
        assert_eq!(owned.account_caps[0].collateral.digits(), "125000000");
        assert_eq!(
            positions.accounts[0].positions[0].pending_orders[0].side,
            OrderSide::Bid
        );
        assert_eq!(
            positions.accounts[0].positions[0].pending_orders[0]
                .client_order_id
                .as_ref()
                .unwrap()
                .digits(),
            "77"
        );
    }

    #[test]
    fn rejects_malformed_account_bigints_and_order_sides() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/accounts.json")).unwrap();
        let mut cap = fixture["accountCaps"][0].clone();
        cap["accountId"] = serde_json::json!("42");
        assert!(serde_json::from_value::<AccountCap>(cap).is_err());

        let mut account = fixture["accounts"][0].clone();
        account["positions"][0]["pendingOrders"][0]["currentSize"] = serde_json::json!(100);
        assert!(serde_json::from_value::<Account>(account).is_err());

        let mut account = fixture["accounts"][0].clone();
        account["positions"][0]["pendingOrders"][0]["side"] = serde_json::json!(2);
        assert!(serde_json::from_value::<Account>(account).is_err());
    }

    #[test]
    fn serializes_account_ids_with_exact_bigint_wire_format() {
        let account_ids = ["42n".parse::<WireBigInt>().unwrap()];
        let request = AccountPositionsRequest {
            account_ids: &account_ids,
            market_ids: None,
        };
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({ "accountIds": ["42n"] })
        );
    }
}
