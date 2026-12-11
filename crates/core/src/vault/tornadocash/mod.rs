use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, LazyLock},
};

use alloy_primitives::{Address, B256, U256};
use alloy_signer::Signer;
use alloy_sol_types::{SolCall, sol};
pub use amount::{
    AmountError, PoolSelection, SUPPORTED_ASSETS, cover_notes, denominations, deposit_pools,
    deposit_pools_for_asset, deposit_pools_for_asset_denominations,
    deposit_pools_for_asset_with_selection, deposit_pools_for_denominations,
    deposit_pools_with_selection, exact_notes, exact_notes_for_asset, format_amount, format_eth,
    parse_amount, parse_eth, parse_wei, resolve_asset, withdrawal_notes,
};
pub use kohaku_tornadocash::{Asset, Pool};
use kohaku_tornadocash::{
    Deposit, Note, Withdrawal, WithdrawalError,
    event::SyncEvent,
    merkle_tree::{MerkleProof, MerkleTree, MerkleTreeExt},
};
use kohaku_tornadocash_circuit::CircuitArtifacts;
use kohaku_tornadocash_keychain::{Keychain, KeychainError, recover};
use kohaku_tornadocash_syncer::{DynSyncer, Syncer};
use tokio::sync::Mutex;
pub use userop::{
    IncludedWithdrawal, PaymasterWithdrawal, PaymasterWithdrawalRequest, QuotedWithdrawal,
    UserOpError, WithdrawalCost, quote_paymaster_withdrawal,
};

use crate::{
    asset::AssetId,
    call::Call,
    database::{Database, scoped::ScopedDatabase},
    network::NetworkEndpoint,
    vault::{
        Balance, Vault, VaultError, VaultId, Visibility,
        tornadocash::{
            db::{NoteRecord, PoolDb, TornadoVaultDb},
            syncer::{ChainedSyncer, NetworkEndpointSyncer},
        },
    },
};

mod amount;
mod db;
mod estimation;
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod reservation_tests;
mod syncer;
mod userop;
#[cfg(test)]
mod userop_tests;

sol!(
    contract Erc20 {
        function approve(address spender, uint256 amount) external returns (bool);
        function balanceOf(address owner) external view returns (uint256);
    }
);

static CIRCUIT: LazyLock<Result<CircuitArtifacts, String>> = LazyLock::new(|| {
    let compressed = include_bytes!("../../../data/tornado-artifacts.bin.br");
    let mut bytes = Vec::new();
    brotli::BrotliDecompress(&mut &compressed[..], &mut bytes)
        .map_err(|error| error.to_string())?;
    CircuitArtifacts::from_bytes(&bytes).map_err(|error| error.to_string())
});

/// `TornadoVault` stores assets as Tornado Cash notes derived from its signer.
///
/// Each deposit creates one note in a single pool, and each withdrawal spends one note. Choosing
/// which pools to deposit to and which notes to withdraw is left to the caller.
pub struct TornadoVault<S: Signer + Send + Sync> {
    store: TornadoNoteStore,
    address: Address,
    keychain: Keychain<S>,
}

/// The notes a Tornado vault has recorded, with the pool events that update them.
///
/// Reading and syncing need no signer. Deriving a note, to deposit or spend it, is left to
/// [`TornadoVault`].
pub struct TornadoNoteStore {
    selection: PoolSelection,
    trees_cache: Mutex<HashMap<Pool, MerkleTree>>,
    provider: Arc<dyn NetworkEndpoint>,
    syncer: DynSyncer,
    db: Arc<dyn Database>,
}

/// A note held by the vault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TornadoNote {
    pub pool: Pool,
    pub nonce: u64,
    /// The note's leaf in the pool's merkle tree, or `None` until its deposit is mined.
    pub leaf_index: Option<u32>,
    pub spent: bool,
}

/// Public metadata and ordered calls for a durably reserved deposit. No spending secrets.
#[derive(Clone, Debug)]
pub struct PreparedDeposit {
    pub pool: Pool,
    pub nonce: u64,
    pub commitment: B256,
    pub calls: Vec<Call>,
}

/// One unspent note, in the shape a balance readout can sum and print.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnspentNote {
    pub asset: AssetId,
    pub symbol: String,
    pub decimals: u8,
    pub token: Option<Address>,
    pub amount_wei: U256,
    pub pending: bool,
    pub pool_id: String,
}

enum DepositError {
    Unsigned(TornadoVaultError),
    Other(TornadoVaultError),
}

