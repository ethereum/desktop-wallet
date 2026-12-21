use alloy_primitives::Address;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AssetId {
    Native { chain_id: u64 },
    Erc20 { chain_id: u64, address: Address },
}
