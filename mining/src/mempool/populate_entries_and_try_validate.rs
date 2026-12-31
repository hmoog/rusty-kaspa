use crate::mempool::{Mempool, errors::RuleResult, model::pool::Pool};
use kaspa_consensus_core::{
    api::{
        ConsensusApi,
        args::{TransactionValidationArgs, TransactionValidationBatchArgs},
    },
    constants::UNACCEPTED_DAA_SCORE,
    tx::{MutableTransaction, UtxoEntry, VerifiableTransaction},
};
use kaspa_mining_errors::mempool::RuleError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PopulateError {
    ImpossibleOutpoint,
}

impl From<PopulateError> for RuleError {
    fn from(err: PopulateError) -> Self {
        match err {
            PopulateError::ImpossibleOutpoint => RuleError::RejectImpossibleOutpoint,
        }
    }
}

impl Mempool {
    pub(crate) fn populate_mempool_entries(&self, transaction: &mut MutableTransaction) -> Result<(), PopulateError> {
        for (i, input) in transaction.tx.inputs.iter().enumerate() {
            if let Some(parent) = self.transaction_pool.get(&input.previous_outpoint.transaction_id) {
                let output =
                    parent.mtx.tx.outputs.get(input.previous_outpoint.index as usize).ok_or(PopulateError::ImpossibleOutpoint)?;
                // The parent has its input entries, so the entry is marked as the UTXO set will mark it
                let is_static_address = parent.mtx.as_verifiable().is_static_address_output(input.previous_outpoint.index as usize);
                let entry = UtxoEntry::new(
                    output.value,
                    output.script_public_key.clone(),
                    UNACCEPTED_DAA_SCORE,
                    false,
                    output.covenant.map(|x| x.covenant_id),
                );
                transaction.entries[i] = Some(entry.with_static_address(is_static_address));
            }
        }

        Ok(())
    }
}

pub(crate) fn validate_mempool_transaction(
    consensus: &dyn ConsensusApi,
    transaction: &mut MutableTransaction,
    args: &TransactionValidationArgs,
) -> RuleResult<()> {
    Ok(consensus.validate_mempool_transaction(transaction, args)?)
}

pub(crate) fn validate_mempool_transactions_in_parallel(
    consensus: &dyn ConsensusApi,
    transactions: &mut [MutableTransaction],
    args: &TransactionValidationBatchArgs,
) -> Vec<RuleResult<()>> {
    consensus.validate_mempool_transactions_in_parallel(transactions, args).into_iter().map(|x| x.map_err(RuleError::from)).collect()
}

pub(crate) fn populate_mempool_transactions_in_parallel(
    consensus: &dyn ConsensusApi,
    transactions: &mut [MutableTransaction],
) -> Vec<RuleResult<()>> {
    consensus.populate_mempool_transactions_in_parallel(transactions).into_iter().map(|x| x.map_err(RuleError::from)).collect()
}
