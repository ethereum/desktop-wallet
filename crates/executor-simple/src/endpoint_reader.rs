use std::sync::Arc;

use alloy_network::TransactionBuilder;
use alloy_primitives::{Address, Bytes};
use alloy_rpc_types_eth::TransactionRequest;
use edw_network::{NetworkEndpoint, NetworkEndpointError};
use kohaku_userop_kit::provider::{ChainReader, ReaderError, ReaderResult};

/// Lets a `Simple7702Account` read the chain through a [`NetworkEndpoint`].
pub struct EndpointReader(pub Arc<dyn NetworkEndpoint>);

#[async_trait::async_trait]
impl ChainReader for EndpointReader {
    async fn get_code_at(&self, address: Address) -> ReaderResult<Bytes> {
        self.0.code_at(address).await.map_err(reader_error)
    }

    async fn get_transaction_count(&self, address: Address) -> ReaderResult<u64> {
        self.0
            .transaction_count(address)
            .await
            .map_err(reader_error)
    }

    async fn call(&self, to: Address, data: &[u8]) -> ReaderResult<Bytes> {
        let tx = TransactionRequest::default()
            .to(to)
            .with_input(data.to_vec());
        self.0.call(tx).await.map_err(reader_error)
    }
}

fn reader_error(error: NetworkEndpointError) -> ReaderError {
    ReaderError(Box::new(error))
}
