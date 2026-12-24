use core::fmt;

use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::Hash;
#[cfg(feature = "mem_size")]
use kaspa_utils::mem_size::MemSizeEstimator;
use serde::de::{Error as DeError, SeqAccess, Unexpected, Visitor};
use serde::ser::{SerializeStruct, SerializeTuple};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
#[cfg(feature = "wasm32-sdk")]
use wasm_bindgen::prelude::*;

use crate::tx::ScriptPublicKey;

/// Holds details about an individual transaction output in a utxo
/// set such as whether or not it was contained in a coinbase tx, the daa
/// score of the block that accepts the tx, its public key script, and how
/// much it pays.
/// @category Consensus
#[derive(Debug, Default, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
#[cfg_attr(feature = "wasm32-sdk", wasm_bindgen(inspectable, js_name = TransactionUtxoEntry))]
pub struct UtxoEntry {
    pub amount: u64,
    #[cfg_attr(feature = "wasm32-sdk", wasm_bindgen(js_name = scriptPublicKey, getter_with_clone))]
    pub script_public_key: ScriptPublicKey,
    #[cfg_attr(feature = "wasm32-sdk", wasm_bindgen(js_name = blockDaaScore))]
    pub block_daa_score: u64,
    #[cfg_attr(feature = "wasm32-sdk", wasm_bindgen(js_name = isCoinbase))]
    pub is_coinbase: bool,
    #[cfg_attr(feature = "wasm32-sdk", wasm_bindgen(js_name = covenantId))]
    pub covenant_id: Option<Hash>,
    #[cfg_attr(feature = "wasm32-sdk", wasm_bindgen(js_name = isStaticAddress))]
    pub is_static_address: bool,
}

impl UtxoEntry {
    pub fn new(
        amount: u64,
        script_public_key: ScriptPublicKey,
        block_daa_score: u64,
        is_coinbase: bool,
        covenant_id: Option<Hash>,
    ) -> Self {
        Self { amount, script_public_key, block_daa_score, is_coinbase, covenant_id, is_static_address: false }
    }

    /// Returns the entry with its covenant id marked as a static address or as an ordinary covenant id. An entry
    /// without a covenant id is not marked.
    pub fn with_static_address(mut self, is_static_address: bool) -> Self {
        self.is_static_address = is_static_address && self.covenant_id.is_some();
        self
    }

    /// Returns the covenant id if it is a static address.
    pub fn static_address(&self) -> Option<Hash> {
        self.covenant_id.filter(|_| self.is_static_address)
    }
}

#[cfg(feature = "mem_size")]
impl MemSizeEstimator for UtxoEntry {}

/// Shadow struct used on the human-readable serde path so JSON/RPC consumers
/// keep seeing a camelCase object shape with `covenant_id` optional.
///
/// Human-readable formats (JSON, YAML, TOML) retain field labels on the wire,
/// so an absent `covenant_id` is naturally handled by `#[serde(default)]`.
/// The EOF-tolerance trick the bincode path uses below is unnecessary here.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UtxoEntryHumanReadable {
    amount: u64,
    script_public_key: ScriptPublicKey,
    block_daa_score: u64,
    is_coinbase: bool,
    #[serde(default)]
    covenant_id: Option<Hash>,
    #[serde(default)]
    is_static_address: bool,
}

/// Borrowing counterpart of [`UtxoEntryHumanReadable`] for serialization.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UtxoEntryHumanReadableRef<'a> {
    amount: u64,
    script_public_key: &'a ScriptPublicKey,
    block_daa_score: u64,
    is_coinbase: bool,
    covenant_id: &'a Option<Hash>,
    is_static_address: bool,
}

/// Binary form of an entry's covenant id: `0` for none, `1` and the id for an ordinary one, `2` and the id
/// for a static address. The first two are the bytes of an `Option<Hash>`. Human-readable formats write the
/// two fields by name instead.
pub struct CovenantIdTag {
    pub covenant_id: Option<Hash>,
    pub is_static_address: bool,
}

