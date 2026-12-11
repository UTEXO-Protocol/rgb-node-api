//! Classification of `rgb_lib::Error`.
//!
//! rgb-lib validates request data deep inside the wallet, so most of its error
//! variants are caused by what the caller sent, not by a failure on our side.
//! Reporting all of them as `500 internal_error` hides the real reason from the
//! client and pollutes the logs with errors nobody can act on. Every variant is
//! therefore mapped to a class here; the API layer turns the class into an HTTP
//! status + error code, and the wallet thread uses it to pick a log level.

use rgb_lib::Error;

/// What kind of failure an `rgb_lib::Error` represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    /// The referenced entity does not exist.
    NotFound,
    /// Generic invalid request data.
    BadInput,
    /// The provided bitcoin address is invalid.
    InvalidAddress,
    /// Not enough bitcoins to fund the operation.
    NotEnoughBalance,
    /// Not enough colorable UTXOs, more need to be created.
    NeedMoreUtxos,
    /// Not enough assets to cover the requested assignments.
    NotEnoughAssets,
    /// The provided fee rate is out of the accepted range.
    InvalidFeeRate,
    /// The provided PSBT is invalid or cannot be processed.
    InvalidPsbt,
    /// The provided recipient / invoice / transport data is invalid.
    InvalidRecipient,
    /// The request conflicts with the current state.
    Conflict,
    /// The requested operation is not supported by this wallet.
    Unsupported,
    /// A dependency (indexer, proxy, network) is unavailable.
    Unavailable,
    /// Our fault: a bug, a broken database, a broken data directory.
    Internal,
}

impl ErrorClass {
    /// `true` when the caller can fix the request and retry.
    pub fn is_client_error(self) -> bool {
        !matches!(self, Self::Internal | Self::Unavailable)
    }
}

/// The name of the `rgb_lib::Error` variant, e.g. `InvalidFeeRate`.
///
/// Derived from the `Debug` representation, which always starts with the
/// variant name, so we don't have to keep a second 100+ arm match in sync.
pub fn error_kind(err: &Error) -> String {
    format!("{err:?}")
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or("Unknown")
        .to_string()
}

