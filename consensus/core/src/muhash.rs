use crate::{
    hashing::HasherExtensions,
    tx::{TransactionOutpoint, UtxoEntry, VerifiableTransaction},
};
use kaspa_hashes::HasherBase;
use kaspa_muhash::MuHash;

pub trait MuHashExtensions {
    fn add_transaction(&mut self, tx: &impl VerifiableTransaction, block_daa_score: u64);
    fn add_utxo(&mut self, outpoint: &TransactionOutpoint, entry: &UtxoEntry);
    fn from_transaction(tx: &impl VerifiableTransaction, block_daa_score: u64) -> Self;
    fn from_utxo(outpoint: &TransactionOutpoint, entry: &UtxoEntry) -> Self;
}

impl MuHashExtensions for MuHash {
    fn add_transaction(&mut self, tx: &impl VerifiableTransaction, block_daa_score: u64) {
        let tx_id = tx.id();
        for (input, entry) in tx.populated_inputs() {
            let mut writer = self.remove_element_builder();
            write_utxo(&mut writer, entry, &input.previous_outpoint);
            writer.finalize();
        }
        for (i, output) in tx.outputs().iter().enumerate() {
            let outpoint = TransactionOutpoint::new(tx_id, i as u32);
            let entry = UtxoEntry::new(
                output.value,
                output.script_public_key.clone(),
                block_daa_score,
                tx.is_coinbase(),
                output.covenant.map(|info| info.covenant_id),
            )
            .with_static_address(tx.is_static_address_output(i));
            self.add_utxo(&outpoint, &entry);
        }
    }

    fn add_utxo(&mut self, outpoint: &TransactionOutpoint, entry: &UtxoEntry) {
        let mut writer = self.add_element_builder();
        write_utxo(&mut writer, entry, outpoint);
        writer.finalize();
    }

    fn from_transaction(tx: &impl VerifiableTransaction, block_daa_score: u64) -> Self {
        let mut mh = Self::new();
        mh.add_transaction(tx, block_daa_score);
        mh
    }

    fn from_utxo(outpoint: &TransactionOutpoint, entry: &UtxoEntry) -> Self {
        let mut mh = Self::new();
        mh.add_utxo(outpoint, entry);
        mh
    }
}

fn write_utxo(writer: &mut impl HasherBase, entry: &UtxoEntry, outpoint: &TransactionOutpoint) {
    writer
        // Outpoint
        .update(outpoint.transaction_id)
        .update(outpoint.index.to_le_bytes())
        // Utxo entry
        .update(entry.block_daa_score.to_le_bytes())
        .update(entry.amount.to_le_bytes())
        .write_bool(entry.is_coinbase)
        .update(entry.script_public_key.version().to_le_bytes())
        .write_var_bytes(entry.script_public_key.script());
    if let Some(covenant_id) = entry.covenant_id {
        writer.update(covenant_id);
        // A static address is followed by one more byte, which an ordinary covenant id is not
        if entry.is_static_address {
            writer.write_bool(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::ScriptPublicKey;
    use kaspa_hashes::Hash;

    /// The UTXO commitment tells an entry whose covenant id is a static address from one with an ordinary covenant id.
    #[test]
    fn test_static_address_is_committed() {
        let outpoint = TransactionOutpoint::new(Hash::from_u64_word(1), 0);
        let ordinary = UtxoEntry::new(10, ScriptPublicKey::default(), 5, false, Some(Hash::from_u64_word(2)));
        let marked = ordinary.clone().with_static_address(true);
        assert_ne!(MuHash::from_utxo(&outpoint, &ordinary).finalize(), MuHash::from_utxo(&outpoint, &marked).finalize());

        // The mark is one byte after the covenant id
        struct Bytes(Vec<u8>);
        impl HasherBase for Bytes {
            fn update<A: AsRef<[u8]>>(&mut self, data: A) -> &mut Self {
                self.0.extend_from_slice(data.as_ref());
                self
            }
        }
        let written = |entry: &UtxoEntry| {
            let mut bytes = Bytes(Vec::new());
            write_utxo(&mut bytes, entry, &outpoint);
            bytes.0
        };
        assert_eq!(written(&marked), [&written(&ordinary)[..], &[1u8][..]].concat());
    }
}
