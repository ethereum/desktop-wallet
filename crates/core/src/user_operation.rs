use alloy_primitives::Address;
use edw_signer::{EcdsaSigner, SignerError};
use edw_signer_ledger::LEDGER_7702_DELEGATE;
use kohaku_userop_kit::{
    Eip7702Auth, SignableUserOperation, SignedUserOperation,
    smart_account::SIMPLE_7702_ACCOUNT_IMPLEMENTATION_V08,
};

/// The `Simple7702Account` deployment a signer delegates to unless it is limited to another.
pub const SIMPLE_7702_DELEGATE: Address = SIMPLE_7702_ACCOUNT_IMPLEMENTATION_V08;

/// The implementation for an account whose signer can authorize `delegate`, keeping a `current`
/// delegation to either `Simple7702Account` deployment.
#[must_use]
pub fn implementation(current: Option<Address>, delegate: Address) -> Address {
    match current {
        Some(current) if is_simple_7702(current) => current,
        _ => delegate,
    }
}

fn is_simple_7702(delegate: Address) -> bool {
    delegate == SIMPLE_7702_ACCOUNT_IMPLEMENTATION_V08 || delegate == LEDGER_7702_DELEGATE
}

/// Signs `operation`'s unsigned 7702 authorization, then the operation as EIP-712 typed data.
///
/// # Errors
/// Returns the signer's error, [`SignerError::Rejected`] when it is declined on the signer.
pub async fn sign(
    operation: &SignableUserOperation,
    signer: &dyn EcdsaSigner,
) -> Result<SignedUserOperation, SignerError> {
    let mut operation = operation.clone();
    if let Eip7702Auth::Unsigned(authorization) = &operation.user_op.authorization {
        let authorization = authorization.clone();
        let authorization_signature = signer.sign_authorization(&authorization).await?;
        operation.user_op.authorization =
            Eip7702Auth::Signed(authorization.into_signed(authorization_signature));
    }
    let signature = signer.sign_typed_data(&operation.typed_data()).await?;
    operation
        .into_signed(signer.address(), signature)
        .map_err(|error| SignerError::Other(Box::new(error)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use alloy_eips::eip7702::Authorization;
    use alloy_primitives::U256;
    use alloy_signer::k256::ecdsa::SigningKey;
    use edw_signer_private_key::PrivateKeySigner;
    use kohaku_userop_kit::{ENTRY_POINT_08, UserOperation};

    use super::*;

    const CHAIN_ID: u64 = 11_155_111;

    fn signer() -> PrivateKeySigner {
        PrivateKeySigner::from_signing_key(SigningKey::from_slice(&[7; 32]).unwrap())
    }

    fn operation(sender: Address) -> SignableUserOperation {
        let user_op = UserOperation {
            sender,
            authorization: Eip7702Auth::Unsigned(Authorization {
                chain_id: U256::from(CHAIN_ID),
                address: LEDGER_7702_DELEGATE,
                nonce: 0,
            }),
            ..UserOperation::default()
        };
        SignableUserOperation::new(user_op, ENTRY_POINT_08, CHAIN_ID)
    }

    #[tokio::test]
    async fn an_unsigned_authorization_is_signed_by_the_sender() {
        let owner = signer();
        let signed = sign(&operation(owner.address()), &owner).await.unwrap();

        let Eip7702Auth::Signed(authorization) = &signed.user_op().authorization else {
            panic!("the authorization was left unsigned");
        };
        let authority = authorization
            .signature()
            .unwrap()
            .recover_address_from_prehash(&authorization.signature_hash())
            .unwrap();
        assert_eq!(authority, owner.address());
    }
}