impl Serialize for CovenantIdTag {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.covenant_id {
            Some(covenant_id) if self.is_static_address => {
                let mut tuple = serializer.serialize_tuple(2)?;
                tuple.serialize_element(&2u8)?;
                tuple.serialize_element(&covenant_id)?;
                tuple.end()
            }
            covenant_id => Serialize::serialize(&covenant_id, serializer),
        }
    }
}

impl<'de> Deserialize<'de> for CovenantIdTag {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CovenantIdTagVisitor;

        impl<'de> Visitor<'de> for CovenantIdTagVisitor {
            type Value = CovenantIdTag;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a covenant id tag")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<CovenantIdTag, A::Error> {
                let tag: u8 = seq.next_element()?.ok_or_else(|| DeError::invalid_length(0, &self))?;
                let covenant_id = match tag {
                    0 => None,
                    1 | 2 => Some(seq.next_element()?.ok_or_else(|| DeError::invalid_length(1, &self))?),
                    _ => return Err(DeError::invalid_value(Unexpected::Unsigned(tag as u64), &self)),
                };
                Ok(CovenantIdTag { covenant_id, is_static_address: tag == 2 })
            }
        }

        deserializer.deserialize_tuple(2, CovenantIdTagVisitor)
    }
}

impl Serialize for UtxoEntry {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            UtxoEntryHumanReadableRef {
                amount: self.amount,
                script_public_key: &self.script_public_key,
                block_daa_score: self.block_daa_score,
                is_coinbase: self.is_coinbase,
                covenant_id: &self.covenant_id,
                is_static_address: self.is_static_address,
            }
            .serialize(serializer)
        } else {
            let covenant_id = CovenantIdTag { covenant_id: self.covenant_id, is_static_address: self.is_static_address };
            let mut state = serializer.serialize_struct("UtxoEntry", 5)?;
            state.serialize_field("amount", &self.amount)?;
            state.serialize_field("scriptPublicKey", &self.script_public_key)?;
            state.serialize_field("blockDaaScore", &self.block_daa_score)?;
            state.serialize_field("isCoinbase", &self.is_coinbase)?;
            state.serialize_field("covenantId", &covenant_id)?;
            state.end()
        }
    }
}

impl From<UtxoEntryHumanReadable> for UtxoEntry {
    fn from(e: UtxoEntryHumanReadable) -> Self {
        Self {
            amount: e.amount,
            script_public_key: e.script_public_key,
            block_daa_score: e.block_daa_score,
            is_coinbase: e.is_coinbase,
            covenant_id: e.covenant_id,
            is_static_address: e.is_static_address && e.covenant_id.is_some(),
        }
    }
}

