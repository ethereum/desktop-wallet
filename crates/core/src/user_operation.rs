use alloy_primitives::Address;
use kohaku_userop_kit::{
    Eip7702Auth, SignableUserOperation, SignedUserOperation,
    smart_account::SIMPLE_7702_ACCOUNT_IMPLEMENTATION_V08,
};

use crate::signer::{
    Signer, SignerError,
    ledger::{LEDGER_7702_DELEGATE, LEDGER_SIGNER_TAG},
};

/// The `Simple7702Account` implementation `signer` can authorize a delegation to.
#[must_use]
pub fn delegate_for(signer: &dyn Signer) -> Address {
    if signer.tag() == LEDGER_SIGNER_TAG {
        LEDGER_7702_DELEGATE
    } else {
        SIMPLE_7702_ACCOUNT_IMPLEMENTATION_V08
    }
}

/// The implementation an account signed by `signer` uses, given its `current` delegation.
///
/// Keeps a delegation to either `Simple7702Account` deployment, since both run the same code.
#[must_use]
pub fn implementation(signer: &dyn Signer, current: Option<Address>) -> Address {
    match current {
        Some(delegate) if is_simple_7702(delegate) => delegate,
        _ => delegate_for(signer),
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
    signer: &dyn Signer,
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
    use alloy_primitives::{Bytes, U256};
    use alloy_signer::k256::ecdsa::SigningKey;
    use kohaku_userop_kit::{ENTRY_POINT_08, UserOperation};

    use super::*;
    use crate::signer::simple::SimpleSigner;

    const CHAIN_ID: u64 = 11_155_111;

    fn signer() -> SimpleSigner {
        SimpleSigner::from_key(SigningKey::from_slice(&[7; 32]).unwrap())
    }

    fn operation(sender: Address) -> SignableUserOperation {
        let user_op = UserOperation {
            sender,
            nonce: U256::from(5),
            call_data: Bytes::from_static(&[1, 2, 3]),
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
    async fn the_signature_recovers_to_the_sender_under_the_entry_point_hash() {
        let owner = signer();
        let operation = operation(owner.address());
        let signed = sign(&operation, &owner).await.unwrap();

        let recovered = alloy_primitives::Signature::try_from(signed.user_op().signature.as_ref())
            .unwrap()
            .recover_address_from_prehash(&operation.signing_hash())
            .unwrap();
        assert_eq!(recovered, owner.address());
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