/// Classify an `rgb_lib::Error`.
///
/// The match is deliberately exhaustive: rgb-lib is tracked from a git branch,
/// so an upgrade that adds a variant must fail to compile here instead of
/// silently landing in some catch-all bucket.
pub fn classify(err: &Error) -> ErrorClass {
    match err {
        // -- the entity asked for does not exist -----------------------------
        Error::AssetNotFound { .. }
        | Error::BatchTransferNotFound { .. }
        | Error::MultisigOperationNotFound { .. }
        | Error::UnknownTransfer { .. }
        | Error::UnknownLinkedContract { .. }
        | Error::NoConsignment
        | Error::NoMedia
        | Error::OperationNotFound => ErrorClass::NotFound,

        // -- specific, actionable input problems -----------------------------
        Error::InvalidAddress { .. } => ErrorClass::InvalidAddress,
        Error::InsufficientBitcoins { .. } => ErrorClass::NotEnoughBalance,
        Error::InsufficientAllocationSlots => ErrorClass::NeedMoreUtxos,
        Error::InsufficientAssignments { .. } => ErrorClass::NotEnoughAssets,

        Error::InvalidFeeRate { .. } | Error::MaxFeeExceeded { .. } | Error::MinFeeNotMet { .. } => {
            ErrorClass::InvalidFeeRate
        }

        Error::InvalidPsbt { .. }
        | Error::CannotCombinePsbts
        | Error::CannotFinalizePsbt
        | Error::TooManySignaturesInPsbt
        | Error::PsbtInspection { .. } => ErrorClass::InvalidPsbt,

        Error::InvalidInvoice { .. }
        | Error::InvalidProxyProtocol { .. }
        | Error::InvalidRecipientData { .. }
        | Error::InvalidRecipientID
        | Error::InvalidRecipientMap
        | Error::InvalidRecipientNetwork
        | Error::InvalidTransportEndpoint { .. }
        | Error::InvalidTransportEndpoints { .. }
        | Error::InvoiceExpired
        | Error::NoValidTransportEndpoint
        | Error::RecipientIDDuplicated
        | Error::UnsupportedTransportType => ErrorClass::InvalidRecipient,

        // -- the request clashes with the current state ----------------------
        Error::AllocationsAlreadyAvailable
        | Error::AssetAlreadyKnown { .. }
        | Error::CannotAbortPendingVanillaTx
        | Error::CannotChangeOnline
        | Error::CannotDeleteBatchTransfer
        | Error::CannotEndTransfer { .. }
        | Error::CannotFailBatchTransfer
        | Error::CannotProvideOutOfBandAck { .. }
        | Error::CannotProvideOutOfBandConsignment { .. }
        | Error::CannotReuseAddress { .. }
        | Error::FileAlreadyExists { .. }
        | Error::InvoiceNotReserved
        | Error::InvoiceQuotaExceeded
        | Error::LastMintRight
        | Error::MintLockNotFound { .. }
        | Error::MultisigLegacyOperation { .. }
        | Error::MultisigOperationInProgress
        | Error::MultisigTransferStatusMismatch
        | Error::OperationExpired
        | Error::ProxyCannotChange { .. }
        | Error::ProxyTooManyMedia
        | Error::ProxyTxAlreadyReleased
        | Error::RecipientIDAlreadyUsed
        | Error::SendCancelled
        | Error::SignedTxCleared
        | Error::TransferIDDeleted
        | Error::TransferIDInUse
        | Error::WalletAlreadyOpen { .. }
        | Error::WalletDirAlreadyExists { .. }
        | Error::WalletSettingMismatch { .. } => ErrorClass::Conflict,

        // -- asked for something this wallet cannot do -----------------------
        Error::CannotUseSchemaOnMainnet { .. }
        // The asset's bridge lives on an EVM chain this node has no RPC for.
        | Error::NoEvmRpcUrl { .. }
        | Error::NoSupportedSchemas
        | Error::UnsupportedAddressReuse { .. }
        | Error::UnsupportedBackupVersion { .. }
        | Error::UnsupportedBurn { .. }
        | Error::UnsupportedInflation { .. }
        | Error::UnsupportedLayer1 { .. }
        | Error::UnsupportedLink { .. }
        | Error::UnsupportedMint { .. }
        | Error::UnsupportedSchema { .. }
        | Error::UnsupportedWalletManifestVersion { .. }
        // A watch-only wallet cannot sign: use the begin/end routes.
        | Error::WatchOnly => ErrorClass::Unsupported,

        // -- a dependency is down or unreachable -----------------------------
        Error::CannotEstimateFees
        | Error::FailedBdkSync { .. }
        | Error::FailedBroadcast { .. }
        | Error::FailedIssuance { .. }
        | Error::Indexer { .. }
        | Error::MultisigHubService { .. }
        | Error::Network { .. }
        | Error::Offline
        | Error::OnlineNeeded
        | Error::Proxy { .. }
        | Error::ProxyDraining
        | Error::RejectListService { .. }
        | Error::RestClientBuild { .. } => ErrorClass::Unavailable,

        // -- our fault -------------------------------------------------------
        Error::Database { .. }
        | Error::Inconsistency { .. }
        | Error::InexistentDataDir
        | Error::InexistentWalletManifest { .. }
        | Error::Internal { .. }
        | Error::IO { .. }
        | Error::WalletRestoreIncomplete { .. }
        | Error::MultisigCannotMarkOperationProcessed { .. }
        | Error::MultisigCannotRespondToOperation { .. }
        | Error::MultisigUnexpectedData { .. }
        | Error::RgbInspection { .. }
        | Error::NoClaimResolver
        | Error::NoRejectListResolver
        // Node configuration: the EVM RPC and the proxy auth keys are ours.
        | Error::DuplicateProxyAuthKey { .. }
        | Error::EvmChainIdMismatch { .. }
        | Error::InvalidEvmRpcUrl { .. }
        | Error::InvalidEvmChain { .. }
        | Error::InvalidProxyAuthKey { .. }
        | Error::InvalidProxyAuthSignature => ErrorClass::Internal,

        // -- everything else is invalid request data -------------------------
        Error::AssetIdMismatch { .. }
        | Error::BitcoinNetworkMismatch
        | Error::CannotLinkToItself
        | Error::ConsignmentRejected { .. }
        | Error::ConsignmentValidationFailed { .. }
        | Error::EmptyFile { .. }
        | Error::ExpirationInvalid
        | Error::FileTooLarge { .. }
        | Error::HashMismatch
        | Error::FingerprintMismatch
        | Error::InvalidAmountZero
        | Error::InvalidAssignment
        | Error::InvalidAttachments { .. }
        | Error::InvalidBeforeBlock { .. }
        | Error::InvalidBitcoinKeys
        | Error::InvalidBitcoinNetwork { .. }
        | Error::InvalidColoringInfo { .. }
        | Error::InvalidBurnReason { .. }
        | Error::InvalidConsignment
        | Error::InvalidContentSignature
        | Error::InvalidContract { .. }
        | Error::InvalidContractId { .. }
        | Error::InvalidCosigner { .. }
        | Error::InvalidDetails { .. }
        | Error::InvalidElectrum { .. }
        | Error::InvalidEncryptedBlob { .. }
        | Error::InvalidEndpointAuthSignature
        | Error::InvalidEstimationBlocks
        | Error::InvalidEvmContractAddress { .. }
        | Error::InvalidExpiration
        | Error::InvalidFilePath { .. }
        | Error::InvalidFingerprint
        | Error::InvalidIndexer { .. }
        | Error::InvalidLinkedContract { .. }
        | Error::InvalidMnemonic { .. }
        | Error::InvalidMultisigThreshold { .. }
        | Error::InvalidName { .. }
        | Error::InvalidPrecision { .. }
        | Error::InvalidPubkey { .. }
        | Error::InvalidQuota { .. }
        | Error::InvalidRejectList { .. }
        | Error::InvalidRejectListUrl { .. }
        | Error::InvalidTicker { .. }
        | Error::InvalidTxid
        | Error::InvalidVanillaKeychain
        | Error::InvalidWitnessVersion { .. }
        // The mint will never be confirmed.
        | Error::MintLockExpired { .. }
        | Error::MultisigUserNotCosigner
        | Error::NoBurnAmount
        | Error::NoCosignersSupplied
        | Error::NoInflationAmounts
        | Error::NoIssuanceAmounts
        | Error::NoKeysSupplied
        | Error::NoMaxAllocationsPerUtxo
        | Error::NoMintRights
        | Error::NoReceiveAmount
        | Error::OffchainTxidNotFound { .. }
        | Error::OutputBelowDustLimit
        | Error::TooHighInflationAmounts
        | Error::TooHighIssuanceAmounts
        | Error::TooManyCosigners
        | Error::UnknownRgbSchema { .. }
        | Error::WrongOperation { .. }
        | Error::WrongPassword => ErrorClass::BadInput,
    }
}