impl<'de> Deserialize<'de> for UtxoEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct UtxoEntryVisitor;

        impl<'de> Visitor<'de> for UtxoEntryVisitor {
            type Value = UtxoEntry;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("struct UtxoEntry")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<UtxoEntry, A::Error> {
                let amount: u64 = seq.next_element()?.ok_or_else(|| DeError::invalid_length(0, &self))?;
                let script_public_key: ScriptPublicKey = seq.next_element()?.ok_or_else(|| DeError::invalid_length(1, &self))?;
                let block_daa_score: u64 = seq.next_element()?.ok_or_else(|| DeError::invalid_length(2, &self))?;
                let is_coinbase: bool = seq.next_element()?.ok_or_else(|| DeError::invalid_length(3, &self))?;
                // Pre-Toccata entries have no trailing Option tag; the
                // bincode reader hits EOF here and we treat that as None.
                let CovenantIdTag { covenant_id, is_static_address } = match seq.next_element::<CovenantIdTag>() {
                    Ok(Some(value)) => value,
                    Ok(None) | Err(_) => CovenantIdTag { covenant_id: None, is_static_address: false },
                };

                Ok(UtxoEntry { amount, script_public_key, block_daa_score, is_coinbase, covenant_id, is_static_address })
            }
        }

        if deserializer.is_human_readable() {
            UtxoEntryHumanReadable::deserialize(deserializer).map(Into::into)
        } else {
            const FIELDS: &[&str] = &["amount", "scriptPublicKey", "blockDaaScore", "isCoinbase", "covenantId"];
            deserializer.deserialize_struct("UtxoEntry", FIELDS, UtxoEntryVisitor)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::ScriptPublicKey;

    /// Bincode encoding produced by the pre-Toccata `UtxoEntry` (4-field layout,
    /// no trailing `covenant_id` Option tag).
    const PRE_TOCCATA_HEX: &str = "efcdab89674523010000060000000000000076a9140102032a0000000000000001";
    /// Post-Toccata wire for the same logical entry with `covenant_id = None`
    /// (4 fields + Option tag `0x00`).
    const POST_TOCCATA_NONE_HEX: &str = "efcdab89674523010000060000000000000076a9140102032a000000000000000100";
    /// Post-Toccata wire for the same logical entry with `covenant_id = Some(Hash::from_bytes([0x5a; 32]))`
    /// (4 fields + Option tag `0x01` + 32-byte hash).
    const POST_TOCCATA_SOME_HEX: &str = "efcdab89674523010000060000000000000076a9140102032a000000000000000101\
                                         5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";
    const SHARED_AMOUNT: u64 = 0x0123_4567_89ab_cdef;
    const SHARED_DAA_SCORE: u64 = 42;
    const SHARED_SPK: &[u8] = &[0x76, 0xa9, 0x14, 0x01, 0x02, 0x03];

    fn bytes_from_hex(hex: &str) -> Vec<u8> {
        let mut bytes = vec![0u8; hex.len() / 2];
        faster_hex::hex_decode(hex.as_bytes(), &mut bytes).unwrap();
        bytes
    }

    fn pre_toccata_bytes() -> Vec<u8> {
        bytes_from_hex(PRE_TOCCATA_HEX)
    }

    fn spk(version: u16, script: &[u8]) -> ScriptPublicKey {
        ScriptPublicKey::new(version, script.iter().copied().collect())
    }

    fn shared_expected(covenant_id: Option<Hash>) -> UtxoEntry {
        UtxoEntry::new(SHARED_AMOUNT, spk(0, SHARED_SPK), SHARED_DAA_SCORE, true, covenant_id)
    }

    #[test]
    fn decode_pre_toccata() {
        let decoded: UtxoEntry = bincode::deserialize(&pre_toccata_bytes()).expect("decode pre-Toccata UtxoEntry");
        assert_eq!(decoded, shared_expected(None));
    }

    /// Cross-check that the hex-pinned `PRE_TOCCATA_HEX` constant is genuinely the
    /// pre-Toccata wire format — independent of the EOF-tolerance trick in
    /// `UtxoEntry::deserialize`. Decodes the same bytes through
    /// `PreToccataUtxoEntry`'s plain four-field `Deserialize` and re-encodes
    /// to confirm both directions match.
    #[test]
    fn pre_toccata_hex_decodes_as_pre_toccata_entry() {
        use crate::utxo::pre_toccata::PreToccataUtxoEntry;
        let bytes = pre_toccata_bytes();
        let decoded: PreToccataUtxoEntry = bincode::deserialize(&bytes).unwrap();
        let expected = PreToccataUtxoEntry {
            amount: SHARED_AMOUNT,
            script_public_key: spk(0, SHARED_SPK),
            block_daa_score: SHARED_DAA_SCORE,
            is_coinbase: true,
        };
        assert_eq!(decoded, expected);
        assert_eq!(bincode::serialize(&expected).unwrap(), bytes, "encode must reproduce frozen wire");
    }

    #[test]
    fn decode_post_toccata_none() {
        let bytes = bytes_from_hex(POST_TOCCATA_NONE_HEX);
        let decoded: UtxoEntry = bincode::deserialize(&bytes).expect("decode post-Toccata None UtxoEntry");
        let expected = shared_expected(None);
        assert_eq!(decoded, expected);
        assert_eq!(bincode::serialize(&expected).unwrap(), bytes, "encode must reproduce frozen wire");
    }

    #[test]
    fn decode_post_toccata_some() {
        let bytes = bytes_from_hex(POST_TOCCATA_SOME_HEX);
        let decoded: UtxoEntry = bincode::deserialize(&bytes).expect("decode post-Toccata Some UtxoEntry");
        let expected = shared_expected(Some(Hash::from_bytes([0x5a; 32])));
        assert_eq!(decoded, expected);
        assert_eq!(bincode::serialize(&expected).unwrap(), bytes, "encode must reproduce frozen wire");
    }

    #[test]
    fn bincode_roundtrip_pre_toccata() {
        let decoded: UtxoEntry = bincode::deserialize(&pre_toccata_bytes()).expect("decode pre-Toccata UtxoEntry");
        let re_encoded = bincode::serialize(&decoded).unwrap();
        let redecoded: UtxoEntry = bincode::deserialize(&re_encoded).expect("re-decode UtxoEntry");
        assert_eq!(decoded, redecoded);
    }

    #[test]
    fn bincode_roundtrip_post_toccata() {
        let utxo = UtxoEntry::new(1_000, spk(0, &[0x01, 0x02]), 777, false, Some(Hash::from_bytes([0x5a; 32])));
        let bytes = bincode::serialize(&utxo).unwrap();
        let decoded: UtxoEntry = bincode::deserialize(&bytes).unwrap();
        assert_eq!(utxo, decoded);
    }

    #[test]
    fn json_roundtrip_without_covenant() {
        let utxo = UtxoEntry::new(42, spk(0, &[0x76, 0xa9, 0x14]), 7, true, None);
        let json = serde_json::to_string(&utxo).unwrap();
        let decoded: UtxoEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(utxo, decoded);
    }

    #[test]
    fn json_roundtrip_with_covenant() {
        let utxo = UtxoEntry::new(123_456, spk(0, &[0xab, 0xcd]), 99, false, Some(Hash::from_bytes([0x5a; 32])));
        let json = serde_json::to_string(&utxo).unwrap();
        let decoded: UtxoEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(utxo, decoded);
    }

    /// A static address is told from an ordinary covenant id by the tag byte alone (`0x02` in place of `0x01`),
    /// so entries without one keep the bytes above.
    #[test]
    fn static_address_is_encoded_in_the_tag() {
        let ordinary = shared_expected(Some(Hash::from_bytes([0x5a; 32])));
        let marked = ordinary.clone().with_static_address(true);
        assert_eq!(marked.static_address(), Some(Hash::from_bytes([0x5a; 32])));
        assert_eq!(ordinary.static_address(), None);
        // Without a covenant id there is nothing to mark
        assert!(!shared_expected(None).with_static_address(true).is_static_address);

        let mut expected = bytes_from_hex(POST_TOCCATA_SOME_HEX);
        let tag = expected.len() - 33;
        assert_eq!(expected[tag], 1);
        expected[tag] = 2;

        let bytes = bincode::serialize(&marked).unwrap();
        assert_eq!(bytes, expected);
        assert_eq!(bincode::deserialize::<UtxoEntry>(&bytes).unwrap(), marked);

        // The tag is read in place, so entries of both kinds decode one after another
        let entries = vec![marked.clone(), shared_expected(None), ordinary, marked];
        let bytes = bincode::serialize(&entries).unwrap();
        assert_eq!(bincode::deserialize::<Vec<UtxoEntry>>(&bytes).unwrap(), entries);
    }

    #[test]
    fn json_roundtrip_with_static_address() {
        let ordinary = UtxoEntry::new(123_456, spk(0, &[0xab, 0xcd]), 99, false, Some(Hash::from_bytes([0x5a; 32])));
        let marked = ordinary.clone().with_static_address(true);

        let json = serde_json::to_value(&marked).unwrap();
        assert_eq!(json["isStaticAddress"], true);
        assert_eq!(serde_json::from_value::<UtxoEntry>(json).unwrap(), marked);

        // An entry that was written before the field existed has no static address
        let mut json = serde_json::to_value(&ordinary).unwrap();
        json.as_object_mut().unwrap().remove("isStaticAddress").unwrap();
        assert_eq!(serde_json::from_value::<UtxoEntry>(json).unwrap(), ordinary);

        // A mark without a covenant id is dropped
        let mut json = serde_json::to_value(UtxoEntry::new(123_456, spk(0, &[0xab, 0xcd]), 99, false, None)).unwrap();
        json["isStaticAddress"] = true.into();
        assert!(!serde_json::from_value::<UtxoEntry>(json).unwrap().is_static_address);
    }
}
