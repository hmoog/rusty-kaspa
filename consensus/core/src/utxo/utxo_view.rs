use super::utxo_diff::*;
use crate::tx::*;
use kaspa_hashes::Hash;

/// An abstraction for read-only queries over a UTXO collection
pub trait UtxoView {
    fn get(&self, outpoint: &TransactionOutpoint) -> Option<UtxoEntry>;

    /// Returns the outpoint of the unspent output that carries the static address, if there is one.
    fn resolve_static_address(&self, static_address: &Hash) -> Option<TransactionOutpoint>;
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

    fn resolve_static_address(&self, static_address: &Hash) -> Option<TransactionOutpoint> {
        // First check diff added entries, which are indexed by static address
        if let Some(outpoint) = self.diff.added().resolve_static_address(static_address) {
            return Some(outpoint);
        }
        // Fallback to base view, whose output is considered removed if the diff removes it
        self.base.resolve_static_address(static_address).filter(|outpoint| !self.diff.removed().contains_key(outpoint))
    }
}

impl<T: UtxoView> UtxoView for &T {
    fn get(&self, outpoint: &TransactionOutpoint) -> Option<UtxoEntry> {
        (*self).get(outpoint)
    }

    fn resolve_static_address(&self, static_address: &Hash) -> Option<TransactionOutpoint> {
        (*self).resolve_static_address(static_address)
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

    /// A composed view finds the output that carries a static address after the diff.
    #[test]
    fn test_composed_view_finds_static_addresses() {
        let outpoint = |i: u64| TransactionOutpoint::new(Hash::from_u64_word(i), 0);
        let [moved, released, claimed, untouched, unknown] = [101, 102, 103, 104, 105].map(Hash::from_u64_word);
        let marked = |covenant_id: Hash, daa_score: u64| {
            UtxoEntry::new(10, ScriptPublicKey::default(), daa_score, false, Some(covenant_id)).with_static_address(true)
        };

        let base = UtxoCollection::from_iter([
            (outpoint(1), marked(moved, 1)),
            (outpoint(2), marked(released, 1)),
            (outpoint(3), marked(untouched, 1)),
        ]);
        let diff = UtxoDiff::new(
            UtxoCollection::from_iter([(outpoint(4), marked(moved, 2)), (outpoint(5), marked(claimed, 2))]),
            UtxoCollection::from_iter([(outpoint(1), marked(moved, 1)), (outpoint(2), marked(released, 1))]),
        );

        let view = base.compose(&diff);
        assert_eq!(view.resolve_static_address(&moved), Some(outpoint(4)));
        assert_eq!(view.resolve_static_address(&released), None);
        assert_eq!(view.resolve_static_address(&claimed), Some(outpoint(5)));
        assert_eq!(view.resolve_static_address(&untouched), Some(outpoint(3)));
        assert_eq!(view.resolve_static_address(&unknown), None);

        // A second layer that reverses the first one finds what the base holds
        let view = view.compose(diff.as_reversed());
        assert_eq!(view.resolve_static_address(&moved), Some(outpoint(1)));
        assert_eq!(view.resolve_static_address(&released), Some(outpoint(2)));
        assert_eq!(view.resolve_static_address(&claimed), None);
        assert_eq!(view.resolve_static_address(&untouched), Some(outpoint(3)));
    }
}
