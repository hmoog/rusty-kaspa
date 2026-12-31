use kaspa_consensus_core::{
    tx::{TransactionIndexType, TransactionOutpoint, UtxoEntry},
    utxo::{
        utxo_diff::{ImmutableUtxoDiff, UtxoDiff},
        utxo_view::UtxoView,
    },
};
use kaspa_database::prelude::DB;
use kaspa_database::prelude::StoreResultExt;
use kaspa_database::prelude::{BatchDbWriter, CachedDbAccess, DbWriter, DirectDbWriter};
use kaspa_database::prelude::{CachePolicy, DbDecode, StoreError, StoreResult};
use kaspa_hashes::Hash;
use rocksdb::{Direction, IteratorMode, PrefixRange, ReadOptions, WriteBatch};
use std::{error::Error, fmt::Display, sync::Arc};

type UtxoCollectionIterator<'a> = Box<dyn Iterator<Item = Result<(TransactionOutpoint, UtxoEntry), Box<dyn Error>>> + 'a>;

pub trait UtxoSetStoreReader {
    fn get(&self, outpoint: &TransactionOutpoint) -> Result<Arc<UtxoEntry>, StoreError>;
    fn seek_iterator(&self, from_outpoint: Option<TransactionOutpoint>, limit: usize, skip_first: bool) -> UtxoCollectionIterator<'_>;
}

pub trait UtxoSetStore: UtxoSetStoreReader {
    /// Updates the store according to the UTXO diff -- adding and deleting entries correspondingly.
    /// Note we define `self` as `mut` in order to require write access even though the compiler does not require it.
    /// This is because concurrent readers can interfere with cache consistency.
    fn write_diff(&mut self, utxo_diff: &UtxoDiff) -> Result<(), StoreError>;
    fn write_many(&mut self, utxos: &[(TransactionOutpoint, UtxoEntry)]) -> Result<(), StoreError>;
}

pub const UTXO_KEY_SIZE: usize = kaspa_hashes::HASH_SIZE + size_of::<TransactionIndexType>();

#[derive(Eq, Hash, PartialEq, Debug, Copy, Clone)]
pub(crate) struct UtxoKey([u8; UTXO_KEY_SIZE]);

impl AsRef<[u8]> for UtxoKey {
    fn as_ref(&self) -> &[u8] {
        // In every practical case a transaction output index needs at most 2 bytes, so the overall
        // DB key structure will be { prefix byte || TX ID (32 bytes) || TX INDEX (2) } = 35 bytes
        // which fit on the smallvec without requiring heap allocation (see key.rs)
        let rposition = self.0[kaspa_hashes::HASH_SIZE..].iter().rposition(|&v| v != 0).unwrap_or(0);
        &self.0[..=kaspa_hashes::HASH_SIZE + rposition]
    }
}

impl TryFrom<&[u8]> for UtxoKey {
    type Error = &'static str;

    fn try_from(slice: &[u8]) -> Result<Self, Self::Error> {
        if UTXO_KEY_SIZE < slice.len() {
            return Err("src slice is too large");
        }
        if slice.len() < kaspa_hashes::HASH_SIZE + 1 {
            return Err("src slice is too short");
        }
        // If the slice is shorter than HASH len + u32 len then we pad with zeros, effectively
        // implementing the inverse logic of `AsRef`.
        let mut bytes = [0; UTXO_KEY_SIZE];
        bytes[..slice.len()].copy_from_slice(slice);
        Ok(Self(bytes))
    }
}

impl Display for UtxoKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let outpoint: TransactionOutpoint = (*self).into();
        outpoint.fmt(f)
    }
}

impl From<TransactionOutpoint> for UtxoKey {
    fn from(outpoint: TransactionOutpoint) -> Self {
        let mut bytes = [0; UTXO_KEY_SIZE];
        bytes[..kaspa_hashes::HASH_SIZE].copy_from_slice(&outpoint.transaction_id.as_bytes());
        bytes[kaspa_hashes::HASH_SIZE..].copy_from_slice(&outpoint.index.to_le_bytes());
        Self(bytes)
    }
}

impl From<UtxoKey> for TransactionOutpoint {
    fn from(k: UtxoKey) -> Self {
        let transaction_id = Hash::from_slice(&k.0[..kaspa_hashes::HASH_SIZE]);
        let index = TransactionIndexType::from_le_bytes(
            <[u8; size_of::<TransactionIndexType>()]>::try_from(&k.0[kaspa_hashes::HASH_SIZE..]).expect("expecting index size"),
        );
        Self::new(transaction_id, index)
    }
}

