# Storage

EDW keeps one encrypted store per network.
It holds that network's RPC configs, bundler URLs, indexer, the keyring, the profiles, and the protocol caches the profiles share.

## Layout

```sh
<data-dir>/<network>/                 # "mainnet", "sepolia", "local", or the numeric network id

network          / network            # Network { id, native_asset }
                 / rpcConfigs         # Vec<RpcConfig { name, kind, event_block_range, call_interval_ms }>
                 / activeRpcConfig    # name of the active RPC config
                 / bundlerConfig      # Vec<String>, bundler URLs in fallback order
                 / indexerConfig      # IndexerConfig { url, enabled }
keyring          / mnemonics          # indices of the stored recovery phrases
                 / mnemonic:{m}       # one recovery phrase
                 / externalSigners    # Vec<ExternalSignerRecord { m, signer }>, signers holding their own keys
profiles         / index              # Vec<ProfileRecord { m, x, name }>
profile:{m}:{x}  / pointer            # (m, x)
                 / optedIn            # Vec<Address>, extra ERC-20s the profile tracks
                 / optedOut           # Vec<Address>, default ERC-20s the profile does not track
                 / vaults             # Vec<VaultRecord { tag, id }>, in the order added
  vault:{id}     / ...                # one vault's own records, inside its profile's scope
                 / address            # DerivedAddress { address, i }, for an `address` vault
cache:{protocol} / cursor             # last indexed block
                 / chunk:{n}          # indexed events for one block span
```

## Keyring

The keyring holds recovery phrases and external signers, indexed by `m` in one sequence.
Keys are derived from a phrase on use and never stored.
An external signer keeps its keys: a Ledger is stored as its address at `m/44'/60'/0'/0/0`, which identifies the device, and signs on it.

## Profiles

A profile is a keyring entry `m` and a profile index `x`, the BIP-44 `account'` leaf.
Profiles may share a phrase under different `x`. An external signer holds one profile.

A profile derives its keys at `x`:

```sh
Address { index }                       # m/44'/60'/x'/0/i, where i = 0 is the identity anchor
Stealth { scheme: 3 }                   # m/44'/60'/x'/5564'/3'/0', one secret for the meta address, master key and tracking key
TornadoCash                             # m/29795'/1'/x', signs each chain and nonce; pool mixes into note secrets
Railgun                                 # m/44'/1984'/0'/0'/x' and m/420'/1984'/0'/0'/x', BabyJubJub
SmartAccount { implementation, index }  # m/44'/60'/x'/i'/j'
```

## Caches

A cache holds the indexed events of one protocol (`tornado-cash`, `railgun`, ...), shared by every vault on the network.
Events are written in numbered chunks behind a cursor, since stored keys cannot be listed.

## Encryption

A random data key, wrapped by the password slot, seals every record.
The backend sees only blinded record names, never a scope or key.
Each `profile:{m}:{x}` scope is self-contained, so a profile can later get its own password.
