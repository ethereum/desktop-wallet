use alloy_dyn_abi::TypedData;
use alloy_primitives::Address;
use alloy_sol_types::{Eip712Domain, sol};
use kohaku_userop_kit::{
    abis::entry_point::EntryPoint, signable_user_operation::SignableUserOperation,
    signed_user_operation::SignedUserOperation, user_operation::Authorization,
};

use crate::signer::{
    Signer, SignerError,
    ledger::{LEDGER_7702_DELEGATE, LEDGER_SIGNER_TAG},
};

sol! {
    /// Kohaku's `PackedUserOperation`, with the `Serialize` that [`TypedData`] needs.
    #[derive(serde::Serialize)]
    struct PackedUserOperation {
        address sender;
        uint256 nonce;
        bytes initCode;
        bytes callData;
        bytes32 accountGasLimits;
        uint256 preVerificationGas;
        bytes32 gasFees;
        bytes paymasterAndData;
    }
}

/// The EIP-7702 delegate `signer` needs in place of the smart account's default, if any.
#[must_use]
pub fn delegate_for(signer: &dyn Signer) -> Option<Address> {
    (signer.tag() == LEDGER_SIGNER_TAG).then_some(LEDGER_7702_DELEGATE)
}

/// Whether `delegate` runs the same code as the smart account's `default` delegate.
#[must_use]
pub fn is_simple_7702(delegate: Address, default: Address) -> bool {
    delegate == default || delegate == LEDGER_7702_DELEGATE
}

/// Signs `operation`'s unsigned 7702 authorization, then the operation as typed data under `domain`.
///
/// # Errors
/// Returns the signer's error, [`SignerError::Rejected`] when it is declined on the signer.
pub async fn sign(
    operation: &SignableUserOperation,
    domain: Eip712Domain,
    signer: &dyn Signer,
) -> Result<SignedUserOperation, SignerError> {
    let mut user_op = operation.user_op.clone();
    if let Authorization::Eip7702(authorization) = user_op.authorization {
        let signature = signer.sign_authorization(&authorization).await?;
        user_op.authorization = Authorization::SignedEip7702(authorization.into_signed(signature));
    }
    let typed = TypedData::from_struct(&packed(&user_op), Some(domain));
    user_op.signature = signer.sign_typed_data(&typed).await?.as_bytes().into();
    Ok(SignedUserOperation {
        user_op,
        entry_point: operation.entry_point,
    })
}

fn packed(user_op: &kohaku_userop_kit::user_operation::UserOperation) -> PackedUserOperation {
    let packed = EntryPoint::PackedUserOperation::from(user_op);
    PackedUserOperation {
        sender: packed.sender,
        nonce: packed.nonce,
        initCode: packed.initCode,
        callData: packed.callData,
        accountGasLimits: packed.accountGasLimits,
        preVerificationGas: packed.preVerificationGas,
        gasFees: packed.gasFees,
        paymasterAndData: packed.paymasterAndData,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use alloy_eips::eip7702::Authorization as Eip7702Authorization;
    use alloy_primitives::{Bytes, U256};
    use alloy_signer::k256::ecdsa::SigningKey;
    use kohaku_userop_kit::{
        builder::UserOperationBuilder, entry_point::ENTRY_POINT_08, user_operation::UserOperation,
    };

    use super::*;
    use crate::signer::simple::SimpleSigner;

    const CHAIN_ID: u64 = 11_155_111;

    fn signer() -> SimpleSigner {
        SimpleSigner::from_key(SigningKey::from_slice(&[7; 32]).unwrap())
    }

    fn domain() -> Eip712Domain {
        alloy_sol_types::eip712_domain! {
            name: "ERC4337",
            version: "1",
            chain_id: CHAIN_ID,
            verifying_contract: ENTRY_POINT_08,
        }
    }

    /// Every packed field distinct and nonzero, so a field mapped to the wrong slot changes the hash.
    fn operation(sender: Address) -> SignableUserOperation {
        let mut operation = UserOperationBuilder::<
            kohaku_userop_kit::smart_account::simple_7702_smart_account::Simple7702SmartAccount<
                alloy_provider::DynProvider,
            >,
        >::new(sender, ENTRY_POINT_08, domain())
        .with_calldata(Bytes::from_static(&[1, 2, 3]))
        .with_nonce(U256::from(5))
        .with_authorization(Eip7702Authorization {
            chain_id: U256::from(CHAIN_ID),
            address: LEDGER_7702_DELEGATE,
            nonce: 0,
        })
        .with_paymaster_and_data(Address::repeat_byte(0x99), Bytes::from_static(&[4, 5]))
        .build();
        let user_op = &mut operation.user_op;
        user_op.call_gas_limit = 11;
        user_op.verification_gas_limit = 12;
        user_op.pre_verification_gas = 13;
        user_op.max_fee_per_gas = 14;
        user_op.max_priority_fee_per_gas = 15;
        user_op.paymaster_verification_gas_limit = Some(16);
        user_op.paymaster_post_op_gas_limit = Some(17);
        operation
    }

    fn recovered(user_op: &UserOperation) -> Address {
        let signed = SignedUserOperation {
            user_op: user_op.clone(),
            entry_point: ENTRY_POINT_08,
        };
        alloy_primitives::Signature::try_from(user_op.signature.as_ref())
            .unwrap()
            .recover_address_from_prehash(&signed.hash(CHAIN_ID).0)
            .unwrap()
    }

    #[tokio::test]
    async fn the_signature_recovers_to_the_sender_under_the_entry_point_hash() {
        let owner = signer();
        let signed = sign(&operation(owner.address()), domain(), &owner)
            .await
            .unwrap();

        assert_eq!(recovered(&signed.user_op), owner.address());
    }

    #[tokio::test]
    async fn an_unsigned_authorization_is_signed_by_the_sender() {
        let owner = signer();
        let signed = sign(&operation(owner.address()), domain(), &owner)
            .await
            .unwrap();

        let Authorization::SignedEip7702(authorization) = signed.user_op.authorization else {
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
