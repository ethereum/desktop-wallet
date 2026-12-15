# CLI Interface

The `edw-cli` crate implements the `edw` CLI interface.
The crate is concerned purely with inputs and outputs, not with underlying machinery.

## Layout

```sh
edw lock/unlock # locks or unlocks the datastore
edw config path # prints the data directory
edw config view # the data directory, its network instances, the session, and the unlocked instance's directory; works while locked

edw network view # the active RPC and the bundler URLs
edw network rpc list # lists this network's RPC configs; the active one is marked
edw network rpc add <name> --url <url> [--blockrange 500] [--interval 0ms] [--use] # adds an RPC config. Active when none is, or when --use is set. --blockrange is blocks per eth_getLogs request. --interval is the pause between calls; the seeded publicnode config uses 500ms
edw network rpc use <name> # makes an RPC config the active one
edw network bundler list # bundler URLs in fallback order
edw network bundler add --url <url> # appends a fallback. The list always keeps at least one URL once it has one
edw network bundler remove --url <url> # removes a URL. Refuses to remove the last one

edw profile list # lists all configured profiles
edw profile new [--name NAME] [--new-phrase | --phrase-of PROFILE] # creates a new profile; on a new phrase, with an address vault for its first address, else like import
edw profile import [--name NAME] [--phrase-file PATH | --ledger] # imports a profile from a mnemonic, with an address vault for each address up to the last used one (or the first, if none is used or the scan fails). With --ledger, from a connected Ledger instead: its addresses are read from the device without a prompt. The device must run EDW Signer, the wallet's build of the Ledger Ethereum app
edw profile import --wedgie --safe ADDRESS [--name NAME] # experimental, in an edw built with `--features wedgie`: imports a Safe whose only owner, at threshold 1, is the owner contract of a connected wedgie running PQ Safe Signer v21. The owner contract needs both the device's leanSPHINCS signature and its secure chip's P-256 signature, and its address is worked out from the device's public keys, never read from the device or a chain. The Safe must exist; edw does not deploy it. Its contracts are not audited: keep small amounts only
edw profile rescan [-p PROFILE] # scans a profile's addresses again and adds an address vault for each one it is missing. For a hardware wallet profile, the addresses come from the device, as for `import --ledger`
edw profile rename <new-name> [-p PROFILE] # sets a profile's name, or clears it with `-`
edw profile reveal-phrase [-p PROFILE] # shows a profile's recovery phrase, at a terminal only

edw asset list [-p PROFILE] # the ERC-20s a profile tracks: the network's defaults, minus removed ones, then added ones
edw asset add <symbol|address> [-p PROFILE] # tracks an ERC-20, or tracks a removed default again. A symbol names a tracked token or a network default
edw asset remove <symbol|address> [-p PROFILE] # stops tracking an ERC-20. That hides its public balance
edw balance [-p PROFILE] [--detailed] # each asset's public, private and total holdings. --detailed lists each vault
edw receive [--peek] [-p PROFILE] # the next unused standard address
edw receive --stealth [-p PROFILE] # the profile's scheme 3 stealth meta address
edw register-stealth [--from <index|address>] [--dry-run] [-p PROFILE] [--yes] # publishes the profile's stealth meta address against a registrant address
edw transfer [--from <index|address>] [--to <address|ENS name|meta address>] [--stealth] [--amount <amount>] [--asset <symbol|address>] [--dry-run] [-p PROFILE] [--yes]
edw transfer --gas-from PROFILE [--gas-index INDEX] [--to <address|ENS name>] [--amount <amount>] [--asset <symbol|address>] [--dry-run] [-p PROFILE] [--yes] # from a wedgie profile's Safe: the wedgie approves the Safe transaction with a press, then account INDEX (default 0) of PROFILE, on a recovery phrase or a Ledger, sends `execTransaction` and pays its gas. That account appears onchain next to the Safe. The call is simulated before anything is sent, so an approval the Safe would refuse costs no gas
```

## Profiles and unlocking

`-p`/`--profile` takes a profile's name, or `mnemonic/profile` such as `0/1`. Without it, a command uses the only profile, or asks at a terminal which one.

A command that finds the wallet locked unlocks it with `EDW_DECRYPTION_PASSWORD`, else a terminal prompt. A prompted password keeps a session, as `edw unlock` does, until 15 minutes after its last use; `EDW_DECRYPTION_PASSWORD` serves that one command. Piped stdin never holds a command's password, only its fields; a script sets `EDW_DECRYPTION_PASSWORD`, or, where a session can be kept, pipes the password to `edw unlock` first. Without a terminal, a command cannot choose between several network instances, so with more than one, run `edw unlock --network <name or id>` first. `edw lock` ends the session.

