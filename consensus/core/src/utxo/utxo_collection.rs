use super::utxo_view::UtxoView;
use crate::HashMap;
use crate::tx::*;
use core::ops::Deref;
use kaspa_hashes::Hash;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub type UtxoCollection = HashMap<TransactionOutpoint, UtxoEntry>;

/// A UTXO collection that also finds the entry that carries a unique covenant id.
///
/// The entries are read as those of a [`UtxoCollection`] and change through the methods of this type, which
/// keep the unique covenant ids in step with them. It is serialized as the collection of its entries.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct IndexedUtxoCollection {
    entries: UtxoCollection,
    /// The unique covenant ids the entries carry, each with the outpoint of its entry.
    unique_covenants: HashMap<Hash, TransactionOutpoint>,
}

impl IndexedUtxoCollection {
    /// Inserts the entry under the outpoint and returns the entry it replaces.
    pub fn insert(&mut self, outpoint: TransactionOutpoint, entry: UtxoEntry) -> Option<UtxoEntry> {
        let unique_covenant_id = entry.unique_covenant_id();
        let replaced = self.entries.insert(outpoint, entry);
        if let Some(replaced) = &replaced {
            self.forget_unique_covenant(&outpoint, replaced);
        }
        if let Some(covenant_id) = unique_covenant_id {
            self.unique_covenants.insert(covenant_id, outpoint);
        }
        replaced
    }

    /// Removes the entry under the outpoint and returns it.
    pub fn remove(&mut self, outpoint: &TransactionOutpoint) -> Option<UtxoEntry> {
        let removed = self.entries.remove(outpoint)?;
        self.forget_unique_covenant(outpoint, &removed);
        Some(removed)
    }

    /// Removes the entries under the outpoints of `other`.
    pub fn remove_collection(&mut self, other: &UtxoCollection) {
        for outpoint in other.keys() {
            self.remove(outpoint);
        }
    }

    /// Removes all entries.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.unique_covenants.clear();
    }

    /// Returns the outpoint of the entry that carries the unique covenant id.
    pub fn unique_covenant_outpoint(&self, covenant_id: &Hash) -> Option<TransactionOutpoint> {
        self.unique_covenants.get(covenant_id).copied()
    }

    /// Returns the unique covenant ids the entries carry, each with the outpoint of its entry.
    pub fn unique_covenants(&self) -> impl Iterator<Item = (Hash, TransactionOutpoint)> + Clone + '_ {
        self.unique_covenants.iter().map(|(covenant_id, outpoint)| (*covenant_id, *outpoint))
    }

    /// Forgets the unique covenant id of an entry that left the collection, unless another entry carries it by now.
    fn forget_unique_covenant(&mut self, outpoint: &TransactionOutpoint, entry: &UtxoEntry) {
        if let Some(covenant_id) = entry.unique_covenant_id()
            && self.unique_covenants.get(&covenant_id) == Some(outpoint)
        {
            self.unique_covenants.remove(&covenant_id);
        }
    }
}

impl Deref for IndexedUtxoCollection {
    type Target = UtxoCollection;

    fn deref(&self) -> &UtxoCollection {
        &self.entries
    }
}

impl From<UtxoCollection> for IndexedUtxoCollection {
    fn from(entries: UtxoCollection) -> Self {
        let unique_covenants = entries
            .iter()
            .filter_map(|(outpoint, entry)| entry.unique_covenant_id().map(|covenant_id| (covenant_id, *outpoint)))
            .collect();
        Self { entries, unique_covenants }
    }
}

impl FromIterator<(TransactionOutpoint, UtxoEntry)> for IndexedUtxoCollection {
    fn from_iter<I: IntoIterator<Item = (TransactionOutpoint, UtxoEntry)>>(iter: I) -> Self {
        UtxoCollection::from_iter(iter).into()
    }
}

impl IntoIterator for IndexedUtxoCollection {
    type Item = (TransactionOutpoint, UtxoEntry);
    type IntoIter = <UtxoCollection as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl Serialize for IndexedUtxoCollection {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Serialize::serialize(&self.entries, serializer)
    }
}

impl<'de> Deserialize<'de> for IndexedUtxoCollection {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        <UtxoCollection as Deserialize>::deserialize(deserializer).map(Self::from)
    }
}

pub trait UtxoCollectionExtensions {
    /// Checks if the `outpoint` key exists with an entry that holds `entry.block_daa_score == daa_score`
    fn contains_with_daa_score(&self, outpoint: &TransactionOutpoint, daa_score: u64) -> bool;

    /// Adds all entries from `other` to `self`.
    /// Note that this means that values from `other` might override values of `self`.
    fn add_collection(&mut self, other: &Self);

    /// Removes all elements in `other` from `self`. Equivalent to `self - other` in set theory.
    fn remove_collection(&mut self, other: &Self);

    /// Returns whether the intersection between the two collections is not empty.
    fn intersects(&self, other: &Self) -> bool;

