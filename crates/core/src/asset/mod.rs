use std::fmt;

use alloy_primitives::{
    Address, U256, address,
    utils::{UnitsError, format_units},
};
use edw_network::NetworkEndpointError;
use edw_primitives::{AssetId, AssetMetadata, NetworkId};
use serde::Serialize;

const ETH_METADATA: AssetMetadata = AssetMetadata::new_const("Ether", "ETH", 18);
const USDC_METADATA: AssetMetadata = AssetMetadata::new_const("USD Coin", "USDC", 6);
const USDT_METADATA: AssetMetadata = AssetMetadata::new_const("Tether", "USDT", 6);
const DAI_METADATA: AssetMetadata = AssetMetadata::new_const("Dai", "DAI", 18);
const WBTC_METADATA: AssetMetadata = AssetMetadata::new_const("Wrapped Bitcoin", "WBTC", 8);
const WETH_METADATA: AssetMetadata = AssetMetadata::new_const("Wrapped Ether", "WETH", 18);

static MAINNET_ASSETS: &[Asset] = &[
    Asset::native_const(1, ETH_METADATA),
    Asset::erc20_const(
        1,
        address!("0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"),
        USDC_METADATA,
    ),
    Asset::erc20_const(
        1,
        address!("0xdAC17F958D2ee523a2206206994597C13D831ec7"),
        USDT_METADATA,
    ),
    Asset::erc20_const(
        1,
        address!("0x6B175474E89094C44Da98b954EedeAC495271d0F"),
        DAI_METADATA,
    ),
    Asset::erc20_const(
        1,
        address!("0x2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599"),
        WBTC_METADATA,
    ),
    Asset::erc20_const(
        1,
        address!("0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"),
        WETH_METADATA,
    ),
];