The session, password included, is a plaintext file under `$XDG_RUNTIME_DIR/edw`, which the system clears at logout. Without that variable, as on macOS, no session is kept: each command asks for the password again, or reads `EDW_DECRYPTION_PASSWORD`. A script there can only open a data directory that holds one network instance.

## Transfer

`transfer` moves ETH or a tracked ERC-20 from an account. At a terminal it asks for anything left off the command line, offering a list where the choices are known, then waits for an explicit yes before broadcasting. After a successful run that asked for anything, stderr shows the command with each answer as a flag, after `With your answers as flags:`. It never includes a recovery phrase or `--yes`, so running it still asks before broadcasting, and the network is still the one chosen at unlock. `--non-interactive` asks for nothing; broadcasting also requires `--yes`. `--dry-run` never broadcasts and does not need `--yes`. From a hardware wallet profile, `transfer` connects to the device only after that yes. A rejection on the device fails the command with nothing broadcast. Each device request is printed as `Ledger request N`, numbered from 1 in each command, with the domain and message hashes the device shows for typed data, or the delegate for an EIP-7702 delegation.

`--asset` takes a symbol, case insensitive, or the token's address. Without it, `transfer` offers ETH and the profile's tracked tokens at a terminal, and uses ETH anywhere else.

A transfer from an index or address is an ordinary transaction. A transfer to a new stealth address announces and pays it in one ERC-4337 user operation from the sending account. The operation installs the EIP-7702 delegation when the account does not already have it, and the account pays gas from its own ETH. Mainnet and Sepolia start on the bundler `https://public.pimlico.io/v2/{chainId}/rpc`. Further URLs added with `network bundler add` are fallbacks, tried in order. A failed estimate or send tries the next URL. The receipt is read from the bundler that accepted the operation.

EDW Signer signs a delegation only to `Simple7702Account` at `0x4Cd241E8d1510e30b2076397afc7508Ae59C66c9`, so those addresses delegate there, and only with its Smart accounts setting on, as it installs. A phrase profile's delegate, `0xe6Cae83BdE06E4c305530e199D7217f42808555B`, runs the same code, and an address delegated to either is not delegated again.

## Receive

`receive` prints the next standard address that this profile has not handed out and that has no nonce, code, or ETH, then stores it. For a hardware wallet profile, the addresses are read from the device without a prompt. For a wedgie profile it prints the Safe's address, the same every time. `--peek` prints the same address and writes nothing.

`receive --stealth` prints the profile's ERC-8441 stealth meta address as `st:eth:0x` followed by its hex. A sender uses this material to generate a new stealth address to send funds to.

## Stealth addresses

Stealth keys are derived from the recovery phrase.

### Register

`register-stealth --from <index|address>` publishes the profile's stealth meta address in the ERC-6538 registry against that `from` address. Anyone who knows the registrant address can then look up the meta address and pay the profile privately.

### Receive funds to a stealth address

`receive --stealth` returns the profile's stealth meta address.

### Send to a stealth address

`transfer --to st:eth:0x…` pays a meta address. `transfer --to <address|ENS name> --stealth` looks up the recipient's registered meta address first. This is indicated by the `to` field with the `stealth` flag. Without `--stealth`, it is a regular transfer.

## Global Args

```sh
--non-interactive, --porcelain # runs in non-interactive mode
--data-dir # runs with the specified data directory; env: EDW_DATA_DIR
-v, --verbose # logs more to stderr, repeatable: info, debug, trace
-q, --quiet # logs less to stderr, repeatable: errors only, then nothing
```

The data directory defaults to `~/.edw`, or `./.edw/` when there is no home directory. Earlier versions defaulted to `./.edw/` and read `DATA_DIR`; move that directory to `~/.edw`, or pass `--data-dir ./.edw`.

Logs go to stderr at `warn` by default. `RUST_LOG`, when set, takes precedence over `-v` and `-q`. The Ledger crates never log, since their debug output includes signatures.

## Exit codes

| Code | Class | When |
|---|---|---|
| 0 | | the command succeeded, or a confirmation was declined at the prompt |
| 1 | `other` | any failure not listed below, including a value the wallet core rejects, such as an unknown profile name, an unreachable RPC endpoint or bundler, a transaction rejected on a hardware wallet, or a reverted transaction |
| 2 | `usage` | an argument the CLI rejects itself, such as a missing flag, a malformed address, or an unusable phrase file |
| 3 | `locked` | no session or password to open the wallet with, or a wrong password |

With `--non-interactive`, a failure prints one `edw/error` document on stdout instead of text on stderr. Argument errors that clap reports while parsing are always text, with code 2.

```json
{"kind":"edw/error","version":1,"class":"locked","message":"wallet is locked; run `edw unlock` or set EDW_DECRYPTION_PASSWORD"}
```
