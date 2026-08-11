use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Candle {
    pub timestamp: u64,
    pub open: f64,
    pub close: f64,
    pub high: f64,
    pub low: f64,
    pub volume: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct CandleHistoryResponse {
    pub candles: Vec<Candle>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandleHistoryRequest<'a> {
    pub market_id: &'a str,
    pub from_timestamp: u64,
    pub to_timestamp: u64,
    pub resolution: CandleInterval,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum CandleInterval {
    #[serde(rename = "1m")]
    OneMinute,
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "15m")]
    FifteenMinutes,
    #[serde(rename = "30m")]
    ThirtyMinutes,
    #[serde(rename = "1h")]
    OneHour,
    #[serde(rename = "4h")]
    FourHours,
    #[serde(rename = "12h")]
    TwelveHours,
    #[serde(rename = "1d")]
    OneDay,
    #[serde(rename = "3d")]
    ThreeDays,
    #[serde(rename = "1w")]
    OneWeek,
    #[serde(rename = "1mo")]
    OneMonth,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CandleUpdate {
    pub market_id: String,
    pub interval: CandleInterval,
    pub last_candle: Candle,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_preview_candle_fixture() {
        let response: CandleHistoryResponse =
            serde_json::from_str(include_str!("../tests/fixtures/candles.json")).unwrap();
        assert_eq!(response.candles.len(), 2);
        assert_eq!(response.candles[1].close, 64010.25);
    }
}
