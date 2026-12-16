use std::{error::Error as _, io, num::NonZeroU64, sync::Arc, time::Duration};

use alloy_consensus::TxEnvelope;
use alloy_primitives::{Address, Bytes, TxHash, U256};
use alloy_provider::{DynProvider, Provider, ProviderBuilder};
use alloy_rpc_types_eth::{
    Filter, Log, TransactionReceipt, TransactionRequest, state::StateOverride,
};
use alloy_transport::TransportError;
use async_trait::async_trait;
use reqwest::Url;
use tokio::sync::Mutex;

use super::{
    DEFAULT_EVENT_BLOCK_RANGE,
    endpoint::{FeeEstimate, NetworkEndpoint, NetworkEndpointError},
    http::outbound_http,
};

#[derive(Debug, Clone)]
pub struct SimpleNetworkEndpoint {
    provider: DynProvider,
    event_block_range: NonZeroU64,
    pace: Arc<Pace>,
}

#[derive(Debug)]
struct Pace {
    interval: Duration,
    next: Mutex<tokio::time::Instant>,
}

struct PaceGuard<'a> {
    slot: Option<tokio::sync::MutexGuard<'a, tokio::time::Instant>>,
    interval: Duration,
}

impl Drop for PaceGuard<'_> {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.as_mut() {
            **slot = tokio::time::Instant::now() + self.interval;
        }
    }
}

impl Pace {
    fn new(interval: Duration) -> Self {
        Self {
            interval,
            next: Mutex::new(tokio::time::Instant::now()),
        }
    }

    async fn enter(&self) -> PaceGuard<'_> {
        if self.interval.is_zero() {
            return PaceGuard {
                slot: None,
                interval: Duration::ZERO,
            };
        }
        let slot = self.next.lock().await;
        let now = tokio::time::Instant::now();
        if *slot > now {
            tokio::time::sleep_until(*slot).await;
        }
        PaceGuard {
            slot: Some(slot),
            interval: self.interval,
        }
    }
}

#[async_trait]
impl NetworkEndpoint for SimpleNetworkEndpoint {
    fn event_block_range(&self) -> NonZeroU64 {
        self.event_block_range
    }

    async fn network_id(&self) -> Result<u64, NetworkEndpointError> {
        let _pace = self.pace.enter().await;
        self.provider.get_chain_id().await.map_err(read_error)
    }

    async fn block_height(&self) -> Result<u64, NetworkEndpointError> {
        let _pace = self.pace.enter().await;
        self.provider.get_block_number().await.map_err(read_error)
    }

    async fn balance(&self, address: Address) -> Result<U256, NetworkEndpointError> {
        let _pace = self.pace.enter().await;
        self.provider.get_balance(address).await.map_err(read_error)
    }

    async fn code_at(&self, address: Address) -> Result<Bytes, NetworkEndpointError> {
        let _pace = self.pace.enter().await;
        self.provider.get_code_at(address).await.map_err(read_error)
    }

    async fn transaction_count(&self, address: Address) -> Result<u64, NetworkEndpointError> {
        let _pace = self.pace.enter().await;
        self.provider
            .get_transaction_count(address)
            .await
            .map_err(read_error)
    }

    async fn logs(&self, filter: &Filter) -> Result<Vec<Log>, NetworkEndpointError> {
        let _pace = self.pace.enter().await;
        self.provider.get_logs(filter).await.map_err(read_error)
    }

    async fn call(&self, tx: TransactionRequest) -> Result<Bytes, NetworkEndpointError> {
        let _pace = self.pace.enter().await;
        Ok(self.provider.call(tx).await?)
    }

    async fn estimate_gas_with_overrides(
        &self,
        tx: TransactionRequest,
        overrides: &StateOverride,
    ) -> Result<u64, NetworkEndpointError> {
        let _pace = self.pace.enter().await;
        let estimate = self.provider.estimate_gas(tx);
        if overrides.is_empty() {
            return Ok(estimate.await?);
        }
        Ok(estimate.overrides(overrides.clone()).await?)
    }

    async fn estimate_fees(&self) -> Result<FeeEstimate, NetworkEndpointError> {
        let _pace = self.pace.enter().await;
        let fees = self.provider.estimate_eip1559_fees().await?;
        Ok(FeeEstimate {
            max_fee_per_gas: fees.max_fee_per_gas,
            max_priority_fee_per_gas: fees.max_priority_fee_per_gas,
        })
    }

    async fn send_transaction(&self, tx: TxEnvelope) -> Result<TxHash, NetworkEndpointError> {
        let _pace = self.pace.enter().await;
        let pending = self.provider.send_tx_envelope(tx).await?;
        Ok(*pending.tx_hash())
    }

    async fn receipt(
        &self,
        tx: TxHash,
    ) -> Result<Option<TransactionReceipt>, NetworkEndpointError> {
        let _pace = self.pace.enter().await;
        Ok(self.provider.get_transaction_receipt(tx).await?)
    }

    fn provider(&self) -> Option<DynProvider> {
        Some(self.provider.clone())
    }
}

impl SimpleNetworkEndpoint {
    #[must_use]
    pub fn new(provider: DynProvider) -> Self {
        Self::with_limits(provider, DEFAULT_EVENT_BLOCK_RANGE, Duration::ZERO)
    }