    /// Checks if there is an intersection between two utxo collections satisfying an arbitrary `rule`.
    /// Returns the first outpoint in such an intersection, or `None` if the intersection is empty.
    fn intersects_with_rule<F>(&self, other: &Self, rule: F) -> Option<TransactionOutpoint>
    where
        F: Fn(&TransactionOutpoint, &UtxoEntry, &UtxoEntry) -> bool;
}

impl UtxoView for UtxoCollection {
    fn get(&self, outpoint: &TransactionOutpoint) -> Option<UtxoEntry> {
        self.get(outpoint).cloned()
    }

    /// A plain collection is keyed by outpoint only, so this visits its entries. A UTXO set store and the
    /// sides of a UTXO diff find the outpoint by the id.
    fn unique_covenant_outpoint(&self, covenant_id: &Hash) -> Option<TransactionOutpoint> {
        self.iter().find(|(_, entry)| entry.unique_covenant_id() == Some(*covenant_id)).map(|(outpoint, _)| *outpoint)
    }
}

impl UtxoCollectionExtensions for UtxoCollection {
    fn contains_with_daa_score(&self, outpoint: &TransactionOutpoint, daa_score: u64) -> bool {
        if let Some(entry) = self.get(outpoint) { entry.block_daa_score == daa_score } else { false }
    }

    fn add_collection(&mut self, other: &Self) {
        for (k, v) in other.iter() {
            self.insert(*k, v.clone());
        }
    }

    fn remove_collection(&mut self, other: &Self) {
        for k in other.keys() {
            self.remove(k);
        }
    }

    fn intersects(&self, other: &Self) -> bool {
        // We prefer iterating over the smaller set
        let (keys, other) = if self.len() <= other.len() { (self.keys(), other) } else { (other.keys(), self) };

        for k in keys {
            if other.contains_key(k) {
                return true;
            }
        }
        false
    }

    fn intersects_with_rule<F>(&self, other: &Self, rule: F) -> Option<TransactionOutpoint>
    where
        F: Fn(&TransactionOutpoint, &UtxoEntry, &UtxoEntry) -> bool,
    {
        // We prefer iterating over the smaller set
        if self.len() <= other.len() {
            for (k, v1) in self.iter() {
                if let Some(v2) = other.get(k)
                    && rule(k, v1, v2)
                {
                    return Some(*k);
                }
            }
        } else {
            for (k, v2) in other.iter() {
                if let Some(v1) = self.get(k) {
                    // Note we always make sure to call the rule in the correct order
                    if rule(k, v1, v2) {
                        return Some(*k);
                    }
                }
            }
        }
        None
    }
}

//
// Functions for UTXO diff algebra with daa score dimension considerations
//

/// Calculates the intersection and subtraction between two utxo collections.
/// The function returns with the following outcome:
///
/// `result    = result ∪ (this ∩ other)`
///
/// `remainder = remainder ∪ (this ∖ other)`
///
/// where the set operators demand equality also on the DAA score dimension
pub(super) fn intersection_with_remainder_having_daa_score_in_place(
    this: &UtxoCollection,
    other: &UtxoCollection,
    result: &mut IndexedUtxoCollection,
    remainder: &mut IndexedUtxoCollection,
) {
    for (outpoint, entry) in this.iter() {
        if other.contains_with_daa_score(outpoint, entry.block_daa_score) {
            result.insert(*outpoint, entry.clone());
        } else {
            remainder.insert(*outpoint, entry.clone());
        }
    }
}

/// Calculates the subtraction between two utxo collections.
/// The function returns with the following outcome:
///
/// `result    = result ∪ (this ∖ other)`
///
/// where the set operators demand equality also on the DAA score dimension
pub(super) fn subtraction_having_daa_score_in_place(
    this: &UtxoCollection,
    other: &UtxoCollection,
    result: &mut IndexedUtxoCollection,
) {
    for (outpoint, entry) in this.iter() {
        if !other.contains_with_daa_score(outpoint, entry.block_daa_score) {
            result.insert(*outpoint, entry.clone());
        }
    }
}

/// Calculates the subtraction and intersection between two utxo collections.
/// The function returns with the following outcome:
///
/// `result    = result ∪ (this ∖ other)`
///
/// `remainder = remainder ∪ (this ∩ other)`
///
/// where the set operators demand equality also on the DAA score dimension
pub(super) fn subtraction_with_remainder_having_daa_score_in_place(
    this: &UtxoCollection,
    other: &UtxoCollection,
    result: &mut IndexedUtxoCollection,
    remainder: &mut IndexedUtxoCollection,
) {
    for (outpoint, entry) in this.iter() {
        if !other.contains_with_daa_score(outpoint, entry.block_daa_score) {
            result.insert(*outpoint, entry.clone());
        } else {
            remainder.insert(*outpoint, entry.clone());
        }
    }
}
