# Architecture

`edw-core` owns every secret and all wallet logic. Frontends (`edw-cli` today, a daemon and a UI later) send requests and get results back, never key material.

## Layout

Each seam is a trait crate, and each implementation is a crate of its own beside it. `edw-core` composes them.

```sh
crates/primitives          # edw-primitives: types several crates share: Call, AssetId, NetworkId
crates/signer              # edw-signer: the EcdsaSigner and SignerSource traits
crates/signer-private-key  # edw-signer-private-key: an EcdsaSigner over a local private key
crates/signer-external     # edw-signer-external: an EcdsaSigner whose keys are outside the wallet, over a Transport
crates/signer-protocol     # edw-signer-protocol: the messages the wallet and an external signer exchange
crates/signer-responder    # edw-signer-responder: checks and answers those messages on the external signer
crates/qr                  # edw-qr: shows a QR code in the terminal and reads one with the camera
crates/signer-ledger       # edw-signer-ledger: an EcdsaSigner on a Ledger running EDW Signer
crates/executor            # edw-executor: the Executor trait
crates/executor-simple     # edw-executor-simple: an Executor for an address delegated to SimpleDelegate
crates/vault               # edw-vault: the Vault trait
crates/vault-address       # edw-vault-address: a read-only vault for one address
crates/vault-simple        # edw-vault-simple: a vault with deposit and withdraw through SimpleDelegate
crates/vault-stealth       # edw-vault-stealth: a vault which tracks stealth address accounts and balances
crates/simple-delegate     # edw-simple-delegate: SimpleDelegate bindings, EIP-7702 authorization, signed batches
crates/network             # edw-network: Network, RPC and bundler configs, NetworkEndpoint
crates/store               # edw-store: encrypted, transactional record storage
crates/store-redb          # edw-store-redb: the redb backend for edw-store
crates/core                # edw-core: keyring, profiles, assets, balances, broadcast; no UI dependencies
crates/cli                 # edw-cli: inputs and outputs only
crates/bin                 # edw: the binary
signer-app/                # an Android app that keeps a seed for an external signer; its own workspace
contracts/                 # Solidity (SimpleDelegate) and its Foundry tests
docs/                      # this specification
```

## Core

```sh
Instance         # one unlocked network: its encrypted store, opened with the decryption password
Network          # a chain by network id; owns its native asset. One instance per network
RpcConfig        # a stored, named way to reach the network (one http URL today; several URLs, ipc, or light clients later), plus its log span and call interval. One is active
BundlerConfig    # ordered bundler URLs for this network; later URLs are fallbacks
NetworkEndpoint  # what an RPC config resolves into at runtime; must serve the network id before use
Keyring          # recovery phrases and external signers, in one index sequence
Profile          # a user-named group of signers, executors and vaults at one index of a recovery phrase or an external signer
SignerSource     # derives the addresses of one seed: a recovery phrase, or an external signer's account key
EcdsaSigner      # signs for one address: private key, external, remote
Executor         # sends calls for one address and reports their receipts
Vault            # reports a balance of each asset, public or private; moving assets is the implementation's own API
Store            # encrypted records under typed keys, read and written in transactions over a Backend
```

- `NetworkEndpoint` is a narrow trait the wallet owns, not alloy's `Provider`. An `RpcConfig` resolves into one before use. Signatures may use alloy value types, never its transport machinery.
- `EcdsaSigner` needs only `sign_hash`. EIP-191 messages, EIP-712 typed data, transactions and EIP-7702 authorizations sign their hash by default, and an implementation overrides the ones its device handles itself. A method the signer cannot serve returns `SignerError::Unsupported`.
- `Executor::execute` returns on submission. `await_call` polls for the receipt.
- A vault is a view: it makes no claim that its holdings are spendable.

## Storage

- `edw-store` encrypts above the `Backend` seam, so a backend never sees plaintext and there is one place to audit. A backend only gets, puts and deletes bytes, and commits a write transaction atomically.
- A random data key roots every record. Password slots (Argon2id, 64 MiB, 3 passes, one lane) wrap it, so changing a password rewrites one header record.
- Each record gets its own HKDF-SHA256 encryption key and blinded storage key, sealed with XChaCha20-Poly1305 over the format version and the record's path.
- Known gaps: record count and sizes are visible, deleting or rolling back a single record goes undetected, and blinded keys cannot be iterated by prefix.
- Secret types zero on drop and are never `Debug`, `Clone`, or `Serialize`.

See [storage](./storage.md) for the records an instance keeps.