/// A kohaku-rs keychain error, shown without the prefix it puts on a signer failure.
#[derive(Debug)]
pub struct KeychainFailure(KeychainError);

#[derive(Debug, thiserror::Error)]
pub enum TornadoVaultError {
    #[error(transparent)]
    Amount(#[from] AmountError),
    #[error("extended pool {0} is disabled")]
    ExtendedDisabled(String),
    #[error("database error: {0}")]
    Database(#[from] db::TornadoVaultDbError),
    #[error("provider error: {0}")]
    Provider(#[from] crate::network::NetworkEndpointError),
    #[error("syncer error: {0}")]
    Syncer(#[from] kohaku_tornadocash_syncer::SyncerError),
    #[error(transparent)]
    Keychain(KeychainFailure),
    #[error("withdrawal error: {0}")]
    Withdrawal(#[from] WithdrawalError),
    #[error("circuit artifacts error: {0}")]
    Circuit(String),
    #[error("invalid ERC-20 balance response: {0}")]
    TokenBalance(String),
    #[error("merkle tree error: {0}")]
    MerkleTree(String),
    #[error("Tornado keychain nonce exhausted")]
    NonceExhausted,
    #[error("note {0} has not been mined")]
    NoteNotMined(u64),
    #[error("note {0} has already been spent")]
    NoteSpent(u64),
    #[error("no pools for asset {0:?}")]
    UnsupportedAsset(AssetId),
    #[error("unsupported vault id: {0:?}")]
    UnsupportedVaultId(VaultId),
}

impl From<KeychainError> for TornadoVaultError {
    fn from(error: KeychainError) -> Self {
        Self::Keychain(KeychainFailure(error))
    }
}

impl KeychainFailure {
    /// The signer's own error for a signer failure, since kohaku-rs's message only prefixes it.
    fn shown(&self) -> &(dyn std::error::Error + 'static) {
        match &self.0 {
            KeychainError::Signer(error) => error,
            error => error,
        }
    }
}

impl fmt::Display for KeychainFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.shown(), f)
    }
}

impl std::error::Error for KeychainFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.shown().source()
    }
}

impl<E: Into<TornadoVaultError>> From<E> for DepositError {
    fn from(error: E) -> Self {
        Self::Other(error.into())
    }
}

impl<S: Signer + Send + Sync> TornadoVault<S> {
    /// A vault whose notes come from `signer`. Pools sync from `indexer_url` when it is set,
    /// then the endpoint.
    ///
    /// # Errors
    /// Returns an error if the Saga client cannot be obtained.
    pub fn open(
        signer: S,
        db: Arc<dyn Database>,
        endpoint: Arc<dyn NetworkEndpoint>,
        indexer_url: Option<&str>,
    ) -> Result<Self, TornadoVaultError> {
        let syncer = ChainedSyncer::tornado(endpoint.clone(), indexer_url)?;
        Ok(Self::with_syncer(
            signer,
            db,
            endpoint,
            DynSyncer::new(syncer),
        ))
    }

    pub fn new(signer: S, db: Arc<dyn Database>, provider: Arc<dyn NetworkEndpoint>) -> Self {
        let syncer = DynSyncer::new(NetworkEndpointSyncer::new(provider.clone()));
        Self::with_syncer(signer, db, provider, syncer)
    }

    /// `syncer` replaces the endpoint log syncer, for a chain that can read a CDN first.
    #[must_use]
    pub fn with_syncer(
        signer: S,
        db: Arc<dyn Database>,
        provider: Arc<dyn NetworkEndpoint>,
        syncer: DynSyncer,
    ) -> Self {
        Self {
            store: TornadoNoteStore::with_syncer(db, provider, syncer),
            address: signer.address(),
            keychain: Keychain::new(signer),
        }
    }

    /// Recovers all notes derived from the vault's signer for the given pools.
    ///
    /// Keeps local reservations, including unbroadcast deposits. Recovery never rewinds the
    /// nonce counter. `gap_limit` recovery defaults apply only when discovering unknown notes.
    pub async fn recover(&self, pools: &[Pool]) -> Result<(), TornadoVaultError> {
        self.recover_with_gap(pools, None).await
    }

    /// Recovers with an explicit discovery gap for seed-only restores after abandoned preparations.
    pub async fn recover_with_gap(
        &self,
        pools: &[Pool],
        gap_limit: Option<u64>,
    ) -> Result<(), TornadoVaultError> {
        self.recover_with_gap_and_progress(pools, gap_limit, |_, _, _| {})
            .await
    }