/// A UTXO set. A store built [`with_static_addresses`](Self::with_static_addresses) also indexes the set by static
/// address: the index maps each address to the outpoint of the output that carries it. Every write to the set
/// updates the index from the entries written. `write_many`, `write_many_batch` and
/// `write_from_iterator_without_cache` add rows only, so they expect a set that holds none of the outpoints they write.
#[derive(Clone)]
pub struct DbUtxoSetStore {
    db: Arc<DB>,
    prefix: Vec<u8>,
    access: CachedDbAccess<UtxoKey, Arc<UtxoEntry>>,
    static_addresses: Option<CachedDbAccess<Hash, TransactionOutpoint>>,
}

impl DbUtxoSetStore {
    pub fn new(db: Arc<DB>, cache_policy: CachePolicy, prefix: Vec<u8>) -> Self {
        Self { db: Arc::clone(&db), access: CachedDbAccess::new(db, cache_policy, prefix.clone()), prefix, static_addresses: None }
    }

    /// Returns the store with an index of its set by static address, kept under `prefix`. Only a store with the
    /// index resolves a static address as a [`UtxoView`]; one without it panics when asked.
    pub fn with_static_addresses(mut self, cache_policy: CachePolicy, prefix: Vec<u8>) -> Self {
        self.static_addresses = Some(CachedDbAccess::new(Arc::clone(&self.db), cache_policy, prefix));
        self
    }

    pub fn clone_with_new_cache(&self, cache_policy: CachePolicy) -> Self {
        let store = Self::new(Arc::clone(&self.db), cache_policy, self.prefix.clone());
        match &self.static_addresses {
            Some(index) => store.with_static_addresses(cache_policy, index.prefix().to_vec()),
            None => store,
        }
    }

    /// See comment at [`UtxoSetStore::write_diff`]
    pub fn write_diff_batch(&mut self, batch: &mut WriteBatch, utxo_diff: &impl ImmutableUtxoDiff) -> Result<(), StoreError> {
        let mut writer = BatchDbWriter::new(batch);
        self.access.delete_many(&mut writer, &mut utxo_diff.removed().keys().map(|o| (*o).into()))?;
        self.access.write_many(&mut writer, &mut utxo_diff.added().iter().map(|(o, e)| ((*o).into(), Arc::new(e.clone()))))?;
        self.write_static_addresses_diff(&mut writer, utxo_diff)?;
        Ok(())
    }

    /// Moves each static address the diff touches to the output that carries it after the diff, if the store keeps
    /// the index.
    ///
    /// The address of a removed output is deleted unless an added output carries it, whose outpoint then replaces
    /// the one in its row.
    fn write_static_addresses_diff(&self, mut writer: impl DbWriter, utxo_diff: &impl ImmutableUtxoDiff) -> Result<(), StoreError> {
        let Some(index) = &self.static_addresses else { return Ok(()) };
        let (removed, added) = (utxo_diff.removed(), utxo_diff.added());
        let mut ended =
            removed.static_addresses().map(|(static_address, _)| static_address).filter(|a| added.resolve_static_address(a).is_none());
        index.delete_many(&mut writer, &mut ended)?;
        index.write_many(&mut writer, &mut added.static_addresses())?;
        Ok(())
    }

