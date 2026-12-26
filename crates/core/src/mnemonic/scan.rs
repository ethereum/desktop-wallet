use std::future::Future;

use alloy_primitives::Address;
use edw_network::NetworkEndpoint;

use super::{Mnemonic, MnemonicError};
use crate::derived_address::DerivedAddress;

/// How many standard addresses a search covers before it gives up.
pub const MAX_INDEX: u32 = 1000;

/// How many unused addresses in a row end a scan.
const GAP_LIMIT: usize = 20;

impl Mnemonic {
    /// Derives standard EOAs for `profile_index` until [`GAP_LIMIT`] in a row are unused.
    ///
    /// Returns the addresses from index 0 through the last used index, inclusive.
    pub async fn scan_standard_eoas(
        &self,
        profile_index: u32,
        endpoint: &dyn NetworkEndpoint,
    ) -> Result<Vec<DerivedAddress>, MnemonicError> {
        scan_with(
            |address_index| async move { self.standard_address(address_index, profile_index) },
            |address| async move { Ok(endpoint.has_activity(address).await?) },
        )
        .await
    }
}

/// [`Mnemonic::scan_standard_eoas`] over the addresses `address_at` returns.
pub(crate) async fn scan_with<E, A, AFut, U, UFut>(
    mut address_at: A,
    mut is_used: U,
) -> Result<Vec<DerivedAddress>, E>
where
    E: From<MnemonicError>,
    A: FnMut(u32) -> AFut,
    AFut: Future<Output = Result<DerivedAddress, E>>,
    U: FnMut(Address) -> UFut,
    UFut: Future<Output = Result<bool, E>>,
{
    let mut scanned = Vec::new();
    let mut len_through_last_used = 0;

    for address_index in 0..MAX_INDEX {
        let address = address_at(address_index).await?;
        scanned.push(address);
        if is_used(address.address()).await? {
            len_through_last_used = scanned.len();
        }
        if scanned.len() - len_through_last_used >= GAP_LIMIT {
            scanned.truncate(len_through_last_used);
            return Ok(scanned);
        }
    }

    Err(MnemonicError::ScanLimit(MAX_INDEX).into())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::future::ready;

    use alloy_primitives::{Bytes, U64, U256, address};
    use alloy_transport::mock::Asserter;
    use edw_network::test_support::mocked_provider;

    use super::*;

    const FIXTURE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    fn fixture() -> Mnemonic {
        Mnemonic::parse(FIXTURE).unwrap()
    }

    /// Scans fake addresses with those at `used` in use.
    async fn scan_used(used: &[u8]) -> Vec<DerivedAddress> {
        scan_with::<MnemonicError, _, _, _, _>(
            |index| {
                let address = Address::with_last_byte(index as u8);
                ready(Ok(DerivedAddress::new(address, index)))
            },
            |address| ready(Ok(used.contains(&address[19]))),
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn unused_profile_yields_no_addresses() {
        assert!(scan_used(&[]).await.is_empty());
    }

    #[tokio::test]
    async fn gap_counts_from_the_last_used_address() {
        assert_eq!(scan_used(&[5, 25]).await.len(), 26);
        assert_eq!(scan_used(&[5, 26]).await.len(), 6);
    }

    #[tokio::test]
    async fn scan_without_a_gap_errors() {
        let result = scan_with::<MnemonicError, _, _, _, _>(
            |index| ready(Ok(DerivedAddress::new(Address::ZERO, index))),
            |_| ready(Ok(true)),
        )
        .await;

        assert!(matches!(result, Err(MnemonicError::ScanLimit(MAX_INDEX))));
    }

    #[tokio::test]
    async fn a_phrase_scan_reads_the_standard_addresses() {
        let mock = Asserter::new();
        for index in 0..22 {
            if index == 1 {
                mock.push_success(&U64::from(1));
            } else {
                mock.push_success(&U64::ZERO);
                mock.push_success(&Bytes::new());
                mock.push_success(&U256::ZERO);
            }
        }

        let addresses = fixture()
            .scan_standard_eoas(0, mocked_provider(&mock).as_ref())
            .await
            .unwrap();

        // `cast wallet address --mnemonic <FIXTURE> --mnemonic-index <index>`
        assert_eq!(
            addresses,
            [
                DerivedAddress::new(address!("0x9858EfFD232B4033E47d90003D41EC34EcaEda94"), 0),
                DerivedAddress::new(address!("0x6Fac4D18c912343BF86fa7049364Dd4E424Ab9C0"), 1),
            ]
        );
    }
}