    async fn recover_with_gap_and_progress(
        &self,
        pools: &[Pool],
        gap_limit: Option<u64>,
        mut progress: impl FnMut(usize, usize, &Pool),
    ) -> Result<(), TornadoVaultError> {
        for pool in pools {
            self.store.check_pool(pool)?;
        }
        let _guard = self.store.operation_lock().await?;
        self.store.track(pools).await?;
        let end = self.store.provider.block_height().await?.saturating_add(1);
        for (index, pool) in pools.iter().enumerate() {
            progress(index + 1, pools.len(), pool);
            self.store.sync_pool(pool, end).await?;
        }

        let mut snapshots = Vec::new();
        for pool in pools {
            snapshots.extend(self.store.pool_db(pool).snapshots().await?);
        }
        let recovered = recover(&self.keychain, &snapshots, gap_limit).await?;
        // Publish the recovered high-water mark before writing recovered records, so an
        // interrupted rescan cannot leave newly discovered notes ahead of the counter.
        let recovered_next = recovered
            .iter()
            .map(|found| {
                found
                    .nonce
                    .checked_add(1)
                    .ok_or(TornadoVaultError::NonceExhausted)
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .max()
            .unwrap_or(0);
        let stored_next = self.store.db.next_nonce().await?;
        self.store
            .db
            .put_next_nonce(recovered_next.max(stored_next))
            .await?;

        for pool in pools {
            let mut notes = self.store.pool_db(pool).notes().await?;
            for found in recovered.iter().filter(|found| found.pool == *pool) {
                let note = self.derive_note(found.nonce, pool).await?;
                let record = NoteRecord {
                    nonce: found.nonce,
                    leaf_index: Some(found.deposit.leaf_index),
                    spent: found.withdrawal.is_some(),
                    commitment: note.commitment(),
                    nullifier_hash: note.nullifier_hash(),
                };
                if let Some(existing) = notes
                    .iter_mut()
                    .find(|existing| existing.commitment == record.commitment)
                {
                    *existing = record;
                } else {
                    notes.push(record);
                }
            }
            self.store.pool_db(pool).put_notes(&notes).await?;
        }

        Ok(())
    }

    /// Recovers notes in every known pool on the vault's current chain.
    ///
    /// Nonces are shared across pools. Scanning stops after 20 consecutive nonces with no
    /// deposit in any pool. Returns how many unspent notes were stored.
    pub async fn recover_chain(&self) -> Result<usize, TornadoVaultError> {
        self.recover_chain_with_gap(None).await
    }

    /// Discovers chain notes with an optional consecutive-unused-nonce limit.
    pub async fn recover_chain_with_gap(
        &self,
        gap_limit: Option<u64>,
    ) -> Result<usize, TornadoVaultError> {
        self.recover_chain_with_gap_and_progress(gap_limit, |_, _, _| {})
            .await
    }

    pub async fn recover_chain_with_gap_and_progress(
        &self,
        gap_limit: Option<u64>,
        progress: impl FnMut(usize, usize, &Pool),
    ) -> Result<usize, TornadoVaultError> {
        let chain_id = self.store.provider.network_id().await?;
        let pools: Vec<Pool> = Pool::POOLS
            .iter()
            .filter(|pool| pool.chain_id == chain_id && self.store.selection.includes(pool))
            .cloned()
            .collect();
        self.recover_with_gap_and_progress(&pools, gap_limit, progress)
            .await?;
        let notes = self.store.pool_notes(&pools).await?;
        Ok(notes
            .iter()
            .filter(|note| !note.spent && note.leaf_index.is_some())
            .count())
    }

    /// Returns the calls that deposit one new note into `pool`.
    ///
    /// ERC-20 deposits are preceded by an approval for the pool's denomination. The pool is
    /// tracked from then on.
    pub async fn deposit(&self, pool: &Pool) -> Result<Vec<Call>, TornadoVaultError> {
        let deposits = self.prepare_deposits(std::slice::from_ref(pool)).await?;
        Ok(deposits
            .into_iter()
            .flat_map(|deposit| deposit.calls)
            .collect())
    }

    /// Reserves nonces, records pending notes, and returns calls without checking balances or
    /// broadcasting. Nonces are persisted before derivation. A failed note signature gives back
    /// every nonce and pending note of the call; any other partial failure consumes reservations
    /// but exposes no calldata.
    ///
    /// A nonce whose note the synced pool events already hold is recorded as a found note and
    /// skipped, at the cost of one more signature. Deposits newer than the last sync are not seen,
    /// so callers sync `pools` first.
    pub async fn prepare_deposits(
        &self,
        pools: &[Pool],
    ) -> Result<Vec<PreparedDeposit>, TornadoVaultError> {
        for pool in pools {
            self.store.check_pool(pool)?;
        }
        let _guard = self.store.operation_lock().await?;
        self.store.track(pools).await?;
        let mut deposits = Vec::with_capacity(pools.len());
        for pool in pools {
            match self.deposit_note(pool).await {
                Ok(deposit) => deposits.push(deposit),
                Err(DepositError::Unsigned(error)) => {
                    self.release(&deposits).await?;
                    return Err(error);
                }
                Err(DepositError::Other(error)) => return Err(error),
            }
        }
        Ok(deposits)
    }

    /// Returns the call that withdraws `note` to `to`.
    ///
    /// Withdrawing several notes to the same recipient links them on-chain.
    pub async fn withdraw(
        &self,
        note: &TornadoNote,
        to: &VaultId,
    ) -> Result<Call, TornadoVaultError> {
        #[expect(irrefutable_let_patterns)]
        let VaultId::Address(recipient) = to else {
            return Err(TornadoVaultError::UnsupportedVaultId(to.clone()));
        };
        let (withdrawal, proof) = self.withdrawal_inputs(note, *recipient).await?;
        let proven = withdrawal.prove(&proof, circuit()?, &mut rand::rng())?;
        let call = proven.call();
        Ok(Call::new(call.target, call.input, call.value))
    }

    /// The unproven withdrawal of `note` to `recipient`, and the merkle proof it commits to.
    ///
    /// Syncs the pool first, so the proof is against a root still in the pool's on-chain history.
    /// The caller proves it, which is what a paymaster user operation does for its sponsoring note.
    pub async fn withdrawal_inputs(
        &self,
        note: &TornadoNote,
        recipient: Address,
    ) -> Result<(Withdrawal, MerkleProof), TornadoVaultError> {
        self.store.check_pool(&note.pool)?;
        if note.spent {
            return Err(TornadoVaultError::NoteSpent(note.nonce));
        }
        let Some(leaf_index) = note.leaf_index else {
            return Err(TornadoVaultError::NoteNotMined(note.nonce));
        };

        self.store.sync(std::slice::from_ref(&note.pool)).await?;
        let derived = self.derive_note(note.nonce, &note.pool).await?;
        let proof = self.store.merkle_proof(&note.pool, leaf_index).await?;
        Ok((Withdrawal::new(&note.pool, derived, recipient), proof))
    }

    /// Reserves the next nonce whose note `pool` does not already hold and returns the call that
    /// deposits it. On a failed signature the counter is left at the nonce that failed.
    async fn deposit_note(&self, pool: &Pool) -> Result<PreparedDeposit, DepositError> {
        let pool_db = self.store.pool_db(pool);
        let snapshots = pool_db.snapshots().await?;
        let (nonce, note) = loop {
            //? Reserve the nonce before deriving the note to avoid re-using a nonce.
            let nonce = self.store.db.next_nonce().await?;
            self.store
                .db
                .put_next_nonce(
                    nonce
                        .checked_add(1)
                        .ok_or(TornadoVaultError::NonceExhausted)?,
                )
                .await?;
            let note = match self.derive_note(nonce, pool).await {
                Ok(note) => note,
                Err(error) => {
                    self.store.db.put_next_nonce(nonce).await?;
                    return Err(DepositError::Unsigned(error));
                }
            };

            let mut record = NoteRecord {
                nonce,
                commitment: note.commitment(),
                nullifier_hash: note.nullifier_hash(),
                leaf_index: None,
                spent: false,
            };
            for snapshot in &snapshots {
                apply_events(std::slice::from_mut(&mut record), snapshot.events());
            }
            let found = record.leaf_index.is_some();
            let mut notes = pool_db.notes().await?;
            match notes
                .iter_mut()
                .find(|existing| existing.commitment == record.commitment)
            {
                Some(existing) => *existing = record,
                None => notes.push(record),
            }
            pool_db.put_notes(&notes).await?;
            if !found {
                break (nonce, note);
            }
            eprintln!("Note {nonce} is already on chain; using the next nonce.");
        };

        let commitment = note.commitment().into();
        let deposit = Deposit::new(pool, note);
        let mut calls: Vec<Call> = approval(pool).into_iter().collect();
        let call = deposit.call();
        calls.push(Call::new(call.target, call.input, call.value));
        Ok(PreparedDeposit {
            pool: pool.clone(),
            nonce,
            commitment,
            calls,
        })
    }

    /// Forgets `deposits` that were never sent and rewinds the nonce counter to the first of them.
    ///
    /// Pass every deposit of the latest [`Self::prepare_deposits`] call, before preparing more.
    pub async fn release_unsent(
        &self,
        deposits: &[PreparedDeposit],
    ) -> Result<(), TornadoVaultError> {
        let _guard = self.store.operation_lock().await?;
        self.release(deposits).await
    }

    /// Forgets the pending `deposits` and rewinds the nonce counter to the first of them.
    async fn release(&self, deposits: &[PreparedDeposit]) -> Result<(), TornadoVaultError> {
        for deposit in deposits {
            let pool_db = self.store.pool_db(&deposit.pool);
            let mut notes = pool_db.notes().await?;
            notes.retain(|note| note.nonce != deposit.nonce);
            pool_db.put_notes(&notes).await?;
        }
        if let Some(first) = deposits.first() {
            self.store.db.put_next_nonce(first.nonce).await?;
        }
        Ok(())
    }

    async fn derive_note(&self, nonce: u64, pool: &Pool) -> Result<Note, TornadoVaultError> {
        Ok(self.keychain.note(nonce, pool).await?.note)
    }

    #[must_use]
    pub fn with_pool_selection(mut self, selection: PoolSelection) -> Self {
        self.store = self.store.with_pool_selection(selection);
        self
    }

    /// The vault's notes, which can be read and synced without its signer.
    pub fn store(&self) -> &TornadoNoteStore {
        &self.store
    }
}

#[async_trait::async_trait]
impl<S: Signer + Send + Sync> Vault for TornadoVault<S> {
    fn tag(&self) -> &'static str {
        "tornado"
    }

    fn id(&self) -> VaultId {
        VaultId::Address(self.address)
    }

    fn visibility(&self) -> Visibility {
        Visibility::Private
    }

    async fn balance(&self, asset: &AssetId) -> Result<Balance, VaultError> {
        let _guard = self.store.operation_lock().await?;
        let pools = self.store.tracked_pools(asset).await?;
        self.store.sync_unlocked(&pools).await?;

        let notes = self.store.pool_notes(&pools).await?;
        Ok(note_balance(&notes))
    }
}

impl TornadoNoteStore {
    /// A store whose pools sync from `indexer_url` when it is set, then the endpoint.
    ///
    /// # Errors
    /// Returns an error if the Saga client cannot be obtained.
    pub fn open(
        db: Arc<dyn Database>,
        endpoint: Arc<dyn NetworkEndpoint>,
        indexer_url: Option<&str>,
    ) -> Result<Self, TornadoVaultError> {
        let syncer = ChainedSyncer::tornado(endpoint.clone(), indexer_url)?;
        Ok(Self::with_syncer(db, endpoint, DynSyncer::new(syncer)))
    }

