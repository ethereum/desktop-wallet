# CLI Interface

The `edw-cli` crate implements the `edw` CLI interface.
The crate is concerned purely with inputs and outputs, not with underlying machinery.

## Layout

```sh
edw lock/unlock # locks or unlocks the datastore
edw config path # prints the data directory
edw config view # the data directory, its network instances, the session, and the unlocked instance's directory; works while locked

edw network view [--status] # the configured services; --status also queries the active RPC
edw network rpc list # lists this network's RPC configs; the active one is marked
edw network rpc add <name> --url <url> [--blockrange 500] [--interval 0ms] [--use] # adds an RPC config. Active when none is, or when --use is set. --blockrange is blocks per eth_getLogs request. --interval is the pause between calls; the seeded publicnode config uses 500ms
edw network rpc use <name> # makes an RPC config the active one
edw network bundler list # bundler URLs in fallback order
edw network bundler add --url <url> # appends a fallback. The list always keeps at least one URL once it has one
edw network bundler remove --url <url> # removes a URL. Refuses to remove the last one
edw network indexer [set-url <url> | enable | disable] # shows the indexer, replaces its URL, or turns it on or off

edw profile list # lists all configured profiles
edw profile new [--name NAME] [--new-phrase | --phrase-of PROFILE] # creates a new profile; on a new phrase, with an address vault for its first address, else like import
edw profile import [--name NAME] [--phrase-file PATH | --ledger] # imports a profile from a mnemonic, with an address vault for each address up to the last used one (or the first, if none is used or the scan fails), and scans the chain's Tornado pools (stops after 20 consecutive unused nonces). With --ledger, from a connected Ledger instead: its addresses are read from the device without a prompt, and the Tornado scan asks the device for one note signature per nonce scanned. Each note's secret comes from a device signature, which reaches the host whenever the note is shielded, spent, or recovered; anyone who obtains a note's signature can spend that note. The device must run EDW Signer, the wallet's build of the Ledger Ethereum app, which derives the note key at the phrase profile's path and installs with Blind signing on
edw profile rescan [-p PROFILE] # scans a profile's addresses again and adds an address vault for each one it is missing, and scans the chain's Tornado pools the same way. For a hardware wallet profile, the addresses and Tornado note signatures come from the device, as for `import --ledger`
edw profile clear-pending [-p PROFILE] [--nonce N] # syncs tracked pools, then forgets unmined deposit reservations without reusing nonces
edw profile rename <new-name> [-p PROFILE] # sets a profile's name, or clears it with `-`
edw profile reveal-phrase [-p PROFILE] # shows a profile's recovery phrase, at a terminal only

edw asset list [-p PROFILE] # the ERC-20s a profile tracks: the network's defaults, minus removed ones, then added ones
edw asset add <symbol|address> [-p PROFILE] # tracks an ERC-20, or tracks a removed default again. A symbol names a tracked token or a network default
edw asset remove <symbol|address> [-p PROFILE] # stops tracking an ERC-20. That hides its public balance and its Tornado notes
edw balance [-p PROFILE] [--detailed] # each asset's public, private and total holdings; the private total includes Tornado notes. --detailed lists each vault and each unspent Tornado note
edw receive [--peek] [-p PROFILE] # the next unused standard address
edw receive --stealth [-p PROFILE] # the profile's scheme 3 stealth meta address
edw register-stealth [--from <index|address>] [--dry-run] [-p PROFILE] [--yes] # publishes the profile's stealth meta address against a registrant address
edw shield [--amount <amount>] [--asset <symbol|address>] [--from INDEX] [-p PROFILE] [--yes]
edw unshield [--amount <amount>] [--asset <symbol|address>] [--to <address>] [--dry-run] [-p PROFILE] [--yes]
edw transfer [--from <index|address|tornado>] [--to <address|ENS name|meta address>] [--stealth] [--amount <amount>] [--asset <symbol|address>] [--dry-run] [-p PROFILE] [--yes]
```

## Network status

`edw network view` reads the network configuration without contacting any endpoint. Add
`--status` to query the active RPC for its chain ID and latest block height. This fails if no RPC
is active, it cannot answer, or its chain ID differs from the unlocked network. No bundler or
indexer is contacted.

With `--non-interactive`, the plain view still emits `edw/network-view` version 3.
The status view emits `edw/network-status` version 1, with the same fields plus the numeric
`chain_id` and `latest_block`. A height of zero is a valid result.

