# Storage

EDW keeps one encrypted store per network.
It holds that network's RPC configs, bundler URLs, asset metadata, the keyring, and the profiles.

## Layout

```sh
<data-dir>/<network>/store.redb   # <network> is "mainnet", "sepolia", "local", or the numeric network id

network                 # Network { id }
rpcConfigs              # Vec<RpcConfig { name, kind, event_block_range, call_interval_ms }>
activeRpcConfig         # name of the active RPC config
bundlerConfig           # Vec<String>, bundler URLs in fallback order
assets                  # BTreeMap<AssetId, AssetMetadata { name, symbol, decimals }>, every asset known on this network
keyring                 # Keyring { mnemonics, external_signers }: recovery phrases and the public keys of external signers
profiles                # ProfileIndex, a Vec<ProfileRecord { m, x, name }>
assets:{m}:{x}          # BTreeSet<AssetId>, the assets the profile tracks; seeded with the network's defaults when the profile is created
nextAddress:{m}:{x}     # the lowest address index `receive` has not handed out
addressVaults:{m}:{x}   # Vec<AddressVaultRecord { inner: DerivedAddress { address, index } }>, in the order added
stealthVault:{m}:{x}    # StealthVaultRecord { inner: StealthScan { stealth_addresses, next_block } }
```

A key is a name and its ids, each length-prefixed, so no two keys share a path.

## Keyring

The keyring holds recovery phrases and external signers, indexed by `m` in one sequence.
Keys are derived from a phrase on use and never stored.
An external signer keeps its private keys; the keyring stores its account public keys, which addresses derive from, and its first address, which identifies the seed.

## Profiles

A profile is a keyring entry `m` and a profile index `x`, the BIP-44 `account'` leaf.
Profiles may share a phrase under different `x`. One profile can be paired with each external signer.

A profile derives its keys at `x`:

```sh
Address { index }      # m/44'/60'/x'/0/i, where i = 0 is the identity anchor
Stealth { scheme: 1 }  # m/44'/60'/x'/5564'/1'/0 spending key and m/44'/60'/x'/5564'/1'/1 viewing key
Stealth { scheme: 3 }  # m/44'/60'/x'/5564'/3'/0', one secret for the meta address, master key and tracking key
```

## Encryption

A random data key, wrapped by the password slot in the keystore header, seals every record.
The backend sees only blinded record keys and sealed values, never a key's name or ids.