static SEPOLIA_ASSETS: &[Asset] = &[
    Asset::native_const(11_155_111, ETH_METADATA),
    Asset::erc20_const(
        11_155_111,
        address!("0x1c7D4B196Cb0C7B01d743Fbc6116a902379C7238"),
        USDC_METADATA,
    ),
    Asset::erc20_const(
        11_155_111,
        address!("0xFF34B3d4Aee8ddCd6F9AFFFB6Fe49bD371b8a357"),
        DAI_METADATA,
    ),
    Asset::erc20_const(
        11_155_111,
        address!("0xfFf9976782d46CC05630D1f6eBAb18b2324d6B14"),
        WETH_METADATA,
    ),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Asset {
    id: AssetId,
    metadata: AssetMetadata,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ParseAmountError {
    #[error("invalid amount: {0}")]
    Invalid(String),
    #[error("too many decimals")]
    TooManyDecimals,
    #[error("overflow")]
    Overflow,
}

#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    #[error("{0} is unregistered")]
    Unregistered(AssetId),
    #[error("{id} is not on this wallet's network, {network}")]
    WrongNetwork { id: AssetId, network: NetworkId },
    #[error("amount invalid: {0}")]
    ParseAmount(#[from] ParseAmountError),
    #[error("amount cannot be formatted: {0}")]
    FormatAmount(#[from] UnitsError),
    #[error("network error: {0}")]
    Network(#[from] NetworkEndpointError),
    #[error("{0} returned no valid decimals(); it may not be an ERC-20")]
    NoDecimals(Address),
    #[error("{0} is not a tracked asset")]
    NotTracked(AssetId),
    #[error("the native asset is always tracked")]
    NativeAlwaysTracked,
}

impl Asset {
    #[must_use]
    pub const fn new(id: AssetId, metadata: AssetMetadata) -> Self {
        Asset { id, metadata }
    }

    #[must_use]
    pub const fn native_const(chain_id: u64, metadata: AssetMetadata) -> Self {
        Asset {
            id: AssetId::native(chain_id),
            metadata,
        }
    }

    #[must_use]
    pub const fn erc20_const(chain_id: u64, address: Address, metadata: AssetMetadata) -> Self {
        Asset {
            id: AssetId::erc20(chain_id, address),
            metadata,
        }
    }

    /// The native asset of `network`.
    #[must_use]
    pub const fn native(network: NetworkId) -> Self {
        match network {
            _ => Self::native_const(network.0, ETH_METADATA),
        }
    }

    /// The assets a new profile on `network` tracks. Always includes the native asset.
    #[must_use]
    pub fn default_assets(network: NetworkId) -> Vec<Asset> {
        match network {
            NetworkId::MAINNET => MAINNET_ASSETS.to_vec(),
            NetworkId::SEPOLIA => SEPOLIA_ASSETS.to_vec(),
            _ => vec![Asset::native(network)],
        }
    }

    #[must_use]
    pub const fn id(&self) -> AssetId {
        self.id
    }

    #[must_use]
    pub const fn metadata(&self) -> &AssetMetadata {
        &self.metadata
    }

    /// Parses a decimal amount such as `1.5` into base units of an asset with `decimals`.
    pub fn parse_amount(&self, amount: &str) -> Result<U256, AssetError> {
        Ok(parse_amount(amount, self.metadata.decimals as usize)?)
    }

    /// Formats a base unit amount into a human-readable decimal string for the asset.
    pub fn format_amount(&self, amount: U256) -> Result<String, AssetError> {
        Ok(format_amount(amount, self.metadata.decimals)?)
    }
}

impl fmt::Display for Asset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.metadata.symbol)?;
        if let Some(address) = self.id.address() {
            write!(f, " {address}")?;
        }
        Ok(())
    }
}

/// Formats `amount` wei as a decimal ETH string, such as `1.5`.
#[must_use]
pub fn format_eth(amount: U256) -> String {
    format_amount(amount, ETH_METADATA.decimals).unwrap_or_else(|_| amount.to_string())
}

fn parse_amount(amount: &str, decimals: usize) -> Result<U256, ParseAmountError> {
    let (whole, frac) = amount.split_once('.').unwrap_or((amount, ""));

    // remove trailing zeros
    let frac = frac.trim_end_matches('0');

    let has_digits = !(whole.is_empty() && frac.is_empty());
    let all_digits = whole
        .bytes()
        .chain(frac.bytes())
        .all(|b| b.is_ascii_digit());
    if !has_digits || !all_digits {
        return Err(ParseAmountError::Invalid(amount.to_string()));
    }

    if frac.len() > decimals {
        return Err(ParseAmountError::TooManyDecimals);
    }

    let padding = std::iter::repeat_n(b'0', decimals - frac.len());

    whole
        .bytes()
        .chain(frac.bytes())
        .chain(padding)
        .try_fold(U256::ZERO, |acc, b| {
            acc.checked_mul(U256::from(10))?
                .checked_add(U256::from(b - b'0'))
        })
        .ok_or(ParseAmountError::Overflow)
}

fn format_amount(amount: U256, decimals: u8) -> Result<String, UnitsError> {
    // `format_units` always writes a `.` so this never trims a whole number's zeros.
    Ok(format_units(amount, decimals)?
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_amount() {
        let cases = [
            ("1", 0, Ok(1)),
            ("1.", 0, Ok(1)),
            ("1.5", 1, Ok(15)),
            ("1.50", 2, Ok(150)),
            ("0.1", 1, Ok(1)),
            ("0.01", 2, Ok(1)),
            ("0.001", 3, Ok(1)),
            ("0", 0, Ok(0)),
            ("asd", 0, Err(ParseAmountError::Invalid("asd".to_string()))),
            ("-1", 1, Err(ParseAmountError::Invalid("-1".to_string()))),
            ("1.5", 0, Err(ParseAmountError::TooManyDecimals)),
        ];
        for (amount, decimals, expected) in cases {
            assert_eq!(parse_amount(amount, decimals), expected.map(U256::from));
        }
    }

    #[test]
    fn test_format_amount() {
        let cases = [
            (1, 0, "1"),
            (15, 1, "1.5"),
            (150, 2, "1.5"),
            (100, 2, "1"),
            (100, 0, "100"),
            (0, 0, "0"),
            (0, 18, "0"),
            (1, 1, "0.1"),
            (1, 2, "0.01"),
            (1, 3, "0.001"),
        ];
        for (amount, decimals, expected) in cases {
            assert_eq!(
                format_amount(U256::from(amount), decimals).unwrap(),
                expected
            );
        }
    }
}
