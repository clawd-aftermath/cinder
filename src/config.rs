use std::env;

use url::Url;

use crate::error::Error;

pub const DEFAULT_API_URL: &str = "https://v2-preview.aftermath.finance";
pub const MAINNET_USDC_TYPE: &str =
    "0xdba34672e30cb065b1f93e3ab55318768fd6fef66c15942c9f7cb846e2f900e7::usdc::USDC";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Config {
    base_url: Url,
    wallet_address: Option<String>,
}

impl Config {
    pub fn from_env() -> Result<Self, Error> {
        let value = match env::var("AFTERMATH_API_URL") {
            Ok(value) if !value.trim().is_empty() => value,
            Ok(_) | Err(env::VarError::NotPresent) => DEFAULT_API_URL.to_owned(),
            Err(env::VarError::NotUnicode(_)) => {
                return Err(Error::Config(
                    "AFTERMATH_API_URL must be valid Unicode".to_owned(),
                ));
            }
        };
        let wallet_address = match env::var("AFTERMATH_WALLET_ADDRESS") {
            Ok(address) if !address.trim().is_empty() => Some(address),
            Ok(_) => None,
            Err(env::VarError::NotPresent) => None,
            Err(env::VarError::NotUnicode(_)) => {
                return Err(Error::Config(
                    "AFTERMATH_WALLET_ADDRESS must be valid Unicode".to_owned(),
                ));
            }
        };
        Self::new(&value)?.with_wallet_address(wallet_address.as_deref())
    }

    pub fn new(value: &str) -> Result<Self, Error> {
        let mut base_url = Url::parse(value.trim())?;
        if !matches!(base_url.scheme(), "http" | "https") {
            return Err(Error::Config(
                "AFTERMATH_API_URL must use http or https".to_owned(),
            ));
        }
        if !base_url.username().is_empty() || base_url.password().is_some() {
            return Err(Error::Config(
                "AFTERMATH_API_URL must not contain credentials".to_owned(),
            ));
        }
        base_url.set_query(None);
        base_url.set_fragment(None);
        if !base_url.path().ends_with('/') {
            base_url.set_path(&format!("{}/", base_url.path()));
        }
        Ok(Self {
            base_url,
            wallet_address: None,
        })
    }

    pub fn with_wallet_address(mut self, address: Option<&str>) -> Result<Self, Error> {
        self.wallet_address = address.map(normalize_sui_address).transpose()?;
        Ok(self)
    }

    pub fn endpoint(&self, path: &str) -> Result<Url, Error> {
        Ok(self.base_url.join(path.trim_start_matches('/'))?)
    }

    pub fn websocket_endpoint(&self) -> Result<Url, Error> {
        let mut url = self.endpoint("api/perpetuals/ws/updates")?;
        let scheme = match url.scheme() {
            "https" => "wss",
            "http" => "ws",
            other => return Err(Error::Config(format!("unsupported URL scheme: {other}"))),
        };
        url.set_scheme(scheme)
            .map_err(|_| Error::Config("could not construct WebSocket URL".to_owned()))?;
        Ok(url)
    }

    pub fn wallet_address(&self) -> Option<&str> {
        self.wallet_address.as_deref()
    }
}

fn normalize_sui_address(value: &str) -> Result<String, Error> {
    let value = value.trim();
    let Some(hex) = value.strip_prefix("0x") else {
        return Err(Error::Config(
            "AFTERMATH_WALLET_ADDRESS must start with 0x".to_owned(),
        ));
    };
    if hex.len() != 64 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(Error::Config(
            "AFTERMATH_WALLET_ADDRESS must contain exactly 64 hexadecimal digits after 0x"
                .to_owned(),
        ));
    }
    Ok(format!("0x{}", hex.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_base_url_and_builds_websocket_url() {
        let config = Config::new("https://example.test/root").unwrap();
        assert_eq!(
            config.endpoint("api/perpetuals/markets").unwrap().as_str(),
            "https://example.test/root/api/perpetuals/markets"
        );
        assert_eq!(
            config.websocket_endpoint().unwrap().as_str(),
            "wss://example.test/root/api/perpetuals/ws/updates"
        );
    }

    #[test]
    fn validates_and_normalizes_optional_wallet_address() {
        let address = format!("0x{}", "A1".repeat(32));
        let config = Config::new("https://example.test")
            .unwrap()
            .with_wallet_address(Some(&format!("  {address}  ")))
            .unwrap();
        assert_eq!(
            config.wallet_address(),
            Some(format!("0x{}", "a1".repeat(32)).as_str())
        );

        for invalid in [
            "",
            "1",
            "0X1111111111111111111111111111111111111111111111111111111111111111",
            "0x1111",
            "0xzz11111111111111111111111111111111111111111111111111111111111111",
        ] {
            assert!(
                Config::new("https://example.test")
                    .unwrap()
                    .with_wallet_address(Some(invalid))
                    .is_err(),
                "accepted invalid address {invalid:?}"
            );
        }
    }

    #[test]
    fn missing_wallet_preserves_market_only_configuration() {
        assert_eq!(
            Config::new("https://example.test")
                .unwrap()
                .wallet_address(),
            None
        );
    }

    #[test]
    fn rejects_credentials_in_api_urls() {
        for url in [
            "https://user@example.test",
            "https://user:pass@example.test",
        ] {
            assert!(Config::new(url).is_err(), "accepted credentials in {url}");
        }
    }
}
