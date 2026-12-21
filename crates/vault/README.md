# edw-vault

Common trait for Ethereum vaults.

Vaults are generic custodial holders of Ethereum assets. They provide an abstraction over viewing these assets.

# Example

```rust,no_run
use edw_vault::Vault;
use edw_primitives::AssetId;

# async fn example(vault: impl Vault) -> Result<(), Box<dyn std::error::Error>> {

let balance = vault.balance(&AssetId::Native { chain_id: 1 }).await?; 

# Ok(())
# }
```