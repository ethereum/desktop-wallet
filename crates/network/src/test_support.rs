use std::sync::Arc;

use alloy_provider::{Provider, ProviderBuilder};
use alloy_transport::mock::Asserter;

use crate::{NetworkEndpoint, SimpleNetworkEndpoint};

/// An endpoint that answers from `asserter`'s FIFO queue instead of a chain.
#[must_use]
pub fn mocked_provider(asserter: &Asserter) -> Arc<dyn NetworkEndpoint> {
    Arc::new(SimpleNetworkEndpoint::new(
        ProviderBuilder::new()
            .connect_mocked_client(asserter.clone())
            .erased(),
    ))
}
