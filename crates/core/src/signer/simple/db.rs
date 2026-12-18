use alloy_signer::k256::ecdsa::SigningKey;
use zeroize::Zeroizing;

use crate::database::{Database, DatabaseError};

#[async_trait::async_trait]
pub trait SimpleSignerDb: Database {
    async fn put_signing_key(
        &self,
        signing_key: &SigningKey,
    ) -> Result<(), SimpleSignerDatabaseError> {
        let bytes = Zeroizing::new(signing_key.to_bytes().to_vec());
        self.put(b"pk", &bytes).await?;
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SimpleSignerDatabaseError {
    #[error(transparent)]
    Database(#[from] DatabaseError),
}

impl<D: Database + ?Sized> SimpleSignerDb for D {}
