#![allow(clippy::arithmetic_side_effects)]

//! Backward-compatibility tests for DB-persisted consensus-core structs across
//! the Toccata hardfork.
//!
//! Decodes bincode bytes produced by the pre-Toccata types (checked in under
//! `tests/fixtures/pre_toccata_db_compat_hex`) using the post-Toccata types,
//! then round-trips both the pre-Toccata values and values that use the new
//! covenant / `ComputeCommit::ComputeBudget` variants introduced by Toccata.

use std::collections::HashMap;
use std::sync::LazyLock;

use kaspa_consensus_core::mass::ComputeBudget;
use kaspa_consensus_core::subnets::{SUBNETWORK_ID_COINBASE, SUBNETWORK_ID_NATIVE};
use kaspa_consensus_core::tx::{
    ComputeCommit, CovenantBinding, ScriptPublicKey, Transaction, TransactionInput, TransactionOutpoint, TransactionOutput,
};
use kaspa_hashes::Hash;

const FIXTURE: &str = include_str!("fixtures/pre_toccata_db_compat_hex");

static FIXTURES: LazyLock<HashMap<&'static str, Vec<u8>>> = LazyLock::new(|| {
    FIXTURE
        .lines()
        .filter(|l| !l.is_empty())
        .map(|line| {
            let (name, hex) = line.split_once('\t').expect("fixture lines must be `name\\thex`");
            let mut bytes = vec![0u8; hex.len() / 2];
            faster_hex::hex_decode(hex.as_bytes(), &mut bytes).expect("fixture hex must decode");
            (name, bytes)
        })
        .collect()
});

fn fixture(name: &str) -> &'static [u8] {
    FIXTURES.get(name).unwrap_or_else(|| panic!("missing fixture `{name}`"))
}

fn spk(version: u16, script: &[u8]) -> ScriptPublicKey {
    ScriptPublicKey::new(version, script.iter().copied().collect())
}

/// Reconstructs the pre-Toccata coinbase transaction whose bincode is checked
/// in as `transaction_v0_coinbase`. Canonical Kaspa coinbase shape: NO inputs.
/// Building via [`Transaction::new`] finalizes a fresh post-Toccata cached id;
/// structural eq against the deserialized fixture then implicitly asserts that
/// the post-Toccata `finalize()` produces the same id as pre-Toccata for v0
/// transactions — a real cross-fork invariant.
fn expected_coinbase_v0() -> Transaction {
    Transaction::new(
        0,
        vec![],
        vec![TransactionOutput::new(50_000_000_000, spk(0, &[0x51, 0x52]))],
        0,
        SUBNETWORK_ID_COINBASE,
        0,
        vec![0xc0, 0xff, 0xee],
    )
}

fn expected_regular_v0() -> Transaction {
    Transaction::new(
        0,
        vec![
            TransactionInput::new(
                TransactionOutpoint::new(Hash::from_bytes([0x11; 32]), 0),
                vec![0xde, 0xad, 0xbe, 0xef],
                0x00ff_ff00_ff00_ff00,
                1,
            ),
            TransactionInput::new(TransactionOutpoint::new(Hash::from_bytes([0x22; 32]), 7), vec![0x01, 0x02, 0x03, 0x04, 0x05], 0, 7),
        ],
        vec![TransactionOutput::new(1_000, spk(0, &[0x20, 0x21, 0x22])), TransactionOutput::new(2_000_000, spk(0, &[0x30]))],
        12_345,
        SUBNETWORK_ID_NATIVE,
        0,
        vec![],
    )
}

#[test]
fn decode_pre_toccata_coinbase_transaction() {
    let decoded: Transaction =
        bincode::deserialize(fixture("transaction_v0_coinbase")).expect("decode pre-Toccata coinbase Transaction");
    assert_eq!(decoded, expected_coinbase_v0());
}

#[test]
fn decode_pre_toccata_regular_transaction() {
    let decoded: Transaction =
        bincode::deserialize(fixture("transaction_v0_regular")).expect("decode pre-Toccata regular Transaction");
    assert_eq!(decoded, expected_regular_v0());
}

#[test]
fn decode_pre_toccata_block_body() {
    let decoded: Vec<Transaction> = bincode::deserialize(fixture("block_body_v0")).expect("decode pre-Toccata BlockBody payload");
    let expected = vec![expected_coinbase_v0(), expected_regular_v0()];
    assert_eq!(decoded, expected);
}

#[test]
fn roundtrip_pre_toccata_regular_transaction() {
    let decoded: Transaction =
        bincode::deserialize(fixture("transaction_v0_regular")).expect("decode pre-Toccata regular Transaction");
    let re_encoded = bincode::serialize(&decoded).unwrap();
    let redecoded: Transaction = bincode::deserialize(&re_encoded).expect("re-decode Transaction");
    assert_eq!(decoded, redecoded);
}

#[test]
fn roundtrip_pre_toccata_block_body() {
    let decoded: Vec<Transaction> = bincode::deserialize(fixture("block_body_v0")).expect("decode pre-Toccata BlockBody payload");
    let re_encoded = bincode::serialize(&decoded).unwrap();
    let redecoded: Vec<Transaction> = bincode::deserialize(&re_encoded).expect("re-decode BlockBody payload");
    assert_eq!(decoded, redecoded);
}

