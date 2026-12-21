use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{OsRng, rand_core::RngCore};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    keystore::{KeySource, KeystoreError, StoredSlot},
    sealing::{DataKey, KEY_LEN, WrappingKey},
};
use crate::StoreError;

/// Persisted kind tag for [`PasswordKeySource`].
pub const PASSWORD_SLOT_KIND: &str = "argon2id-password";

const SALT_LEN: usize = 16;

const ARGON2_M_COST: u32 = 64 * 1024;
const ARGON2_T_COST: u32 = 3;
const ARGON2_P_COST: u32 = 1;

/// Key source that uses a password with Argon2id for key derivation.
pub struct PasswordKeySource {
    password: Zeroizing<Vec<u8>>,
}

#[derive(Serialize, Deserialize)]
struct Argon2idParams {
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
    salt: Vec<u8>,
}

impl PasswordKeySource {
    pub fn new(password: &[u8]) -> Result<Self, StoreError> {
        if password.is_empty() {
            return Err(KeystoreError::EmptyPassword.into());
        }
        Ok(Self {
            password: Zeroizing::new(password.to_vec()),
        })
    }
}

#[async_trait::async_trait]
impl KeySource for PasswordKeySource {
    fn kind(&self) -> &'static str {
        PASSWORD_SLOT_KIND
    }

    async fn wrap(&self, data_key: &DataKey) -> Result<StoredSlot, StoreError> {
        let mut salt = vec![0u8; SALT_LEN];
        OsRng.fill_bytes(&mut salt);

        let wrapped = WrappingKey::from_password(&self.password, &salt)?
            .wrap(PASSWORD_SLOT_KIND, data_key)?;

        let params = Argon2idParams {
            m_cost: ARGON2_M_COST,
            t_cost: ARGON2_T_COST,
            p_cost: ARGON2_P_COST,
            salt,
        };
        Ok(StoredSlot {
            kind: PASSWORD_SLOT_KIND.to_string(),
            params: postcard::to_stdvec(&params)?,
            wrapped,
        })
    }

    async fn unwrap(&self, slot: &StoredSlot) -> Result<DataKey, StoreError> {
        let params: Argon2idParams = postcard::from_bytes(&slot.params)?;
        if params.m_cost != ARGON2_M_COST
            || params.t_cost != ARGON2_T_COST
            || params.p_cost != ARGON2_P_COST
            || params.salt.len() != SALT_LEN
        {
            return Err(KeystoreError::UnsupportedParameters.into());
        }

        WrappingKey::from_password(&self.password, &params.salt)?
            .unwrap(PASSWORD_SLOT_KIND, &slot.wrapped)
            .map_err(|_| KeystoreError::InvalidPassword.into())
    }
}

impl WrappingKey {
    /// Stretches `password` with Argon2id at the costs this version writes.
    pub fn from_password(password: &[u8], salt: &[u8]) -> Result<Self, StoreError> {
        let params = Params::new(ARGON2_M_COST, ARGON2_T_COST, ARGON2_P_COST, Some(KEY_LEN))
            .map_err(|_| StoreError::KeyDerivation)?;
        let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);

        let mut key = Zeroizing::new([0u8; KEY_LEN]);
        argon2
            .hash_password_into(password, salt, key.as_mut())
            .map_err(|_| StoreError::KeyDerivation)?;
        Ok(Self(key))
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    const PASSWORD: &[u8] = b"correct horse battery staple";

    #[tokio::test]
    async fn unwrap_rejects_parameters_this_build_did_not_write() {
        let source = PasswordKeySource::new(PASSWORD).unwrap();
        let cases = [
            (ARGON2_M_COST + 1, ARGON2_T_COST, ARGON2_P_COST, SALT_LEN),
            (ARGON2_M_COST, ARGON2_T_COST + 1, ARGON2_P_COST, SALT_LEN),
            (ARGON2_M_COST, ARGON2_T_COST, ARGON2_P_COST + 1, SALT_LEN),
            (ARGON2_M_COST, ARGON2_T_COST, ARGON2_P_COST, SALT_LEN - 1),
        ];

        for (m_cost, t_cost, p_cost, salt_len) in cases {
            let slot = StoredSlot {
                kind: PASSWORD_SLOT_KIND.to_string(),
                params: postcard::to_stdvec(&Argon2idParams {
                    m_cost,
                    t_cost,
                    p_cost,
                    salt: vec![0; salt_len],
                })
                .unwrap(),
                wrapped: vec![0; 64],
            };

            let started = Instant::now();
            let err = source.unwrap(&slot).await.err().unwrap();
            assert!(
                matches!(
                    err,
                    StoreError::Keystore(KeystoreError::UnsupportedParameters)
                ),
                "{err:?}"
            );
            assert!(
                started.elapsed() < Duration::from_millis(500),
                "parameters were hashed before they were rejected"
            );
        }
    }
}
