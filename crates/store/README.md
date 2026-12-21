# edw-store

Encrypted, transactional record storage for the EDW desktop wallet.

## Example

Open a store with `Store::create`, then change records inside a `WriteTx`.

```rust
use edw_store::{Key, Store};
# use edw_store::{Backend, StoreError};

const PROFILES: Key<Vec<String>> = Key::new("profiles");

# async fn example(backend: impl Backend + 'static) -> Result<(), StoreError> {
let store = Store::create(backend, b"password").await?;

let mut tx = store.begin_write().await?;
let mut profiles = tx.get(&PROFILES).await?.unwrap_or_default();
profiles.push("main".to_string());
tx.set(&PROFILES, &profiles)?;
tx.commit().await?;

let mut tx = store.begin_read().await?;
assert_eq!(tx.get(&PROFILES).await?, Some(vec!["main".to_string()]));
# Ok(())
# }
```

## Architecture

- `Backend`: The storage backend that persists `Record`s.
- `KeystoreHeader`: The header at a fixed key in the backend that stores `Data Key`s encrypted under different `KeySource`.
- `Data Key`: The master 32-byte secret key used to encrypt all records in the store.
- `KeySource`: A trait representing a credential capable of wrapping and unwrapping the data key (e.g. a password).
- `RecordKey`: A per-`Record` key derived from the `Data Key` and the `Record`'s path, used to encrypt and decrypt individual `Record`s.
- `Record`: An individual key-value entry in the store.

```mermaid
flowchart LR
    subgraph Backend
        header["KeystoreHeader"]
        record["Record"]
    end

    keysource["KeySource<br/>(e.g. password)"] -- "unwraps" --> header
    header -- "yields" --> datakey["Data Key"]
    datakey -- "+ the record's path" --> recordkey["RecordKey"]
    recordkey -- "seals / opens" --> record
```