    fn with_syncer(
        db: Arc<dyn Database>,
        provider: Arc<dyn NetworkEndpoint>,
        syncer: DynSyncer,
    ) -> Self {
        Self {
            selection: PoolSelection::default(),
            trees_cache: Mutex::new(HashMap::new()),
            provider,
            syncer,
            db,
        }
    }

    pub async fn deposit_pools(&self, amount: U256) -> Result<Vec<Pool>, TornadoVaultError> {
        Ok(deposit_pools_with_selection(
            amount,
            self.provider.network_id().await?,
            self.selection,
        )?)
    }

    pub async fn deposit_pools_for_asset(
        &self,
        amount: U256,
        asset: &Asset,
    ) -> Result<Vec<Pool>, TornadoVaultError> {
        Ok(deposit_pools_for_asset_with_selection(
            amount,
            self.provider.network_id().await?,
            asset,
            self.selection,
        )?)
    }

    pub async fn deposit_pools_for_denominations(
        &self,
        denominations: &[U256],
    ) -> Result<Vec<Pool>, TornadoVaultError> {
        Ok(deposit_pools_for_denominations(
            denominations,
            self.provider.network_id().await?,
            self.selection,
        )?)
    }

    pub async fn deposit_pools_for_asset_denominations(
        &self,
        denominations: &[U256],
        asset: &Asset,
    ) -> Result<Vec<Pool>, TornadoVaultError> {
        Ok(deposit_pools_for_asset_denominations(
            denominations,
            self.provider.network_id().await?,
            asset,
            self.selection,
        )?)
    }