## Profiles and unlocking

`-p`/`--profile` takes a profile's name, or `mnemonic/profile` such as `0/1`. Without it, a command uses the only profile, or asks at a terminal which one.

A command that finds the wallet locked unlocks it with `EDW_DECRYPTION_PASSWORD`, else a terminal prompt. A prompted password keeps a session, as `edw unlock` does, until 15 minutes after its last use; `EDW_DECRYPTION_PASSWORD` serves that one command. Piped stdin never holds a command's password, only its fields; a script sets `EDW_DECRYPTION_PASSWORD`, or, where a session can be kept, pipes the password to `edw unlock` first. Without a terminal, a command cannot choose between several network instances, so with more than one, run `edw unlock --network <name or id>` first. `edw lock` ends the session.

The session, password included, is a plaintext file under `$XDG_RUNTIME_DIR/edw`, which the system clears at logout. Without that variable, as on macOS, no session is kept: each command asks for the password again, or reads `EDW_DECRYPTION_PASSWORD`. A script there can only open a data directory that holds one network instance.

## Shield, unshield and transfer

`shield` and `unshield` also take expert flags that `-h` leaves out and `--help` lists: `--amount-raw`, `shield --denominations` and `--prepare`, and `unshield --tail-calls`, `--sweep-to` and `--expected-fresh-address`. Each is described below. `shield`, `unshield`, and `transfer --from tornado` connect before that yes, since they need note signatures from it. A rejection on the device fails the command with nothing broadcast. A `shield` rejected there also gives back the note nonces it prepared. Before its first device request, a command states on stderr which requests to expect, and each request is printed as `Ledger request N`, numbered from 1 in each command, with the domain and message hashes the device shows for typed data, or the delegate for an EIP-7702 delegation.

`shield` and `unshield` support ETH and the ERC-20 tokens below. `transfer` moves ETH or a tracked ERC-20 from an account, or ETH from Tornado. `unshield` withdraws whole notes; `transfer --from tornado` sends exactly `--amount` and leaves the rest on the fresh address. At a terminal they ask for anything left off the command line, offering a list where the choices are known, then wait for an explicit yes before broadcasting. After a successful run that asked for anything, stderr shows the command with each answer as a flag, after `With your answers as flags:`. It never includes a recovery phrase or `--yes`, so running it still asks before broadcasting, and the network is still the one chosen at unlock. `--non-interactive` asks for nothing; broadcasting also requires `--yes`. `--dry-run` and `shield --prepare` never broadcast and do not need `--yes`. From a hardware wallet profile, `transfer` connects to the device only after that yes. `shield`, `unshield`, and `transfer --from tornado` connect before that yes, since they need note signatures from it. A rejection on the device fails the command with nothing broadcast. A `shield` rejected there also gives back the note nonces it prepared. Before its first device request, a command states on stderr which requests to expect, and each request is printed as `Ledger request N`, numbered from 1 in each command, with the domain and message hashes the device shows for typed data, or the delegate for an EIP-7702 delegation.

`shield` and `unshield` take the amount as `--amount` (decimal, such as `1.1`) or `--amount-raw` (integer base units). Neither flag is required: a terminal prompts for the amount and lists the pool sizes it has to be a sum of. The amount has to be an exact sum of enabled Tornado denominations. `shield --denominations` chooses the exact ordered pool sizes; the total must match any supplied amount. A shield supports at most five notes. Extended ETH pools are enabled by default and can be disabled per profile. Unshield also requires the profile to hold unspent notes that sum to that amount.

`unshield` and `transfer --from tornado` submit one ERC-4337 user operation from the next fresh address. For ETH withdrawals, the largest selected note pays gas through the Tornado paymaster. That note's remainder, and every other note, land on the fresh address. With `--to ''`, or no `--to` without a terminal, `unshield` leaves the remainder there. `unshield --to` and `transfer --from tornado` add a final call that forwards the remainder after the sponsor fee. A tornado transfer whose notes cannot cover `--amount` after that fee is an error. Every ERC-20 withdrawal additionally spends the smallest mined ETH note with a paymaster held by the profile on the same chain, even when the token pool has its own paymaster/adapter. Only the ETH note sponsors gas: token paymasters and adapters are never used. The full requested token amount reaches the fresh account, and the ETH sponsor's remainder stays there after fees. Without an eligible ETH note the command fails before proving. ETH withdrawals still require a selected note with a paymaster. Mainnet and Sepolia start on `https://public.pimlico.io/v2/{chainId}/rpc`. Further URLs added with `network bundler add` are fallbacks, tried in order. A failed estimate or send tries the next URL. The receipt is read from the bundler that accepted the operation. A `shield` of one ETH note stays an ordinary transaction from the paying account. A `shield` of several notes, or any ERC-20 approval plus deposit, is one user operation from that account, sent to the same bundler. The operation installs the EIP-7702 delegation when the account does not already have it, and the account pays gas from its own ETH. Any other batch of calls from an EOA uses that same user operation. A transfer from an index or address stays an ordinary transaction.

