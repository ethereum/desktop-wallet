use std::future::Future;

use alloy_primitives::Address;
use edw_network::NetworkEndpoint;

use super::{Mnemonic, MnemonicError};
use crate::vault::DerivedAddress;

const BATCH_SIZE: u32 = 10;
const MAX_INDEX: u32 = 1000;

/// Result of scanning a profile's standard EOAs for on-chain use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EoaScan {
    /// Addresses from index 0 through the last used index, inclusive.
    /// Empty when nothing was used.
    pub addresses: Vec<DerivedAddress>,
    pub last_used: Option<u32>,
    pub next_unused: u32,
}

impl Mnemonic {
    /// Derives standard EOAs for `profile_index` and checks them on `endpoint` in batches of
    /// 10, until a fully unused batch or [`MAX_INDEX`].
    pub async fn scan_standard_eoas(
        &self,
        profile_index: u32,
        endpoint: &dyn NetworkEndpoint,
    ) -> Result<EoaScan, MnemonicError> {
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
) -> Result<EoaScan, E>
where
    E: From<MnemonicError>,
    A: FnMut(u32) -> AFut,
    AFut: Future<Output = Result<Address, E>>,
    U: FnMut(Address) -> UFut,
    UFut: Future<Output = Result<bool, E>>,
{
    let mut scanned = Vec::new();
    let mut last_used = None;
    let mut start = 0;

    loop {
        if start >= MAX_INDEX {
            return Err(MnemonicError::ScanLimit(MAX_INDEX).into());
        }

        let mut batch_used = false;
        for address_index in start..start.saturating_add(BATCH_SIZE) {
            let address = address_at(address_index).await?;
            scanned.push(DerivedAddress::new(address, address_index));
            if is_used(address).await? {
                last_used = Some(address_index);
                batch_used = true;
            }
        }

        if !batch_used {
            break;
        }
        start = start.saturating_add(BATCH_SIZE);
    }

    let addresses = match last_used {
        Some(last) => scanned
            .into_iter()
            .take((last as usize).saturating_add(1))
            .collect(),
        None => Vec::new(),
    };
    let next_unused = last_used.map_or(0, |index| index.saturating_add(1));

    Ok(EoaScan {
        addresses,
        last_used,
        next_unused,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::{
        collections::HashSet,
        sync::{
            Arc,
            atomic::{AtomicU32, Ordering},
        },
    };

    use alloy_primitives::{Bytes, U64, U256, address};
    use alloy_transport::mock::Asserter;
    use edw_network::test_support::mocked_provider;

    use super::*;

    const FIXTURE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    fn fixture() -> Mnemonic {
        Mnemonic::parse(FIXTURE).unwrap()
    }

    async fn scan_used(used: &[u32]) -> (EoaScan, u32) {
        let mnemonic = fixture();
        let used: HashSet<Address> = used
            .iter()
            .map(|index| mnemonic.standard_address(*index, None).unwrap())
            .collect();
        let used = Arc::new(used);
        let inspected = Arc::new(AtomicU32::new(0));
        let scan = scan_with::<MnemonicError, _, _, _, _>(
            |address_index| {
                let address = mnemonic.standard_address(address_index, None);
                async move { address }
            },
            {
                let used = Arc::clone(&used);
                let inspected = Arc::clone(&inspected);
                move |address| {
                    let used = Arc::clone(&used);
                    let inspected = Arc::clone(&inspected);
                    async move {
                        inspected.fetch_add(1, Ordering::SeqCst);
                        Ok(used.contains(&address))
                    }
                }
            },
        )
        .await
        .unwrap();
        (scan, inspected.load(Ordering::SeqCst))
    }

    #[tokio::test]
    async fn unused_first_batch_yields_empty_addresses() {
        let (scan, inspected) = scan_used(&[]).await;
        assert_eq!(inspected, 10);
        assert!(scan.addresses.is_empty());
        assert_eq!(scan.last_used, None);
        assert_eq!(scan.next_unused, 0);
    }

    #[tokio::test]
    async fn used_at_zero_and_fifteen_scans_three_batches() {
        let (scan, inspected) = scan_used(&[0, 15]).await;
        assert_eq!(inspected, 30);
        assert_eq!(scan.last_used, Some(15));
        assert_eq!(scan.next_unused, 16);
        assert_eq!(scan.addresses.len(), 16);
        assert_eq!(scan.addresses[0].index(), 0);
        assert_eq!(scan.addresses[15].index(), 15);
    }

    #[tokio::test]
    async fn a_phrase_scan_reads_the_standard_addresses() {
        let mock = Asserter::new();
        for index in 0..20 {
            if index == 1 {
                mock.push_success(&U64::from(1));
            } else {
                mock.push_success(&U64::ZERO);
                mock.push_success(&Bytes::new());
                mock.push_success(&U256::ZERO);
            }
        }

        let scan = fixture()
            .scan_standard_eoas(0, mocked_provider(&mock).as_ref())
            .await
            .unwrap();

        // `cast wallet address --mnemonic <FIXTURE> --mnemonic-index <index>`
        assert_eq!(
            scan.addresses,
            [
                DerivedAddress::new(address!("0x9858EfFD232B4033E47d90003D41EC34EcaEda94"), 0),
                DerivedAddress::new(address!("0x6Fac4D18c912343BF86fa7049364Dd4E424Ab9C0"), 1),
            ]
        );
    }
}
