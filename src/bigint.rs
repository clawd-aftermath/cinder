use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct WireBigInt(String);

impl WireBigInt {
    pub fn digits(&self) -> &str {
        &self.0
    }

    pub fn from_u128(value: u128) -> Self {
        Self(value.to_string())
    }

    pub fn to_u128(&self) -> Result<u128, String> {
        self.0
            .parse()
            .map_err(|_| format!("native BigInt does not fit in u128: {}", self.0))
    }

    fn validate(value: &str) -> bool {
        let digits = value.strip_suffix('n').unwrap_or(value);
        let unsigned = digits.strip_prefix('-').unwrap_or(digits);
        !unsigned.is_empty()
            && unsigned.bytes().all(|byte| byte.is_ascii_digit())
            && (unsigned == "0" || !unsigned.starts_with('0'))
            && digits != "-0"
    }
}

impl fmt::Display for WireBigInt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}n", self.0)
    }
}

impl FromStr for WireBigInt {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if !Self::validate(value) {
            return Err(format!("invalid native BigInt value: {value}"));
        }
        Ok(Self(value.strip_suffix('n').unwrap_or(value).to_owned()))
    }
}

impl Serialize for WireBigInt {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for WireBigInt {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        if !value.ends_with('n') {
            return Err(de::Error::custom(
                "native BigInt must be a JSON string ending in n",
            ));
        }
        Self::from_str(&value).map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_values_beyond_javascript_integer_precision() {
        let json = r#""18446744073709551615n""#;
        let value: WireBigInt = serde_json::from_str(json).unwrap();
        assert_eq!(value.digits(), "18446744073709551615");
        assert_eq!(serde_json::to_string(&value).unwrap(), json);
    }

    #[test]
    fn rejects_approximate_or_unsuffixed_values() {
        assert!(serde_json::from_str::<WireBigInt>("42").is_err());
        assert!(serde_json::from_str::<WireBigInt>(r#""42""#).is_err());
        assert!(serde_json::from_str::<WireBigInt>(r#""1.5n""#).is_err());
        assert!(serde_json::from_str::<WireBigInt>(r#""0007n""#).is_err());
        assert!(serde_json::from_str::<WireBigInt>(r#""-0n""#).is_err());
    }

    #[test]
    fn converts_to_u128_without_lexical_ordering() {
        let small = WireBigInt::from_u128(9);
        let large = WireBigInt::from_u128(10);
        assert!(small.to_u128().unwrap() < large.to_u128().unwrap());
    }
}