    pub fn iterator(&self) -> impl Iterator<Item = Result<(TransactionOutpoint, Arc<UtxoEntry>), Box<dyn Error>>> + '_ {
        self.access.iterator().map(|iter_result| match iter_result {
            Ok((key_bytes, utxo_entry)) => match UtxoKey::try_from(key_bytes.as_ref()) {
                Ok(utxo_key) => {
                    let outpoint: TransactionOutpoint = utxo_key.into();
                    Ok((outpoint, utxo_entry))
                }
                Err(e) => Err(e.into()),
            },
            Err(e) => Err(e),
        })
    }

    /// Scan by outpoint prefix, resuming strictly after the last full key of the previous batch.
    pub(crate) fn outpoint_range(
        &self,
        start_outpoint_prefix: Hash,
        end_outpoint_prefix: Option<Hash>,
        after: Option<TransactionOutpoint>,
    ) -> impl Iterator<Item = StoreResult<(TransactionOutpoint, UtxoEntry)>> + '_ {
        let mut start = self.prefix.clone();
        if let Some(outpoint) = after {
            start.extend_from_slice(UtxoKey::from(outpoint).as_ref());
            // Seeking past the exact key must still include longer keys with the same prefix.
            start.push(0);
        } else {
            start.extend_from_slice(&start_outpoint_prefix.as_bytes());
        }
        let mut opts = ReadOptions::default();
        if let Some(end_prefix) = end_outpoint_prefix {
            let mut end = self.prefix.clone();
            end.extend_from_slice(&end_prefix.as_bytes());
            opts.set_iterate_upper_bound(end);
        } else {
            opts.set_iterate_range(PrefixRange(self.prefix.as_slice()));
        }
        opts.fill_cache(false);
        let prefix_len = self.prefix.len();
        self.db.iterator_opt(IteratorMode::From(&start, Direction::Forward), opts).map(move |res| {
            let (key, entry) = res?;
            let outpoint = UtxoKey::try_from(&key[prefix_len..]).map_err(|e| StoreError::DataInconsistency(e.into()))?.into();
            Ok((outpoint, UtxoEntry::decode(&entry)?))
        })
    }

    /// Clear the store completely in DB and cache
    pub(crate) fn clear_batch(&mut self, batch: &mut WriteBatch) -> StoreResult<()> {
        if let Some(index) = &self.static_addresses {
            index.delete_all(BatchDbWriter::new(batch))?;
        }
        self.access.delete_all(BatchDbWriter::new(batch))
    }

    /// Commit verified records and their import checkpoint in the same batch.
    pub(crate) fn write_many_batch<'a>(
        &mut self,
        batch: &mut WriteBatch,
        records: impl Iterator<Item = &'a (TransactionOutpoint, UtxoEntry)> + Clone,
    ) -> StoreResult<()> {
        if let Some(index) = &self.static_addresses {
            let mut static_addresses = records.clone().filter_map(|(o, e)| e.static_address().map(|address| (address, *o)));
            index.write_many(&mut BatchDbWriter::new(batch), &mut static_addresses)?;
        }
        self.access.write_many(&mut BatchDbWriter::new(batch), &mut records.map(|(o, e)| ((*o).into(), Arc::new(e.clone()))))
    }

    pub fn clear(&mut self) -> Result<(), StoreError> {
        if let Some(index) = &self.static_addresses {
            index.delete_all(DirectDbWriter::new(&self.db))?;
        }
        self.access.delete_all(DirectDbWriter::new(&self.db))
    }

    /// Write directly from an iterator and do not cache any data. NOTE: this action also clears the cache
    pub fn write_from_iterator_without_cache(
        &mut self,
        utxos: impl IntoIterator<Item = (TransactionOutpoint, Arc<UtxoEntry>)>,
    ) -> Result<(), StoreError> {
        let mut writer = DirectDbWriter::new(&self.db);
        let mut static_addresses = Vec::new();
        let mut utxos = utxos.into_iter().map(|(o, e)| {
            static_addresses.extend(e.static_address().map(|address| (address, o)));
            (o.into(), e)
        });
        self.access.write_many_without_cache(&mut writer, &mut utxos)?;
        if let Some(index) = &self.static_addresses {
            index.write_many_without_cache(&mut writer, &mut static_addresses.into_iter())?;
        }
        Ok(())
    }
}

impl UtxoView for DbUtxoSetStore {
    fn get(&self, outpoint: &TransactionOutpoint) -> Option<UtxoEntry> {
        UtxoSetStoreReader::get(self, outpoint).map(|v| v.as_ref().clone()).optional().unwrap()
    }

    fn resolve_static_address(&self, static_address: &Hash) -> Option<TransactionOutpoint> {
        let index = self.static_addresses.as_ref().expect("the store indexes its set by static address");
        index.read(*static_address).optional().unwrap()
    }
}

impl UtxoSetStoreReader for DbUtxoSetStore {
    fn get(&self, outpoint: &TransactionOutpoint) -> Result<Arc<UtxoEntry>, StoreError> {
        self.access.read((*outpoint).into())
    }

    fn seek_iterator(&self, from_outpoint: Option<TransactionOutpoint>, limit: usize, skip_first: bool) -> UtxoCollectionIterator<'_> {
        let seek_key = from_outpoint.map(UtxoKey::from);
        Box::new(self.access.seek_iterator(None, seek_key, None, limit, skip_first).map(|res| {
            let (key, entry) = res?;
            let outpoint: TransactionOutpoint = UtxoKey::try_from(key.as_ref()).unwrap().into();
            Ok((outpoint, UtxoEntry::clone(&entry)))
        }))
    }
}

impl UtxoSetStore for DbUtxoSetStore {
    fn write_diff(&mut self, utxo_diff: &UtxoDiff) -> Result<(), StoreError> {
        let mut writer = DirectDbWriter::new(&self.db);
        self.access.delete_many(&mut writer, &mut utxo_diff.removed().keys().map(|o| (*o).into()))?;
        self.access.write_many(&mut writer, &mut utxo_diff.added().iter().map(|(o, e)| ((*o).into(), Arc::new(e.clone()))))?;
        self.write_static_addresses_diff(&mut writer, utxo_diff)?;
        Ok(())
    }

