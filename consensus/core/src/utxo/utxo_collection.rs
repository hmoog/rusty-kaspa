use super::utxo_view::UtxoView;
use crate::HashMap;
use crate::tx::*;
use core::ops::Deref;
use hashbrown::hash_map::Entry;
use kaspa_hashes::Hash;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A collection of UTXO entries by outpoint, which also finds the entry that carries a static address.
///
/// The entries are read as those of a map and change through the methods of this type, which keep the static
/// addresses in step with them. At most one entry carries a given static address, as in a UTXO set and in each
/// side of the diff between two of them. It is serialized as the map of its entries.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct UtxoCollection {
    entries: HashMap<TransactionOutpoint, UtxoEntry>,
    /// The static addresses the entries carry, each with the outpoint of its entry.
    static_addresses: HashMap<Hash, TransactionOutpoint>,
}

impl UtxoCollection {
    /// Returns the entry under the outpoint.
    pub fn get(&self, outpoint: &TransactionOutpoint) -> Option<&UtxoEntry> {
        self.entries.get(outpoint)
    }

    /// Inserts the entry under the outpoint and returns the entry it replaces.
    pub fn insert(&mut self, outpoint: TransactionOutpoint, entry: UtxoEntry) -> Option<UtxoEntry> {
        let static_address = entry.static_address();
        let replaced = self.entries.insert(outpoint, entry);
        if let Some(replaced) = &replaced {
            self.forget_static_address(&outpoint, replaced);
        }
        if let Some(static_address) = static_address {
            let carrier = self.static_addresses.insert(static_address, outpoint);
            debug_assert!(carrier.is_none(), "two entries carry one static address");
        }
        replaced
    }

    /// Inserts the entry under the outpoint unless the collection holds one under it, and returns whether it did.
    pub(crate) fn insert_if_vacant(&mut self, outpoint: TransactionOutpoint, entry: UtxoEntry) -> bool {
        let Entry::Vacant(vacant) = self.entries.entry(outpoint) else { return false };
        if let Some(static_address) = entry.static_address() {
            let carrier = self.static_addresses.insert(static_address, outpoint);
            debug_assert!(carrier.is_none(), "two entries carry one static address");
        }
        vacant.insert(entry);
        true
    }

    /// Removes the entry under the outpoint and returns it.
    pub fn remove(&mut self, outpoint: &TransactionOutpoint) -> Option<UtxoEntry> {
        let removed = self.entries.remove(outpoint)?;
        self.forget_static_address(outpoint, &removed);
        Some(removed)
    }

    /// Removes all entries.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.static_addresses.clear();
    }

    /// Returns the static addresses the entries carry, each with the outpoint of its entry.
    pub fn static_addresses(&self) -> impl ExactSizeIterator<Item = (Hash, TransactionOutpoint)> + Clone + '_ {
        self.static_addresses.iter().map(|(static_address, outpoint)| (*static_address, *outpoint))
    }

    /// Forgets the static address of an entry that left the collection, unless another entry carries it by now.
    fn forget_static_address(&mut self, outpoint: &TransactionOutpoint, entry: &UtxoEntry) {
        if let Some(static_address) = entry.static_address()
            && self.static_addresses.get(&static_address) == Some(outpoint)
        {
            self.static_addresses.remove(&static_address);
        }
    }
}

impl Deref for UtxoCollection {
    type Target = HashMap<TransactionOutpoint, UtxoEntry>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl From<HashMap<TransactionOutpoint, UtxoEntry>> for UtxoCollection {
    fn from(entries: HashMap<TransactionOutpoint, UtxoEntry>) -> Self {
        let static_addresses = entries
            .iter()
            .filter_map(|(outpoint, entry)| entry.static_address().map(|static_address| (static_address, *outpoint)))
            .collect();
        Self { entries, static_addresses }
    }
}

impl FromIterator<(TransactionOutpoint, UtxoEntry)> for UtxoCollection {
    fn from_iter<I: IntoIterator<Item = (TransactionOutpoint, UtxoEntry)>>(iter: I) -> Self {
        iter.into_iter().collect::<HashMap<_, _>>().into()
    }
}

impl IntoIterator for UtxoCollection {
    type Item = (TransactionOutpoint, UtxoEntry);
    type IntoIter = <HashMap<TransactionOutpoint, UtxoEntry> as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl Serialize for UtxoCollection {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Serialize::serialize(&self.entries, serializer)
    }
}

impl<'de> Deserialize<'de> for UtxoCollection {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        <HashMap<TransactionOutpoint, UtxoEntry>>::deserialize(deserializer).map(Self::from)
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

    fn resolve_static_address(&self, static_address: &Hash) -> Option<TransactionOutpoint> {
        self.static_addresses.get(static_address).copied()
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
    result: &mut UtxoCollection,
    remainder: &mut UtxoCollection,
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
pub(super) fn subtraction_having_daa_score_in_place(this: &UtxoCollection, other: &UtxoCollection, result: &mut UtxoCollection) {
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
    result: &mut UtxoCollection,
    remainder: &mut UtxoCollection,
) {
    for (outpoint, entry) in this.iter() {
        if !other.contains_with_daa_score(outpoint, entry.block_daa_score) {
            result.insert(*outpoint, entry.clone());
        } else {
            remainder.insert(*outpoint, entry.clone());
        }
    }
}
