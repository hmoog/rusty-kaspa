use super::tx::MempoolTransaction;
use kaspa_consensus_core::tx::{TransactionId, TransactionOutpoint};
use kaspa_hashes::Hash;
use std::collections::HashMap;

/// MempoolTransactionCollection maps a transaction id to a mempool transaction
pub(crate) type MempoolTransactionCollection = HashMap<TransactionId, MempoolTransaction>;

/// OutpointIndex maps an outpoint to a transaction id
pub(crate) type OutpointIndex = HashMap<TransactionOutpoint, TransactionId>;

/// CovenantClaimIndex maps a unique covenant id to the id of the transaction claiming it
pub(crate) type CovenantClaimIndex = HashMap<Hash, TransactionId>;
