# edw-vault-simple

A read-write vault for an Ethereum `SmartAccount`.

## Example

```rust,no_run
use alloy_primitives::Address;
use edw_network::NetworkEndpoint;
use edw_primitives::AssetId;
use edw_vault::Vault;
use edw_vault_simple::SimpleVault;
use edw_signer::EcdsaSigner;

# async fn example(provider: std::sync::Arc<dyn NetworkEndpoint>, signer: std::sync::Arc<dyn EcdsaSigner>) -> Result<(), Box<dyn std::error::Error>> {
let implementation = Address::repeat_byte(0xaa);
let vault = SimpleVault::new_with_implementation(signer, implementation, provider).await?;

let balance = vault.balance(&AssetId::Native { chain_id: 1 }).await?;

let from = Address::repeat_byte(0xbb);
let deposit_call = vault.deposit(from, &AssetId::Native { chain_id: 1 }, balance)?;

let to = Address::repeat_byte(0xcc);
let withdraw_call = vault.withdraw(to, &AssetId::Native { chain_id: 1 }, balance).await?;

# Ok(())
# }
```