    async fn operation_lock(&self) -> Result<crate::database::DatabaseGuard, TornadoVaultError> {
        Ok(self
            .db
            .lock()
            .await
            .map_err(db::TornadoVaultDbError::from)?)
    }

    #[must_use]
    pub fn with_pool_selection(mut self, selection: PoolSelection) -> Self {
        self.selection = selection;
        self
    }

    fn check_pool(&self, pool: &Pool) -> Result<(), TornadoVaultError> {
        if !self.selection.includes(pool) {
            return Err(TornadoVaultError::ExtendedDisabled(pool.id()));
        }
        Ok(())
    }

    /// Syncs the given pools' events up to the latest block, updating the vault's notes.
    pub async fn sync(&self, pools: &[Pool]) -> Result<(), TornadoVaultError> {
        for pool in pools {
            self.check_pool(pool)?;
        }
        let _guard = self.operation_lock().await?;
        self.sync_unlocked(pools).await
    }

    async fn sync_unlocked(&self, pools: &[Pool]) -> Result<(), TornadoVaultError> {
        //? `block_height` is inclusive, sync ranges are half-open.
        let end = self.provider.block_height().await?.saturating_add(1);

        for pool in pools {
            self.sync_pool(pool, end).await?;
        }

        Ok(())
    }

    /// Returns a list of every note derived from the vault's signer.
    ///
    /// Syncs the tracked pools on the current network. Returns pending, mined,
    /// and spent notes.
    pub async fn notes(&self) -> Result<Vec<TornadoNote>, TornadoVaultError> {
        let _guard = self.operation_lock().await?;
        let chain_id = self.provider.network_id().await?;
        let pools: Vec<Pool> = self
            .db
            .tracked_pools()
            .await?
            .into_iter()
            .filter(|pool| pool.chain_id == chain_id && self.selection.includes(pool))
            .collect();

        self.sync_unlocked(&pools).await?;
        self.pool_notes(&pools).await
    }

