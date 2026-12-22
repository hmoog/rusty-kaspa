use super::utxo_diff::*;
use crate::tx::*;
use kaspa_hashes::Hash;

/// An abstraction for read-only queries over a UTXO collection
pub trait UtxoView {
    fn get(&self, outpoint: &TransactionOutpoint) -> Option<UtxoEntry>;

    /// Returns the outpoint of the unspent output that carries the unique covenant id, if there is one.
    fn unique_covenant_outpoint(&self, covenant_id: &Hash) -> Option<TransactionOutpoint>;
}

/// Composes a UTXO view from a base UTXO view and a UTXO diff
/// Note: can be used to compose any number of diff layers by nesting instances
pub struct ComposedUtxoView<V: UtxoView, D: ImmutableUtxoDiff> {
    base: V,
    diff: D,
}

impl<V: UtxoView, D: ImmutableUtxoDiff> ComposedUtxoView<V, D> {
    pub fn new(base: V, diff: D) -> Self {
        Self { base, diff }
    }
}

impl<V: UtxoView, D: ImmutableUtxoDiff> UtxoView for ComposedUtxoView<V, D> {
    fn get(&self, outpoint: &TransactionOutpoint) -> Option<UtxoEntry> {
        // First check diff added entries
        if let Some(entry) = self.diff.added().get(outpoint) {
            return Some(entry.clone());
        }
        // If not in added, but in removed, then considered removed
        if self.diff.removed().contains_key(outpoint) {
            return None;
        }
        // Fallback to base view
        self.base.get(outpoint)
    }

    fn unique_covenant_outpoint(&self, covenant_id: &Hash) -> Option<TransactionOutpoint> {
        // First check diff added entries
        if let Some(outpoint) = self.diff.added().unique_covenant_outpoint(covenant_id) {
            return Some(outpoint);
        }
        // Fallback to base view, whose output is considered removed if the diff removes it
        self.base.unique_covenant_outpoint(covenant_id).filter(|outpoint| !self.diff.removed().contains_key(outpoint))
    }
}

impl<T: UtxoView> UtxoView for &T {
    fn get(&self, outpoint: &TransactionOutpoint) -> Option<UtxoEntry> {
        (*self).get(outpoint)
    }

    fn unique_covenant_outpoint(&self, covenant_id: &Hash) -> Option<TransactionOutpoint> {
        (*self).unique_covenant_outpoint(covenant_id)
    }
}

pub trait UtxoViewComposition: UtxoView + Sized {
    fn compose<D: ImmutableUtxoDiff>(self, diff: D) -> ComposedUtxoView<Self, D>;
}

impl<T: UtxoView> UtxoViewComposition for T {
    fn compose<D: ImmutableUtxoDiff>(self, diff: D) -> ComposedUtxoView<Self, D> {
        ComposedUtxoView::new(self, diff)
    }
}
