use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use alloy_eips::eip1559::Eip1559Estimation;
use alloy_primitives::B256;
use alloy_provider::{ProviderBuilder, RootProvider};
use alloy_rpc_types_eth::state::StateOverride;
use alloy_transport::{TransportError, TransportErrorKind, TransportResult};
use kohaku_userop_kit::{
    SignableUserOperation, SignedUserOperation, UserOperationGasLimits, UserOperationReceipt,
    bundler::{Bundler, PendingUserOperation, Pimlico},
};
pub use reqwest::Url;

use crate::network::http::outbound_http;

const BUNDLER_TIMEOUT: Duration = Duration::from_mins(3);

/// Bundlers tried in order. A receipt stays on the one that accepted the send.
#[derive(Clone)]
pub struct BundlerList {
    endpoints: Vec<Endpoint>,
    accepted: Arc<Mutex<Option<usize>>>,
}

#[derive(Clone)]
struct Endpoint {
    url: String,
    bundler: Pimlico,
}

#[derive(Debug, thiserror::Error)]
pub enum BundlerListError {
    #[error("no bundler URL")]
    Empty,
    #[error("invalid bundler url `{url}`: {message}")]
    Url { url: String, message: String },
    #[error("bundler http client: {0}")]
    Client(String),
}

impl BundlerList {
    /// One Pimlico client per URL, sharing the outbound HTTP client.
    ///
    /// # Errors
    /// Returns an error when `urls` is empty or the HTTP client cannot be built.
    pub fn from_urls(urls: &[Url]) -> Result<Self, BundlerListError> {
        if urls.is_empty() {
            return Err(BundlerListError::Empty);
        }
        let client = outbound_http()
            .timeout(BUNDLER_TIMEOUT)
            .build()
            .map_err(|error| BundlerListError::Client(error.to_string()))?;
        let endpoints = urls
            .iter()
            .map(|url| Endpoint {
                url: url.to_string(),
                bundler: Pimlico::new(
                    ProviderBuilder::default().connect_reqwest(client.clone(), url.clone()),
                ),
            })
            .collect();
        Ok(Self {
            endpoints,
            accepted: Arc::new(Mutex::new(None)),
        })
    }

    /// The URL that will be tried first.
    #[must_use]
    pub fn first_url(&self) -> Option<&str> {
        self.endpoints.first().map(|endpoint| endpoint.url.as_str())
    }

    /// The URL that accepted `eth_sendUserOperation`, once one has.
    #[must_use]
    pub fn accepted_url(&self) -> Option<String> {
        let index = self.accepted_index().ok().flatten()?;
        self.endpoints
            .get(index)
            .map(|endpoint| endpoint.url.clone())
    }

    fn accepted_index(&self) -> TransportResult<Option<usize>> {
        let guard = self.accepted.lock().map_err(|error| {
            TransportErrorKind::custom_str(&format!("bundler list lock poisoned: {error}"))
        })?;
        Ok(*guard)
    }

    fn record(&self, index: usize) -> TransportResult<()> {
        let mut guard = self.accepted.lock().map_err(|error| {
            TransportErrorKind::custom_str(&format!("bundler list lock poisoned: {error}"))
        })?;
        *guard = Some(index);
        Ok(())
    }
}

#[async_trait::async_trait]
impl Bundler for BundlerList {
    fn root(&self) -> &RootProvider {
        let index = self.accepted_index().ok().flatten().unwrap_or(0);
        self.endpoints[index].bundler.root()
    }

    async fn gas_price(&self) -> TransportResult<Eip1559Estimation> {
        let mut failures = Vec::new();
        for endpoint in &self.endpoints {
            match endpoint.bundler.gas_price().await {
                Ok(fees) => return Ok(fees),
                Err(error) => failures.push(format!("{}: {error}", endpoint.url)),
            }
        }
        Err(failed(&failures))
    }

    async fn estimate_gas(
        &self,
        op: &SignableUserOperation,
        state_override: Option<&StateOverride>,
    ) -> TransportResult<UserOperationGasLimits> {
        let mut failures = Vec::new();
        for endpoint in &self.endpoints {
            match endpoint.bundler.estimate_gas(op, state_override).await {
                Ok(estimate) => return Ok(estimate),
                Err(error) => failures.push(format!("{}: {error}", endpoint.url)),
            }
        }
        Err(failed(&failures))
    }

    async fn send_user_operation(
        &self,
        op: &SignedUserOperation,
    ) -> TransportResult<PendingUserOperation> {
        let mut failures = Vec::new();
        for (index, endpoint) in self.endpoints.iter().enumerate() {
            match endpoint.bundler.send_user_operation(op).await {
                Ok(pending_user_operation) => {
                    self.record(index)?;
                    return Ok(pending_user_operation);
                }
                Err(error) if already_known(&error) => {
                    self.record(index)?;
                    return Ok(PendingUserOperation::new(
                        endpoint.bundler.root().clone(),
                        op.hash(),
                    ));
                }
                Err(error) => failures.push(format!("{}: {error}", endpoint.url)),
            }
        }
        Err(failed(&failures))
    }

    async fn receipt(&self, hash: B256) -> TransportResult<Option<UserOperationReceipt>> {
        let Some(index) = self.accepted_index()? else {
            return Ok(None);
        };
        let Some(endpoint) = self.endpoints.get(index) else {
            return Err(TransportErrorKind::custom_str(
                "accepted bundler is no longer in the list",
            ));
        };
        endpoint.bundler.receipt(hash).await
    }
}