`--asset` takes a symbol, case insensitive, or the token's address. Without it, `shield` and `unshield` offer the chain's Tornado assets at a terminal, and `transfer` offers ETH and the profile's tracked tokens unless it sends from Tornado. Anywhere else they use ETH. On a chain with one Tornado asset, `shield` and `unshield` use it without asking; with none they fail. Mainnet supports USDC and USDT (6 decimals; 100 and 1,000 token pools), DAI (18 decimals; 100, 1,000, 10,000 and 100,000 pools), and WBTC (8 decimals; 0.1, 1 and 10 pools). Sepolia supports DAI (18 decimals; the 100 DAI pool). Token addresses come from the chain-specific Kohaku pool catalog; unsupported symbol/network pairs are rejected. Raw token amounts are never wei: for example, 100 USDC is `--amount-raw 100000000`. Fractional base units are rejected. Shielding checks both the token balance and ETH for gas, and batches approvals with deposits atomically.

## Tail calls and fees

`unshield --tail-calls` accepts comma-separated `TARGET:0xCALLDATA` or `TARGET:0xCALLDATA:VALUE` entries. Calldata must be byte-aligned hex; `0x` means empty calldata. `VALUE` is optional, defaults to zero, and is decimal wei or `0x` hex wei. Calls retain their supplied order, run from the fresh EIP-7702 account after all note withdrawals, and are included in the same UserOp. Use an approval call before a swap call when a router needs token allowance. `--to` and `--tail-calls` are mutually exclusive. For ETH, `--sweep-to ADDRESS` is shorthand for a final ETH transfer tail call. The wallet fills in its value from the quoted remainder after the preceding calls and maximum sponsor fee, then requotes the complete operation. An explicit transfer tail call works too when its value is known. The paymaster refund arrives after the UserOp calls and cannot be included in this sweep. ERC-20 withdrawals reject tail calls with nonzero ETH value.

`unshield --dry-run` performs the same fee estimation without sending or committing the fresh address; from a hardware wallet profile, the device still signs each note the quote spends. In `--non-interactive` mode it emits `edw/unshield-dry-run` JSON with `fee_raw` in wei and `available_raw` in the selected token's base units. `tail_value_raw` is the total ETH value budget for the supplied tail calls (zero for ERC-20); `sweep_value_raw` is the computed value of the final sweep call when `--sweep-to` is used. For one ETH consuming tail call, set its value below `tail_value_raw`, then quote again with that exact call before broadcasting; the changed calldata or gas market may change the fee. A quote is an estimate at that moment, so the final proven operation is checked again before signing.

Gas is measured by the configured bundlers, with 20% headroom. During fee quoting, a simulation-only native ETH balance override lets calls consume the sponsoring note's proceeds. ERC-20 proceeds come from actual token withdrawals in the simulated execution. The proven operation is estimated again with **no funding override**; estimates exceeding the quoted fee abort before signing. The RPC and bundler must support state overrides; there is no guessed gas fallback. Native tail values must fit after the fee; token transfers and approvals are checked by final estimation.

Fee quoting uses a dummy UserOp signature; the fresh account key signs only during submission. From a hardware wallet profile, the device signs the user operation and its EIP-7702 authorization, and each note the operation creates or spends needs one note signature, asked once per command and kept in memory until it exits. EDW Signer signs a delegation only to `Simple7702Account` at `0x4Cd241E8d1510e30b2076397afc7508Ae59C66c9`, so those addresses delegate there, and only with its Smart accounts setting on, as it installs. A phrase profile's delegate, `0xe6Cae83BdE06E4c305530e199D7217f42808555B`, runs the same code, and an address delegated to either is not delegated again. Reports identify the withdrawal token, the fee token, and the number of custom tail calls separately. The reported fee is the proven maximum reserve; a paymaster refund of unused gas can leave additional change on the fresh account.