    /// Forgets unmined deposits after syncing tracked pools. Nonces are never reused.
    pub async fn clear_pending(
        &self,
        nonce: Option<u64>,
    ) -> Result<Vec<TornadoNote>, TornadoVaultError> {
        let _guard = self.operation_lock().await?;
        let chain_id = self.provider.network_id().await?;
        let pools: Vec<Pool> = self
            .db
            .tracked_pools()
            .await?
            .into_iter()
            .filter(|pool| pool.chain_id == chain_id)
            .collect();
        let end = self.provider.block_height().await?.saturating_add(1);
        for pool in &pools {
            self.sync_pool(pool, end).await?;
        }
        let mut cleared = Vec::new();
        for pool in &pools {
            let db = self.pool_db(pool);
            let mut records = db.notes().await?;
            records.retain(|record| {
                if record.leaf_index.is_some()
                    || record.spent
                    || nonce.is_some_and(|n| n != record.nonce)
                {
                    return true;
                }
                cleared.push(TornadoNote {
                    pool: pool.clone(),
                    nonce: record.nonce,
                    leaf_index: None,
                    spent: false,
                });
                false
            });
            db.put_notes(&records).await?;
        }
        Ok(cleared)
    }

    /// The current network's pools for `asset`, largest denomination first.
    async fn pools(&self, asset: &AssetId) -> Result<Vec<Pool>, TornadoVaultError> {
        let chain_id = self.provider.network_id().await?;
        let mut pools: Vec<Pool> = Pool::POOLS
            .iter()
            .filter(|pool| pool.chain_id == chain_id && is_eq(pool, asset))
            .cloned()
            .collect();

        if pools.is_empty() {
            return Err(TornadoVaultError::UnsupportedAsset(asset.clone()));
        }
        pools.sort_by_key(|pool| std::cmp::Reverse(pool.amount_wei));
        Ok(pools)
    }

    /// The tracked pools for `asset`, largest denomination first.
    async fn tracked_pools(&self, asset: &AssetId) -> Result<Vec<Pool>, TornadoVaultError> {
        let tracked = self.db.tracked_pools().await?;
        let pools = self.pools(asset).await?;
        Ok(pools
            .into_iter()
            .filter(|pool| tracked.contains(pool))
            .collect())
    }