fn already_known(error: &TransportError) -> bool {
    error
        .to_string()
        .to_ascii_lowercase()
        .contains("already known")
}

fn failed(failures: &[String]) -> TransportError {
    if failures.is_empty() {
        return TransportErrorKind::custom_str("no bundler configured");
    }
    TransportErrorKind::custom_str(&format!("every bundler failed: {}", failures.join("; ")))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::{Arc, Mutex};

    use alloy_primitives::{Address, B256};
    use alloy_provider::ProviderBuilder;
    use alloy_transport::mock::Asserter;
    use kohaku_userop_kit::{
        SignableUserOperation, SignedUserOperation, UserOperation, UserOperationGasLimits,
        bundler::{Bundler, Pimlico},
    };

    use super::{BundlerList, Endpoint};

    fn endpoint(url: &str, asserter: &Asserter) -> Endpoint {
        Endpoint {
            url: url.to_string(),
            bundler: Pimlico::new(
                ProviderBuilder::default().connect_mocked_client(asserter.clone()),
            ),
        }
    }

    fn list(endpoints: Vec<Endpoint>) -> BundlerList {
        BundlerList {
            endpoints,
            accepted: Arc::new(Mutex::new(None)),
        }
    }

    #[tokio::test]
    async fn the_second_bundler_is_used_when_the_first_fails() {
        let a_asserter = Asserter::new();
        let b_asserter = Asserter::new();
        a_asserter.push_failure_msg("down");
        b_asserter.push_success(&UserOperationGasLimits {
            pre_verification_gas: 1,
            verification_gas_limit: 1,
            call_gas_limit: 1,
            paymaster_verification_gas_limit: None,
            paymaster_post_op_gas_limit: None,
        });
        let bundlers = list(vec![endpoint("a", &a_asserter), endpoint("b", &b_asserter)]);
        bundlers
            .estimate_gas(
                &SignableUserOperation::new(UserOperation::default(), Address::ZERO, 1),
                None,
            )
            .await
            .unwrap();
        assert!(
            a_asserter.read_q().is_empty(),
            "the first bundler must be asked"
        );
        assert!(
            b_asserter.read_q().is_empty(),
            "the second bundler must be asked"
        );

        let a_asserter = Asserter::new();
        let b_asserter = Asserter::new();
        a_asserter.push_failure_msg("refused");
        b_asserter.push_success(&B256::ZERO);
        let bundlers = list(vec![endpoint("a", &a_asserter), endpoint("b", &b_asserter)]);
        bundlers
            .send_user_operation(&SignedUserOperation::new_unchecked(
                UserOperation::default(),
                Address::ZERO,
                1,
            ))
            .await
            .unwrap();
        assert_eq!(bundlers.accepted_url().as_deref(), Some("b"));
    }

    #[tokio::test]
    async fn every_bundler_failing_returns_the_error() {
        let a_asserter = Asserter::new();
        let b_asserter = Asserter::new();
        a_asserter.push_failure_msg("down");
        b_asserter.push_failure_msg("also down");
        let bundlers = list(vec![endpoint("a", &a_asserter), endpoint("b", &b_asserter)]);
        let error = bundlers
            .send_user_operation(&SignedUserOperation::new_unchecked(
                UserOperation::default(),
                Address::ZERO,
                1,
            ))
            .await
            .unwrap_err();
        let message = error.to_string();
        assert!(message.contains("every bundler failed"), "{message}");
        assert!(message.contains("also down"), "{message}");
    }

    #[tokio::test]
    async fn a_receipt_is_polled_only_on_the_bundler_that_accepted_the_send() {
        let a_asserter = Asserter::new();
        let b_asserter = Asserter::new();
        a_asserter.push_failure_msg("refused");
        b_asserter.push_success(&B256::ZERO);
        b_asserter.push_success(&());
        let bundlers = list(vec![endpoint("a", &a_asserter), endpoint("b", &b_asserter)]);
        let pending_user_operation = bundlers
            .send_user_operation(&SignedUserOperation::new_unchecked(
                UserOperation::default(),
                Address::ZERO,
                1,
            ))
            .await
            .unwrap();
        bundlers
            .receipt(pending_user_operation.hash())
            .await
            .unwrap();
        assert!(
            b_asserter.read_q().is_empty(),
            "the accepting bundler must be asked for the receipt"
        );
    }

    #[tokio::test]
    async fn already_known_is_accepted_without_trying_the_next_bundler() {
        let a_asserter = Asserter::new();
        let b_asserter = Asserter::new();
        a_asserter.push_failure_msg("already known");
        a_asserter.push_success(&());
        b_asserter.push_success(&B256::ZERO);
        let bundlers = list(vec![endpoint("a", &a_asserter), endpoint("b", &b_asserter)]);
        let op = SignedUserOperation::new_unchecked(UserOperation::default(), Address::ZERO, 1);
        let pending_user_operation = bundlers.send_user_operation(&op).await.unwrap();
        assert_eq!(pending_user_operation.hash(), op.hash());
        bundlers
            .receipt(pending_user_operation.hash())
            .await
            .unwrap();
        assert!(
            a_asserter.read_q().is_empty(),
            "the bundler that reported already known must be asked for the receipt"
        );
        assert_eq!(
            b_asserter.read_q().len(),
            1,
            "an already-known send must not try the next bundler"
        );
    }
}