## Preparing shields

`shield --prepare --non-interactive` reserves new Tornado notes in the encrypted wallet database and returns one `edw/shield-prepared` JSON document. It never broadcasts, checks payer balances, or signs a transaction/UserOp, and needs no `--from`. `--prepare` and `--from` conflict. It constructs calls rather than independently simulating them: the final combined UserOp is simulated by `unshield` after its proceeds are available.

The document contains `chain_id`, `token`, `broadcast: false`, public `notes` metadata (nonce, pool ID, commitment, amount), ordered `calls` (`target`, `data`, decimal native-wei `value` strings), and `tail_calls`, a string ready for `unshield --tail-calls`. ERC-20 preparations include approval before each deposit. It contains no note secrets. To retry the same intended deposit, reuse the saved output; invoking preparation again deliberately creates different notes.

Reservation holds a cross-process database lock across nonce allocation and note persistence. The nonce advance is flushed to disk before derivation, and the pending record is saved before any calldata is returned. A note signature that fails or is declined gives back that preparation's nonces and pending notes, since no calldata exists for them yet; any other failure, cancellation, abandoned calls, or a broken stdout pipe never roll back consumed nonces. Restarting continues from that high-water mark. `shield` syncs the planned pools before reserving, and skips a nonce whose note one of them already holds (as after a rescan with a short gap), at the cost of one more note signature. Rescan preserves local pending reservations and never rewinds the counter. Exported calls remain valid after a failed simulation, so do not recycle their nonces or roll the wallet database back to an older backup while those calls might still be submitted. Keep the encrypted wallet database backed up with the recovery phrase.

A seed-only restore cannot reconstruct reservations that never appeared on-chain. Import/rescan normally discover notes until 20 consecutive nonces have no deposits. After many abandoned preparations, use `profile import --tornado-gap-limit N` or `profile rescan -p PROFILE --tornado-gap-limit N` with a gap large enough to cross the unused range and discover later mined notes. This recovers on-chain notes; it does not recover unbroadcast reservations or make an old database safe to reuse alongside newer exported calls.

## Receive

`receive` prints the next standard address that this profile has not handed out and that has no nonce, code, or ETH, then stores it. For a hardware wallet profile, the addresses are read from the device without a prompt. `--peek` prints the same address and writes nothing. A declined command and `unshield --dry-run` do not store a fresh address. `unshield` and `transfer --from tornado` store it before submission, then wait for the receipt.

`receive --stealth` prints the profile's ERC-8441 stealth meta address as `st:eth:0x` followed by its hex. A sender uses this material to generate a new stealth address to send funds to.

## Stealth addresses

Stealth keys are derived from the recovery phrase.

### Register

`register-stealth --from <index|address>` publishes the profile's stealth meta address in the ERC-6538 registry against that `from` address. Anyone who knows the registrant address can then look up the meta address and pay the profile privately.

### Receive funds to a stealth address

`receive --stealth` returns the profile's stealth meta address.

### Send to a stealth address

`transfer --to st:eth:0x…` pays a meta address. `transfer --to <address|ENS name> --stealth` looks up the recipient's registered meta address first. This is indicated by the `to` field with the `stealth` flag. Without `--stealth`, it is a regular transfer.

## Pool sync

Pool sync tries the Saga indexer when it is on (`https://saga.gordosoluciones.xyz` on mainnet, `https://saga.gordosoluciones.xyz/sepolia` on Sepolia) and finishes any remaining blocks with `eth_getLogs` on the active RPC. Each log request covers that RPC config's block range (500 by default), and the config's call interval is the pause between RPC requests. Other chains start with the indexer off and use the RPC only. `network indexer disable` turns it off and keeps the URL. Import, rescan, and balance read this profile's enabled Tornado pools on the chain, except for a hardware wallet profile. Besides the ETH pools, mainnet includes DAI (100, 1,000, 10,000, 100,000), USDC (100, 1,000), USDT (100, 1,000), and WBTC (0.1, 1, 10); Sepolia includes DAI 100. USDC, USDT, DAI, and WBTC are defaults on mainnet, and DAI is a default on Sepolia. Every address vault is read for them unless the profile removes them.

## Examples

### Shield and unshield

Replace target addresses and calldata with the intended calls:

```sh
# shield 100 USDC from account 0
edw shield --asset USDC --amount 100 --from 0

# withdraw 100 DAI to an address
edw unshield --asset DAI --amount 100 --to 0x1111111111111111111111111111111111111111

# withdraw 1 ETH, then send 0.95 ETH to address `0x1111111111111111111111111111111111111111`
edw unshield --amount 1 --tail-calls '0x1111111111111111111111111111111111111111:0x:950000000000000000'
```

### Unshield, swap and shield

For an agent composing ETH unshield → swap → USDC shield (with wallet credentials/session already configured):

```sh
edw receive --peek -p alice --non-interactive
edw shield --prepare --asset USDC --amount 100 -p alice --non-interactive
# Save the preparation JSON. Append its tail_calls after the swap calls.
edw unshield --amount 1 -p alice --non-interactive --yes \
  --expected-fresh-address "$FRESH_ADDRESS" \
  --tail-calls "$SWAP_CALLS,$SHIELD_CALLS"
```

`unshield --non-interactive --yes` broadcasts after proving and simulation. There is no `--broadcast` flag and no `--next` flag: unshield already uses the next fresh account. To inspect fees without submission, use `unshield --dry-run`; to construct deposit calls, use `shield --prepare`. A swap should guarantee at least the chosen pool denominations, with its output available to the executing fresh account. Any surplus remains there.

`--expected-fresh-address` is optional. If supplied, unshield aborts before proving/signing/submission when its selected account differs. A mismatch does not inherently guarantee an EVM revert: arbitrary calldata can still succeed with a recipient address baked into an earlier quote, so use the explicit check when calls were built for a peeked address.

`receive` prints the next standard address that this profile has not handed out and that has no nonce, code, or ETH, then stores it. For a hardware wallet profile, the addresses are read from the device without a prompt. `--peek` prints the same address and writes nothing. A declined command and `unshield --dry-run` do not store a fresh address. `unshield` and `transfer --from tornado` store it before submission, then wait for the receipt.

Pool sync tries the Saga indexer when it is on (`https://saga.gordosoluciones.xyz` on mainnet, `https://saga.gordosoluciones.xyz/sepolia` on Sepolia) and finishes any remaining blocks with `eth_getLogs` on the active RPC. Each log request covers that RPC config's block range (500 by default), and the config's call interval is the pause between RPC requests. Other chains start with the indexer off and use the RPC only. `network indexer disable` turns it off and keeps the URL. Import, rescan, and balance read this profile's enabled Tornado pools on the chain. Balance reads a hardware wallet profile's notes without the device. Besides the ETH pools, mainnet includes DAI (100, 1,000, 10,000, 100,000), USDC (100, 1,000), USDT (100, 1,000), and WBTC (0.1, 1, 10); Sepolia includes DAI 100. USDC, USDT, DAI, and WBTC are defaults on mainnet, and DAI is a default on Sepolia. Every address vault is read for them unless the profile removes them.

## Global Args

```sh
--non-interactive, --porcelain # runs in non-interactive mode
--data-dir # runs with the specified data directory; env: EDW_DATA_DIR
-v, --verbose # logs more to stderr, repeatable: info, debug, trace
-q, --quiet # logs less to stderr, repeatable: errors only, then nothing
```

The data directory defaults to `~/.edw`, or `./.edw/` when there is no home directory. Earlier versions defaulted to `./.edw/` and read `DATA_DIR`; move that directory to `~/.edw`, or pass `--data-dir ./.edw`.

Logs go to stderr at `warn` by default. `RUST_LOG`, when set, takes precedence over `-v` and `-q`. The Ledger crates never log, since their debug output includes note signatures.

## Exit codes

| Code | Class | When |
|---|---|---|
| 0 | | the command succeeded, or a confirmation was declined at the prompt |
| 1 | `other` | any failure not listed below, including a value the wallet core rejects, such as an unknown profile name or an amount that is not a sum of pool denominations, an unreachable RPC endpoint or bundler, a transaction rejected on a hardware wallet, or a reverted transaction |
| 2 | `usage` | an argument the CLI rejects itself, such as a missing flag, a malformed address, or an unusable phrase file |
| 3 | `locked` | no session or password to open the wallet with, or a wrong password |

With `--non-interactive`, a failure prints one `edw/error` document on stdout instead of text on stderr. Argument errors that clap reports while parsing are always text, with code 2.

```json
{"kind":"edw/error","version":1,"class":"locked","message":"wallet is locked; run `edw unlock` or set EDW_DECRYPTION_PASSWORD"}
```
