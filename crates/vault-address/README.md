# edw-vault-address

A read-only vault for an Ethereum address.

## Example

```rust,no_run
use alloy_primitives::Address;
use edw_network::NetworkEndpoint;
use edw_primitives::AssetId;
use edw_vault::Vault;
use edw_vault_address::AddressVault;

# async fn example(provider: std::sync::Arc<dyn NetworkEndpoint>) -> Result<(), Box<dyn std::error::Error>> {
let address = Address::repeat_byte(0xaa);
let vault = AddressVault::new(address, provider);

let balance = vault.balance(&AssetId::Native { chain_id: 1 }).await?;

# Ok(())
# }
```