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
        // First check diff added entries, which are found by the id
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utxo::utxo_collection::UtxoCollection;

    /// A composed view finds the output that carries a unique covenant id after the diff.
    #[test]
    fn test_composed_view_finds_unique_covenants() {
        let outpoint = |i: u64| TransactionOutpoint::new(Hash::from_u64_word(i), 0);
        let [moved, released, claimed, untouched, unknown] = [101, 102, 103, 104, 105].map(Hash::from_u64_word);
        let unique = |covenant_id: Hash, daa_score: u64| {
            UtxoEntry::new(10, ScriptPublicKey::default(), daa_score, false, Some(covenant_id)).with_unique_covenant(true)
        };

        let base = UtxoCollection::from_iter([
            (outpoint(1), unique(moved, 1)),
            (outpoint(2), unique(released, 1)),
            (outpoint(3), unique(untouched, 1)),
        ]);
        let diff = UtxoDiff::new(
            UtxoCollection::from_iter([(outpoint(4), unique(moved, 2)), (outpoint(5), unique(claimed, 2))]),
            UtxoCollection::from_iter([(outpoint(1), unique(moved, 1)), (outpoint(2), unique(released, 1))]),
        );

        let view = base.compose(&diff);
        assert_eq!(view.unique_covenant_outpoint(&moved), Some(outpoint(4)));
        assert_eq!(view.unique_covenant_outpoint(&released), None);
        assert_eq!(view.unique_covenant_outpoint(&claimed), Some(outpoint(5)));
        assert_eq!(view.unique_covenant_outpoint(&untouched), Some(outpoint(3)));
        assert_eq!(view.unique_covenant_outpoint(&unknown), None);

        // A second layer that reverses the first one finds what the base holds
        let view = view.compose(diff.as_reversed());
        assert_eq!(view.unique_covenant_outpoint(&moved), Some(outpoint(1)));
        assert_eq!(view.unique_covenant_outpoint(&released), Some(outpoint(2)));
        assert_eq!(view.unique_covenant_outpoint(&claimed), None);
        assert_eq!(view.unique_covenant_outpoint(&untouched), Some(outpoint(3)));
    }
}
