use std::{
    convert::Infallible,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use rand::{CryptoRng, TryCryptoRng, TryRng, rngs::StdRng};

use crate::{
    database::Database, executor::Executor, network::endpoint::NetworkEndpoint, signer::Signer,
    vault::Vault,
};

pub type FactoryCreateFn<T> =
    fn(BuildContext) -> Pin<Box<dyn Future<Output = Result<Box<T>, FactoryError>> + Send>>;

pub struct Factory<T: ?Sized> {
    pub tag: &'static str,
    pub create: FactoryCreateFn<T>,
}

#[derive(Clone)]
pub struct BuildContext {
    pub provider: Arc<dyn NetworkEndpoint>,
    pub db: Arc<dyn Database>,
    pub rng: SharedRng,
}

/// A cryptographic random source for everything built from one [`BuildContext`], so
/// implementations draw from it instead of creating their own. Clones share one generator.
#[derive(Clone)]
pub struct SharedRng(Arc<Mutex<dyn CryptoRng + Send>>);

#[derive(Debug, thiserror::Error)]
pub enum FactoryError {
    #[error("Factory `{0}` not found")]
    NotFound(String),
    #[error(transparent)]
    Other(Box<dyn std::error::Error + Send + Sync>),
}

impl<T: ?Sized> Factory<T> {
    pub const fn new(tag: &'static str, create: FactoryCreateFn<T>) -> Self {
        Self { tag, create }
    }

    pub async fn build(tag: &str, build_ctx: BuildContext) -> Result<Box<T>, FactoryError>
    where
        Self: inventory::Collect,
    {
        for factory in inventory::iter::<Self> {
            if factory.tag == tag {
                return (factory.create)(build_ctx).await;
            }
        }

        Err(FactoryError::NotFound(tag.to_string()))
    }
}

impl BuildContext {
    pub fn new(provider: Arc<dyn NetworkEndpoint>, db: Arc<dyn Database>) -> Self {
        Self {
            provider,
            db,
            rng: SharedRng::default(),
        }
    }

    /// Replaces the random source, for example with a seeded generator in tests.
    #[must_use]
    pub fn with_rng(mut self, rng: SharedRng) -> Self {
        self.rng = rng;
        self
    }
}

impl SharedRng {
    pub fn new(rng: impl CryptoRng + Send + 'static) -> Self {
        Self(Arc::new(Mutex::new(rng)))
    }

    /// A panic while drawing leaves the generator usable, so a poisoned lock is recovered.
    fn generator(&self) -> MutexGuard<'_, dyn CryptoRng + Send + 'static> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for SharedRng {
    /// A [`StdRng`] seeded from the operating system.
    fn default() -> Self {
        Self::new(rand::make_rng::<StdRng>())
    }
}

impl TryRng for SharedRng {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        self.generator().try_next_u32()
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        self.generator().try_next_u64()
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Infallible> {
        self.generator().try_fill_bytes(dst)
    }
}

impl TryCryptoRng for SharedRng {}

inventory::collect!(Factory<dyn Executor>);
inventory::collect!(Factory<dyn Signer>);
inventory::collect!(Factory<dyn Vault>);

#[cfg(test)]
mod tests {
    use rand::{Rng, SeedableRng};

    use super::*;

    #[test]
    fn clones_draw_from_one_generator() {
        let mut first = SharedRng::new(StdRng::seed_from_u64(7));
        let mut second = first.clone();
        let mut expected = StdRng::seed_from_u64(7);

        assert_eq!(first.next_u64(), expected.next_u64());
        assert_eq!(second.next_u64(), expected.next_u64());
        assert_eq!(first.next_u64(), expected.next_u64());
    }
}
