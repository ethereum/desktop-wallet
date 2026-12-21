use std::{fmt, str::FromStr};

const NAMES: [(&str, NetworkId); 3] = [
    ("mainnet", NetworkId::MAINNET),
    ("sepolia", NetworkId::SEPOLIA),
    ("local", NetworkId::LOCAL),
];

/// An EVM network id. Displays and parses as a well-known name when one matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NetworkId(pub u64);

#[derive(Debug, thiserror::Error)]
#[error("unknown network `{0}`; expected mainnet, sepolia, local, or a numeric network id")]
pub struct ParseNetworkIdError(String);

impl NetworkId {
    pub const LOCAL: Self = Self(31_337);
    pub const MAINNET: Self = Self(1);
    pub const SEPOLIA: Self = Self(11_155_111);
}

impl fmt::Display for NetworkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match NAMES.iter().find(|(_, id)| id == self) {
            Some((name, _)) => name.fmt(f),
            None => self.0.fmt(f),
        }
    }
}

impl FromStr for NetworkId {
    type Err = ParseNetworkIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some((_, id)) = NAMES.iter().find(|(name, _)| name.eq_ignore_ascii_case(s)) {
            return Ok(*id);
        }
        s.parse()
            .map(Self)
            .map_err(|_| ParseNetworkIdError(s.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_parse_case_insensitively_to_their_network_id() {
        assert_eq!("mainnet".parse::<NetworkId>().ok(), Some(NetworkId(1)));
        assert_eq!(
            "SEPOLIA".parse::<NetworkId>().ok(),
            Some(NetworkId(11_155_111))
        );
        assert_eq!("Local".parse::<NetworkId>().ok(), Some(NetworkId(31_337)));
    }

    #[test]
    fn any_numeric_network_id_parses() {
        assert_eq!("1337".parse::<NetworkId>().ok(), Some(NetworkId(1337)));
        assert!("anvil".parse::<NetworkId>().is_err());
    }

    #[test]
    fn display_round_trips_through_parse() {
        for id in [NetworkId(1), NetworkId(1337)] {
            assert_eq!(id.to_string().parse::<NetworkId>().ok(), Some(id));
        }
        assert_eq!(NetworkId(1).to_string(), "mainnet");
        assert_eq!(NetworkId(1337).to_string(), "1337");
    }
}