    /// Adds `pools` to the tracked pools.
    async fn track(&self, pools: &[Pool]) -> Result<(), TornadoVaultError> {
        let mut tracked = self.db.tracked_pools().await?;
        let known = tracked.len();
        for pool in pools {
            if !tracked.contains(pool) {
                tracked.push(pool.clone());
            }
        }
        if tracked.len() > known {
            self.db.put_tracked_pools(&tracked).await?;
        }
        Ok(())
    }

    async fn sync_pool(&self, pool: &Pool, end: u64) -> Result<(), TornadoVaultError> {
        let pool_db = self.pool_db(pool);
        let start = pool_db.latest_block().await?.unwrap_or(pool.deployed_block);

        let pools = std::slice::from_ref(pool);
        let snapshot = self.syncer.sync_range(pools, start, end).await?.remove(0);
        pool_db.put_snapshot(&snapshot).await?;

        // Another process may have advanced snapshots since this vault last built its tree.
        self.trees_cache.lock().await.remove(pool);

        let mut notes = pool_db.notes().await?;
        apply_events(&mut notes, snapshot.events());
        pool_db.put_notes(&notes).await?;

        //? Last, so a sync interrupted before here is redone from the same block. Every step
        //? above is safe to repeat.
        pool_db.commit_snapshot(&snapshot).await?;
        Ok(())
    }

    async fn pool_notes(&self, pools: &[Pool]) -> Result<Vec<TornadoNote>, TornadoVaultError> {
        let mut notes = Vec::new();
        for pool in pools {
            let records = self.pool_db(pool).notes().await?;
            notes.extend(records.into_iter().map(|record| TornadoNote {
                pool: pool.clone(),
                nonce: record.nonce,
                leaf_index: record.leaf_index,
                spent: record.spent,
            }));
        }
        Ok(notes)
    }

    async fn merkle_proof(
        &self,
        pool: &Pool,
        leaf_index: u32,
    ) -> Result<MerkleProof, TornadoVaultError> {
        let mut trees = self.trees_cache.lock().await;
        if !trees.contains_key(pool) {
            let tree = self.build_tree(pool).await?;
            trees.insert(pool.clone(), tree);
        }

        trees[pool]
            .proof(leaf_index as usize)
            .map_err(|e| TornadoVaultError::MerkleTree(e.to_string()))
    }

    async fn build_tree(&self, pool: &Pool) -> Result<MerkleTree, TornadoVaultError> {
        let mut tree = MerkleTree::new();
        for snapshot in self.pool_db(pool).snapshots().await? {
            tree.splice_events(&snapshot)
                .map_err(|e| TornadoVaultError::MerkleTree(e.to_string()))?;
        }
        Ok(tree)
    }

    fn pool_db(&self, pool: &Pool) -> ScopedDatabase {
        ScopedDatabase::new(self.db.clone(), pool.id().as_bytes())
    }
}

impl From<TornadoVaultError> for VaultError {
    fn from(err: TornadoVaultError) -> Self {
        VaultError::Other(Box::new(err))
    }
}

/// Marks notes deposited or spent by `events`.
fn apply_events(notes: &mut [NoteRecord], events: &[SyncEvent]) {
    for event in events {
        match event {
            SyncEvent::Deposit(deposit) => notes
                .iter_mut()
                .filter(|note| note.commitment == deposit.commitment)
                .for_each(|note| note.leaf_index = Some(deposit.leaf_index)),
            SyncEvent::Withdrawal(withdrawal) => notes
                .iter_mut()
                .filter(|note| note.nullifier_hash == withdrawal.nullifier_hash)
                .for_each(|note| note.spent = true),
        }
    }
}

/// The approval that lets `pool` pull one deposit, or `None` for a native pool.
fn approval(pool: &Pool) -> Option<Call> {
    let Asset::Erc20 { address, .. } = &pool.asset else {
        return None;
    };

    let amount = U256::from(pool.amount_wei);
    let data = Erc20::approveCall::new((pool.address, amount))
        .abi_encode()
        .into();
    Some(Call::new(*address, data, U256::ZERO))
}

fn circuit() -> Result<&'static CircuitArtifacts, TornadoVaultError> {
    CIRCUIT
        .as_ref()
        .map_err(|error| TornadoVaultError::Circuit(error.clone()))
}

fn is_eq(pool: &Pool, asset: &AssetId) -> bool {
    match (&pool.asset, asset) {
        (Asset::Native { .. }, AssetId::Native) => true,
        (
            Asset::Erc20 {
                address: pool_address,
                ..
            },
            AssetId::Erc20(asset_address),
        ) => pool_address == asset_address,
        _ => false,
    }
}