    fn write_many(&mut self, utxos: &[(TransactionOutpoint, UtxoEntry)]) -> Result<(), StoreError> {
        let mut writer = DirectDbWriter::new(&self.db);
        self.access.write_many(&mut writer, &mut utxos.iter().map(|(o, e)| ((*o).into(), Arc::new(e.clone()))))?;
        if let Some(index) = &self.static_addresses {
            index.write_many(&mut writer, &mut utxos.iter().filter_map(|(o, e)| e.static_address().map(|address| (address, *o))))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use itertools::Itertools;
    use kaspa_database::{create_temp_db, prelude::ConnBuilder, registry::DatabaseStorePrefixes};

    #[test]
    fn test_utxo_key_conversion() {
        let tx_id = 2345.into();
        [300u32, 1, u8::MAX as u32, u16::MAX as u32, u32::MAX - 10].into_iter().for_each(|index| {
            let outpoint = TransactionOutpoint::new(tx_id, index);
            let key: UtxoKey = outpoint.into();
            let bytes = key.as_ref().to_vec();
            assert_eq!(key, bytes.as_slice().try_into().unwrap());
            assert_eq!(outpoint, key.into());
            assert_eq!(key.0.to_vec(), tx_id.as_bytes().iter().copied().chain(index.to_le_bytes().iter().copied()).collect_vec());
        });
    }

    /// The index by static address follows the set through every way of writing to it.
    #[test]
    fn test_static_addresses_follow_the_set() {
        fn diff(added: Vec<(TransactionOutpoint, UtxoEntry)>, removed: Vec<(TransactionOutpoint, UtxoEntry)>) -> UtxoDiff {
            UtxoDiff::new(added.into_iter().collect(), removed.into_iter().collect())
        }

        let (_lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let mut store = DbUtxoSetStore::new(db.clone(), CachePolicy::Count(10), DatabaseStorePrefixes::VirtualUtxoset.into())
            .with_static_addresses(CachePolicy::Count(10), DatabaseStorePrefixes::VirtualUtxosetStaticAddresses.into());
        let address = Hash::from_u64_word(7);
        let outpoint = |index: u32| TransactionOutpoint::new(1.into(), index);
        let ordinary = UtxoEntry::new(10, Default::default(), 0, false, Some(address));
        let carrying = ordinary.clone().with_static_address(true);

        // A diff adds an output that carries the address, next to one that carries the covenant id as an ordinary one
        store.write_diff(&diff(vec![(outpoint(0), carrying.clone()), (outpoint(1), ordinary.clone())], vec![])).unwrap();
        assert_eq!(store.resolve_static_address(&address), Some(outpoint(0)));

        // A diff passes the address from one output to the next
        store.write_diff(&diff(vec![(outpoint(2), carrying.clone())], vec![(outpoint(0), carrying.clone())])).unwrap();
        assert_eq!(store.resolve_static_address(&address), Some(outpoint(2)));

        // A diff written as part of a batch ends the address
        let mut batch = WriteBatch::default();
        store.write_diff_batch(&mut batch, &diff(vec![], vec![(outpoint(2), carrying.clone())])).unwrap();
        db.write(batch).unwrap();
        assert_eq!(store.resolve_static_address(&address), None);

        // Entries are written by themselves
        store.write_many(&[(outpoint(3), carrying.clone())]).unwrap();
        assert_eq!(store.resolve_static_address(&address), Some(outpoint(3)));

        // So are they as part of a batch, in which the set is cleared first
        let mut batch = WriteBatch::default();
        store.clear_batch(&mut batch).unwrap();
        db.write(batch).unwrap();
        assert_eq!(store.resolve_static_address(&address), None);
        let mut batch = WriteBatch::default();
        store.write_many_batch(&mut batch, [(outpoint(6), carrying.clone()), (outpoint(7), ordinary.clone())].iter()).unwrap();
        db.write(batch).unwrap();
        assert_eq!(store.resolve_static_address(&address), Some(outpoint(6)));

        // Clearing the set clears the index, and an import of entries builds it
        store.clear().unwrap();
        assert_eq!(store.resolve_static_address(&address), None);
        store.write_from_iterator_without_cache([(outpoint(4), Arc::new(carrying)), (outpoint(5), Arc::new(ordinary))]).unwrap();
        assert_eq!(store.resolve_static_address(&address), Some(outpoint(4)));
    }
}