/// Log a wallet failure at a level that matches its class.
///
/// Bad input from a client is a `warn`, not an `error`: it needs no operator
/// action and must not drown out real failures. Takes the error first, then
/// the usual `log!` arguments: `log_rgb_err!(err, "send begin: wid={id}")`.
#[macro_export]
macro_rules! log_rgb_err {
    ($err:expr, $($arg:tt)+) => {
        if $crate::wallet::classify(&$err).is_client_error() {
            log::warn!($($arg)+)
        } else {
            log::error!($($arg)+)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_request_data_is_a_client_error() {
        let err = Error::InvalidFeeRate {
            details: "value under minimum 1".to_string(),
        };
        assert_eq!(classify(&err), ErrorClass::InvalidFeeRate);
        assert!(classify(&err).is_client_error());
        assert_eq!(error_kind(&err), "InvalidFeeRate");
    }

    #[test]
    fn our_failures_stay_internal() {
        let err = Error::Internal {
            details: "wallet thread is dead".to_string(),
        };
        assert_eq!(classify(&err), ErrorClass::Internal);
        assert!(!classify(&err).is_client_error());
    }

    #[test]
    fn unreachable_dependencies_are_not_client_errors() {
        let err = Error::Indexer {
            details: "connection refused".to_string(),
        };
        assert_eq!(classify(&err), ErrorClass::Unavailable);
        assert!(!classify(&err).is_client_error());
    }
}