/// Mined unspent notes are spendable. Unmined unspent notes are pending. Spent notes add nothing.
fn note_balance(notes: &[TornadoNote]) -> Balance {
    let mut balance = Balance::default();
    for note in notes.iter().filter(|note| !note.spent) {
        let amount = U256::from(note.pool.amount_wei);
        if note.leaf_index.is_some() {
            balance.spendable = balance.spendable.saturating_add(amount);
        } else {
            balance.pending = balance.pending.saturating_add(amount);
        }
    }
    balance
}

/// The unspent notes, mined and still waiting to be mined.
#[must_use]
pub fn unspent_holdings(notes: &[TornadoNote]) -> Vec<UnspentNote> {
    notes
        .iter()
        .filter(|note| !note.spent)
        .map(|note| {
            let (asset, token) = match &note.pool.asset {
                Asset::Native { .. } => (AssetId::Native, None),
                Asset::Erc20 { address, .. } => (AssetId::Erc20(*address), Some(*address)),
            };
            UnspentNote {
                asset,
                symbol: note.pool.symbol().to_string(),
                decimals: note.pool.asset.decimals(),
                token,
                amount_wei: U256::from(note.pool.amount_wei),
                pending: note.leaf_index.is_none(),
                pool_id: note.pool.id(),
            }
        })
        .collect()
}

/// Reads an ERC-20 balance through the configured endpoint.
pub async fn token_balance(
    endpoint: &dyn NetworkEndpoint,
    token: Address,
    owner: Address,
) -> Result<U256, TornadoVaultError> {
    let data = Erc20::balanceOfCall::new((owner,)).abi_encode();
    let result = endpoint
        .call(
            alloy_rpc_types_eth::TransactionRequest::default()
                .to(token)
                .input(data.into()),
        )
        .await?;
    Erc20::balanceOfCall::abi_decode_returns(&result)
        .map_err(|error| TornadoVaultError::TokenBalance(error.to_string()))
}

/// ERC-20 contract address, or `None` for a native asset.
#[must_use]
pub fn token_address(asset: &Asset) -> Option<Address> {
    match asset {
        Asset::Erc20 { address, .. } => Some(*address),
        Asset::Native { .. } => None,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use alloy_primitives::address;

    use super::*;

    fn note(pool: Pool, leaf_index: Option<u32>, spent: bool) -> TornadoNote {
        TornadoNote {
            pool,
            nonce: 0,
            leaf_index,
            spent,
        }
    }

    #[test]
    fn a_signer_failure_shows_the_signer_message_and_keeps_its_cause() {
        let signing = crate::signer::ledger::LedgerAccountError::Signing(
            alloy_signer::Error::other("hidapi error"),
        );
        let error =
            TornadoVaultError::from(KeychainError::from(alloy_signer::Error::other(signing)));

        assert_eq!(error.to_string(), "the Ledger did not sign");
        assert_eq!(
            std::error::Error::source(&error).map(ToString::to_string),
            Some("hidapi error".to_string())
        );
    }

    #[test]
    fn unmined_unspent_notes_are_pending_and_spent_notes_are_ignored() {
        let notes = [
            note(Pool::ETHEREUM_ETHER_01, Some(1), false),
            note(Pool::ETHEREUM_ETHER_1, None, false),
            note(Pool::ETHEREUM_ETHER_10, Some(2), true),
        ];
        let balance = note_balance(&notes);
        assert_eq!(
            balance.spendable,
            U256::from(Pool::ETHEREUM_ETHER_01.amount_wei)
        );
        assert_eq!(
            balance.pending,
            U256::from(Pool::ETHEREUM_ETHER_1.amount_wei)
        );

        let holdings = unspent_holdings(&notes);
        assert_eq!(holdings.len(), 2);
        assert_eq!(holdings[0].asset, AssetId::Native);
        assert!(!holdings[0].pending);
        assert_eq!(holdings[0].pool_id, Pool::ETHEREUM_ETHER_01.id());
        assert!(holdings[1].pending);

        let dai_address = address!("0x6B175474E89094C44Da98b954EedeAC495271d0F");
        let dai = unspent_holdings(&[note(Pool::ETHEREUM_DAI_100, Some(0), false)]);
        assert_eq!(dai[0].asset, AssetId::Erc20(dai_address));
        assert_eq!(dai[0].symbol, "dai");
        assert_eq!(dai[0].token, Some(dai_address));
    }
}