#[test]
fn roundtrip_post_toccata_transaction_with_compute_budget_and_covenant() {
    let input = TransactionInput::new_with_mass(
        TransactionOutpoint::new(Hash::from_bytes([0x33; 32]), 2),
        vec![0xaa, 0xbb, 0xcc],
        42,
        ComputeCommit::ComputeBudget(ComputeBudget(17)),
    );
    let output =
        TransactionOutput::with_covenant(999, spk(0, &[0x40, 0x41]), Some(CovenantBinding::new(0, Hash::from_bytes([0x77; 32]))));

    let tx = Transaction::new(1, vec![input], vec![output], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
    let bytes = bincode::serialize(&tx).unwrap();
    let decoded: Transaction = bincode::deserialize(&bytes).unwrap();
    assert_eq!(decoded, tx);
}

#[test]
fn roundtrip_mixed_pre_and_post_toccata_block_body() {
    let tx_v0 = Transaction::new(
        0,
        vec![TransactionInput::new(TransactionOutpoint::new(Hash::from_bytes([0x44; 32]), 0), vec![0x01], 0, 3)],
        vec![TransactionOutput::new(10, spk(0, &[0x50]))],
        0,
        SUBNETWORK_ID_NATIVE,
        0,
        vec![],
    );

    let tx_v1 = Transaction::new(
        1,
        vec![TransactionInput::new_with_mass(
            TransactionOutpoint::new(Hash::from_bytes([0x55; 32]), 1),
            vec![0x02, 0x03],
            0,
            ComputeCommit::ComputeBudget(ComputeBudget(5)),
        )],
        vec![TransactionOutput::with_covenant(20, spk(0, &[0x60]), Some(CovenantBinding::new(0, Hash::from_bytes([0x88; 32]))))],
        0,
        SUBNETWORK_ID_NATIVE,
        0,
        vec![],
    );

    let block_body: Vec<Transaction> = vec![tx_v0, tx_v1];
    let bytes = bincode::serialize(&block_body).unwrap();
    let decoded: Vec<Transaction> = bincode::deserialize(&bytes).unwrap();
    assert_eq!(decoded, block_body);
}

#[test]
fn address_key_is_encoded_from_version_2_on() {
    let tx = |version: u16, covenant: CovenantBinding| {
        let input = TransactionInput::new_with_mass(
            TransactionOutpoint::new(Hash::from_bytes([0x33; 32]), 2),
            vec![0xaa, 0xbb, 0xcc],
            42,
            ComputeCommit::ComputeBudget(ComputeBudget(17)),
        );
        let output = TransactionOutput::with_covenant(999, spk(0, &[0x40, 0x41]), Some(covenant));
        Transaction::new(version, vec![input], vec![output], 0, SUBNETWORK_ID_NATIVE, 0, vec![])
    };
    let binding = CovenantBinding::new(0, Hash::from_bytes([0x77; 32]));
    let claim = CovenantBinding::claim(0, Hash::from_bytes([0x77; 32]), Hash::from_bytes([0x78; 32]));

    // A version 1 binding has no place for the key. A version 2 binding spends one byte on its absence
    // and that byte plus the key on its presence.
    let v1 = bincode::serialize(&tx(1, binding)).unwrap();
    let v2 = bincode::serialize(&tx(2, binding)).unwrap();
    let v2_claim = bincode::serialize(&tx(2, claim)).unwrap();
    let key_len = bincode::serialize(&Hash::from_bytes([0x78; 32])).unwrap().len();
    assert_eq!(v2.len(), v1.len() + 1);
    assert_eq!(v2_claim.len(), v2.len() + key_len);

    assert_eq!(bincode::deserialize::<Transaction>(&v1).unwrap(), tx(1, binding));
    assert_eq!(bincode::deserialize::<Transaction>(&v2).unwrap(), tx(2, binding));
    assert_eq!(bincode::deserialize::<Transaction>(&v2_claim).unwrap(), tx(2, claim));

    // The same holds for JSON, where a version 1 binding has no `addressKey` field
    let v1 = serde_json::to_value(tx(1, binding)).unwrap();
    let v2_claim = serde_json::to_value(tx(2, claim)).unwrap();
    assert!(v1["outputs"][0]["covenant"].get("addressKey").is_none());
    assert!(v2_claim["outputs"][0]["covenant"]["addressKey"].is_string());
    let mut v1_with_key = v1.clone();
    v1_with_key["outputs"][0]["covenant"]["addressKey"] = v2_claim["outputs"][0]["covenant"]["addressKey"].clone();
    assert_eq!(serde_json::from_value::<Transaction>(v1).unwrap(), tx(1, binding));
    assert_eq!(serde_json::from_value::<Transaction>(v2_claim).unwrap(), tx(2, claim));
    // A key in the binding of a version 1 transaction is not read
    assert_eq!(serde_json::from_value::<Transaction>(v1_with_key).unwrap(), tx(1, binding));
}