    /// `event_block_range` is how many blocks one log request may cover. `call_interval` is the
    /// pause after one request before the next. Zero waits nothing.
    #[must_use]
    pub fn with_limits(
        provider: DynProvider,
        event_block_range: NonZeroU64,
        call_interval: Duration,
    ) -> Self {
        Self {
            provider,
            event_block_range,
            pace: Arc::new(Pace::new(call_interval)),
        }
    }

    /// Connects with the shared [`outbound_http`] client.
    ///
    /// # Errors
    /// Returns an error if the HTTP client cannot be built.
    pub fn new_http(
        url: Url,
        event_block_range: NonZeroU64,
        call_interval: Duration,
    ) -> Result<Self, NetworkEndpointError> {
        let client = outbound_http()
            .build()
            .map_err(|error| NetworkEndpointError::Backend(Box::new(error)))?;
        Ok(Self::with_limits(
            ProviderBuilder::new().connect_reqwest(client, url).erased(),
            event_block_range,
            call_interval,
        ))
    }
}

impl From<DynProvider> for SimpleNetworkEndpoint {
    fn from(provider: DynProvider) -> Self {
        Self::new(provider)
    }
}

impl From<TransportError> for NetworkEndpointError {
    fn from(error: TransportError) -> Self {
        Self::Backend(Box::new(error))
    }
}

fn read_error(error: TransportError) -> NetworkEndpointError {
    let TransportError::Transport(kind) = &error else {
        return error.into();
    };
    // A JSON-RPC error is a definitive response, even if it sounds like a transport failure.
    // Classify only the HTTP status Alloy still exposes, not text or Retry-After alone.
    let rate_limited = kind
        .as_http_error()
        .is_some_and(|error| error.status == 429);
    let transient_request = kind
        .as_custom()
        .and_then(|error| error.downcast_ref::<reqwest::Error>())
        .is_some_and(transient_http_error);
    if rate_limited || transient_request {
        NetworkEndpointError::TransientRead(Box::new(error))
    } else {
        error.into()
    }
}

fn transient_http_error(error: &reqwest::Error) -> bool {
    if error.is_timeout() {
        return true;
    }
    if !error.is_connect() {
        return false;
    }
    // Reqwest also describes TLS and DNS failures as connect errors.
    // Only classify a connection failure with a known transient socket cause.
    let mut cause = error.source();
    while let Some(error) = cause {
        if let Some(io_error) = error.downcast_ref::<io::Error>()
            && matches!(
                io_error.kind(),
                io::ErrorKind::ConnectionRefused
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::HostUnreachable
                    | io::ErrorKind::NetworkUnreachable
            )
        {
            return true;
        }
        cause = error.source();
    }
    false
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use alloy_transport::{TransportErrorKind, mock::Asserter};
    use tokio::net::{TcpListener, TcpSocket};

    use super::*;
    use crate::test_support::mocked_provider;

    #[test]
    fn rate_limit_classification_uses_the_http_status() {
        let retry_after = Some(Duration::from_secs(4));
        let limited =
            TransportErrorKind::http_error_with_retry_after(429, String::new(), retry_after);
        let original = limited.to_string();
        let error = read_error(limited);
        assert!(error.is_retryable());
        assert_eq!(error.to_string(), original);

        let denied =
            TransportErrorKind::http_error_with_retry_after(401, String::new(), retry_after);
        assert!(!read_error(denied).is_retryable());

        let rate_limit = TransportErrorKind::http_error(429, String::new());
        assert!(read_error(rate_limit).is_retryable());
        let unknown = TransportErrorKind::custom_str("429 Too Many Requests");
        assert!(!read_error(unknown).is_retryable());

        // The generic conversion still used by submissions does not mark an error retryable.
        let rate_limit = TransportErrorKind::http_error(429, String::new());
        assert!(!NetworkEndpointError::from(rate_limit).is_retryable());
    }

    #[tokio::test]
    async fn a_json_rpc_error_is_not_a_transient_read_failure() {
        let asserter = Asserter::new();
        asserter.push_failure_msg("429 Too Many Requests");
        let error = mocked_provider(&asserter).network_id().await.unwrap_err();
        assert!(!error.is_retryable());
        assert!(asserter.read_q().is_empty());
    }

    #[tokio::test]
    async fn a_refused_tcp_connection_is_a_transient_read_failure() {
        let socket = TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        // Keep the port bound but do not listen, so no server can take the port.
        let endpoint = http_endpoint(socket.local_addr().unwrap(), Duration::from_secs(2));
        let error = endpoint.network_id().await.unwrap_err();
        assert!(error.is_retryable(), "{error:?}");
    }

    #[tokio::test]
    async fn a_request_timeout_is_a_transient_read_failure() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = http_endpoint(listener.local_addr().unwrap(), Duration::from_millis(150));
        let server = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            // Accept the HTTP connection without answering the request.
            std::future::pending::<()>().await;
        });
        let error = endpoint.network_id().await.unwrap_err();
        server.abort();
        assert!(error.is_retryable(), "{error:?}");
    }

    fn http_endpoint(address: SocketAddr, timeout: Duration) -> SimpleNetworkEndpoint {
        let url = Url::parse(&format!("http://{address}")).unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(timeout)
            .build()
            .unwrap();
        SimpleNetworkEndpoint::new(ProviderBuilder::new().connect_reqwest(client, url).erased())
    }
}
