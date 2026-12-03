use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::RwLock;

use rgb_lib::wallet;
use rgb_lib::wallet::{RgbWalletOpsOffline, RgbWalletOpsOnline};
use tokio::sync::{mpsc, oneshot};

use super::Config;
use super::RgbWalletState;
use super::models::*;
use crate::log_rgb_err;

type ResultChan<T> = oneshot::Sender<RResult<T>>;

pub(crate) enum WalletCmd {
    Refresh {},
    RefreshWallet {
        resp: ResultChan<()>,
    },
    DropWallet {
        resp: ResultChan<()>,
    },
    Stop {
        resp: ResultChan<()>,
    },
    WalletInfo {
        resp: ResultChan<Info>,
    },
    /// Make or restore a wallet that signs inside the node.
    #[cfg(feature = "server-signing")]
    AddFullWallet {
        mnemonic: Option<String>,
        resp: ResultChan<rgb_lib::keys::Keys>,
    },
    /// One-call operations: begin, sign and end inside the node. They need a
    /// wallet made by `AddFullWallet`.
    #[cfg(feature = "server-signing")]
    SendSigned {
        req: SendBeginReq,
        resp: ResultChan<wallet::OperationResult>,
    },
    #[cfg(feature = "server-signing")]
    BurnSigned {
        req: BurnBeginReq,
        resp: ResultChan<wallet::OperationResult>,
    },
    #[cfg(feature = "server-signing")]
    InflateSigned {
        req: InflateBeginReq,
        resp: ResultChan<wallet::OperationResult>,
    },
    #[cfg(feature = "server-signing")]
    SendBtcSigned {
        req: SendBtcReq,
        resp: ResultChan<String>,
    },
    #[cfg(feature = "server-signing")]
    CreateUtxosSigned {
        req: CreateUtxoBeginReq,
        resp: ResultChan<u8>,
    },
    Backup {
        password: String,
        resp: ResultChan<BackupPath>,
    },
    Address {
        resp: ResultChan<AddressRes>,
    },
    Assets {
        resp: ResultChan<wallet::Assets>,
    },
    Transfers {
        resp: ResultChan<Vec<wallet::Transfer>>,
    },
    FailTransfer {
        batch_transfer_idx: Option<i32>,
        no_asset_only: bool,
        skip_sync: bool,
        resp: ResultChan<bool>,
    },
    TransfersFiltered {
        asset_id: Option<String>,
        batch_transfer_idx: Option<i32>,
        txid: Option<String>,
        resp: ResultChan<Vec<wallet::Transfer>>,
    },
    TransfersByRecipient {
        recipient_id: String,
        resp: ResultChan<Option<wallet::Transfer>>,
    },
    Transactions {
        resp: ResultChan<Vec<wallet::Transaction>>,
    },
    ListUnspends {
        resp: ResultChan<Vec<wallet::Unspent>>,
    },
    AssetInfo {
        asset_id: String,
        resp: ResultChan<wallet::Metadata>,
    },
    GetReceivedMint {
        recipient_id: String,
        resp: ResultChan<Option<wallet::ReceivedMint>>,
    },
    InspectPsbt {
        psbt: String,
        resp: ResultChan<wallet::PsbtInspection>,
    },
    BtcBalance {
        resp: ResultChan<wallet::BtcBalance>,
    },
    TokenBalance {
        asset_id: String,
        resp: ResultChan<wallet::Balance>,
    },
    Receive {
        kind: ReceiveKind,
        req: ReceiveReq,
        resp: ResultChan<wallet::ReceiveData>,
    },
    IssueNiaToken {
        req: IssueNiaReq,
        resp: ResultChan<wallet::AssetNIA>,
    },
    IssueIfaToken {
        req: IssueIfaReq,
        resp: ResultChan<wallet::AssetIFA>,
    },
    IssueBfaToken {
        req: IssueBfaReq,
        resp: ResultChan<wallet::AssetBFA>,
    },
    MintBegin {
        req: MintBeginReq,
        resp: ResultChan<wallet::MintBeginResult>,
    },
    MintEnd {
        psbt: String,
        resp: ResultChan<wallet::OperationResult>,
    },
    LinkBegin {
        req: LinkBeginReq,
        resp: ResultChan<wallet::LinkBeginResult>,
    },
    LinkEnd {
        psbt: String,
        resp: ResultChan<wallet::OperationResult>,
    },
    InflateBegin {
        req: InflateBeginReq,
        resp: ResultChan<String>,
    },
    InflateEnd {
        psbt: String,
        resp: ResultChan<wallet::OperationResult>,
    },
    CreateUtxoBegin {
        req: CreateUtxoBeginReq,
        resp: ResultChan<String>,
    },
    CreateUtxoEnd {
        psbt: String,
        resp: ResultChan<usize>,
    },
    SendBegin {
        req: SendBeginReq,
        resp: ResultChan<String>,
    },
    SendEnd {
        psbt: String,
        resp: ResultChan<wallet::OperationResult>,
    },
    BurnBegin {
        req: BurnBeginReq,
        resp: ResultChan<String>,
    },
    BurnEnd {
        psbt: String,
        resp: ResultChan<wallet::OperationResult>,
    },
    GetConsignment {
        req: GetConsignmentReq,
        resp: ResultChan<GetConsignmentRes>,
    },
    SendBtcBegin {
        req: SendBtcReq,
        resp: ResultChan<String>,
    },
    SendBtcEnd {
        psbt: String,
        resp: ResultChan<String>,
    },
    ListPendingVanillaTxs {
        resp: ResultChan<Vec<wallet::PendingVanillaTx>>,
    },
    AbortPendingVanillaTx {
        txid: String,
        resp: ResultChan<()>,
    },
    AddReadOnlyWallet {
        xpub_colored: String,
        xpub_vanilla: String,
        master_fingerprint: String, // wallet id
        resp: ResultChan<bool>,
    },
}

impl std::fmt::Display for WalletCmd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            WalletCmd::Refresh { .. } => "Refresh",
            WalletCmd::RefreshWallet { .. } => "RefreshWallet",
            WalletCmd::DropWallet { .. } => "DropWallet",
            WalletCmd::Stop { .. } => "Stop",
            WalletCmd::WalletInfo { .. } => "WalletInfo",
            WalletCmd::Backup { .. } => "Backup",
            WalletCmd::Address { .. } => "Address",
            WalletCmd::Assets { .. } => "Assets",
            WalletCmd::Transfers { .. } => "Transfers",
            WalletCmd::FailTransfer { .. } => "FailTransfer",
            WalletCmd::TransfersFiltered { .. } => "TransfersFiltered",
            WalletCmd::TransfersByRecipient { .. } => "TransfersByRecipient",
            WalletCmd::Transactions { .. } => "Transactions",
            WalletCmd::ListUnspends { .. } => "ListUnspends",
            WalletCmd::AssetInfo { .. } => "AssetInfo",
            WalletCmd::GetReceivedMint { .. } => "GetReceivedMint",
            WalletCmd::InspectPsbt { .. } => "InspectPsbt",
            WalletCmd::BtcBalance { .. } => "BtcBalance",
            WalletCmd::TokenBalance { .. } => "TokenBalance",
            WalletCmd::Receive { .. } => "Receive",
            WalletCmd::IssueNiaToken { .. } => "IssueNiaToken",
            WalletCmd::IssueIfaToken { .. } => "IssueIfaToken",
            WalletCmd::IssueBfaToken { .. } => "IssueBfaToken",
            WalletCmd::MintBegin { .. } => "MintBegin",
            WalletCmd::MintEnd { .. } => "MintEnd",
            WalletCmd::LinkBegin { .. } => "LinkBegin",
            WalletCmd::LinkEnd { .. } => "LinkEnd",
            WalletCmd::InflateBegin { .. } => "InflateBegin",
            WalletCmd::InflateEnd { .. } => "InflateEnd",
            WalletCmd::CreateUtxoBegin { .. } => "CreateUtxoBegin",
            WalletCmd::CreateUtxoEnd { .. } => "CreateUtxoEnd",
            WalletCmd::SendBegin { .. } => "SendBegin",
            WalletCmd::SendEnd { .. } => "SendEnd",
            WalletCmd::BurnBegin { .. } => "BurnBegin",
            WalletCmd::BurnEnd { .. } => "BurnEnd",
            WalletCmd::GetConsignment { .. } => "GetConsignment",
            WalletCmd::SendBtcBegin { .. } => "SendBtcBegin",
            WalletCmd::SendBtcEnd { .. } => "SendBtcEnd",
            WalletCmd::ListPendingVanillaTxs { .. } => "ListPendingVanillaTxs",
            WalletCmd::AbortPendingVanillaTx { .. } => "AbortPendingVanillaTx",
            WalletCmd::AddReadOnlyWallet { .. } => "AddReadOnlyWallet",
            #[cfg(feature = "server-signing")]
            WalletCmd::AddFullWallet { .. } => "AddFullWallet",
            #[cfg(feature = "server-signing")]
            WalletCmd::SendSigned { .. } => "SendSigned",
            #[cfg(feature = "server-signing")]
            WalletCmd::BurnSigned { .. } => "BurnSigned",
            #[cfg(feature = "server-signing")]
            WalletCmd::InflateSigned { .. } => "InflateSigned",
            #[cfg(feature = "server-signing")]
            WalletCmd::SendBtcSigned { .. } => "SendBtcSigned",
            #[cfg(feature = "server-signing")]
            WalletCmd::CreateUtxosSigned { .. } => "CreateUtxosSigned",
        };
        write!(f, "{}", name)
    }
}

pub(crate) struct WalletThread {
    pub(crate) cfg: Config,
    pub(crate) rx: mpsc::Receiver<(Option<String>, WalletCmd)>,
}

impl WalletThread {
    pub(crate) fn new(cfg: Config) -> (Self, mpsc::Sender<(Option<String>, WalletCmd)>) {
        let (tx, rx) = mpsc::channel::<(Option<String>, WalletCmd)>(256);

        let wt = WalletThread { cfg, rx };
        (wt, tx)
    }

    pub(crate) fn spawn(mut self) {
        log::info!("Starting wallet manager");

        let multi_wstate = Arc::new(RwLock::new(
            BTreeMap::<String, Arc<Mutex<RgbWalletState>>>::new(),
        ));

        while let Some((ido, cmd)) = self.rx.blocking_recv() {
            let cfg_base = self.cfg.clone();
            log::debug!("new command: wid={:?} cmd={}", ido, cmd);

            match cmd {
                // --- Commands that MODIFY the Map (Write Lock) ---
                WalletCmd::AddReadOnlyWallet {
                    xpub_colored,
                    xpub_vanilla,
                    master_fingerprint,
                    resp,
                } => {
                    if multi_wstate
                        .read()
                        .unwrap()
                        .contains_key(&master_fingerprint)
                    {
                        let _ = resp.send(Ok(true));
                        continue;
                    }

                    let w = RgbWalletState::new_ro_wallet(
                        &cfg_base,
                        xpub_colored,
                        xpub_vanilla,
                        master_fingerprint.clone(),
                        None,
                    );
                    match w {
                        Ok(wallet) => {
                            multi_wstate
                                .write()
                                .unwrap()
                                .insert(master_fingerprint, Arc::new(Mutex::new(wallet)));
                            let _ = resp.send(Ok(true));
                        }
                        Err(err) => {
                            let _ = resp.send(Err(err));
                        }
                    }
                }

                #[cfg(feature = "server-signing")]
                WalletCmd::AddFullWallet { mnemonic, resp } => {
                    let net = cfg_base.net();
                    let keys = match mnemonic {
                        Some(m) => rgb_lib::keys::restore_keys(
                            net,
                            m,
                            rgb_lib::keys::WitnessVersion::Taproot,
                        ),
                        None => Ok(rgb_lib::keys::generate_keys(
                            net,
                            rgb_lib::keys::WitnessVersion::Taproot,
                        )),
                    };
                    let keys = match keys {
                        Ok(keys) => keys,
                        Err(err) => {
                            let _ = resp.send(Err(err));
                            continue;
                        }
                    };
                    let id = keys.master_fingerprint.clone();
                    let existing = multi_wstate.read().unwrap().get(&id).cloned();
                    if let Some(existing) = existing {
                        if !existing.lock().unwrap().read_only {
                            // Same mnemonic again (for example a client
                            // retry): nothing to do.
                            let _ = resp.send(Ok(keys));
                            continue;
                        }
                        // A normal call with these headers loaded the wallet
                        // as watch-only first (for example a poll after a
                        // restart). Replace it: the caller proves ownership
                        // with the mnemonic.
                        multi_wstate.write().unwrap().remove(&id);
                        log::info!("replacing watch-only wallet with a full wallet: wid={id}");
                    }
                    match RgbWalletState::new_full_wallet(&cfg_base, keys.clone()) {
                        Ok(wallet) => {
                            multi_wstate
                                .write()
                                .unwrap()
                                .insert(id, Arc::new(Mutex::new(wallet)));
                            let _ = resp.send(Ok(keys));
                        }
                        Err(err) => {
                            log::error!("add full wallet: error={err:?}");
                            let _ = resp.send(Err(err));
                        }
                    }
                }

                WalletCmd::WalletInfo { resp } => {
                    // Clone the Arcs out of the map to release the Read lock immediately
                    let wallets: Vec<_> = multi_wstate
                        .read()
                        .unwrap()
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();

                    let mut info = Info {
                        status: true,
                        wallets: Vec::new(),
                    };
                    for (id, wallet_lock) in wallets {
                        let wallet = wallet_lock.lock().unwrap();

                        info.wallets.push(WalletInfo {
                            wallet_id: id.clone(),
                            master_xpub: wallet.master_xpub.clone(),
                            fingerprint: wallet.id.clone(),
                            read_only: wallet.read_only,
                        });
                    }
                    let _ = resp.send(Ok(info));
                }

                WalletCmd::DropWallet { resp } => {
                    if let Some(id) = &ido {
                        multi_wstate.write().unwrap().remove(id);
                        log::info!("dropped wallet: wid={id}");
                    }
                    let _ = resp.send(Ok(()));
                }

                WalletCmd::Stop { resp } => {
                    multi_wstate.write().unwrap().clear();
                    let _ = resp.send(Ok(()));
                    return; // Shutdown loop
                }

                WalletCmd::Refresh {} => {
                    // Clone the Arcs out of the map to release the Read lock immediately
                    let wallets: Vec<_> = multi_wstate
                        .read()
                        .unwrap()
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();

                    for (id, wallet_lock) in wallets {
                        let mut wallet = wallet_lock.lock().unwrap();
                        if let Err(err) = wallet.refresh() {
                            log::error!("Refresh failed for {id}: {err:?}");
                        }
                    }
                }

                // --- All other commands (Address, etc.) ---
                _ => {
                    let id = match ido {
                        Some(id) => id,
                        None => {
                            log::error!("Command {} requires a wallet ID", cmd);
                            continue;
                        }
                    };

                    let wallet_opt = multi_wstate.read().unwrap().get(&id).cloned();
                    if let Some(wallet_state) = wallet_opt {
                        handle_wallet_cmd(wallet_state, id.clone(), cmd);
                    } else {
                        log::warn!("Wallet not found: {id}");
                    }
                }
            }
        }
    }
}

fn handle_wallet_cmd(wallet_state: Arc<Mutex<RgbWalletState>>, id: String, cmd: WalletCmd) {
    log::debug!("handle cmd: wid={}, cmd={}", id, cmd);
    match cmd {
        WalletCmd::Backup { password, resp } => {
            let filename = format!("rgb-wallet.{}.rgb-lib_backup", id);
            let backup_path = std::env::temp_dir().join(&filename);
            let backup_path = backup_path.to_str().unwrap_or_default();

            let _ = std::fs::remove_file(backup_path);

            log::info!("backup path: {}", backup_path);

            match wallet_state
                .lock()
                .unwrap()
                .wallet
                .backup(backup_path, &password)
            {
                Ok(_) => resp
                    .send(Ok(BackupPath {
                        filename,
                        path: backup_path.into(),
                    }))
                    .is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "get wallet backup : wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::Address { resp } => match wallet_state.lock().unwrap().wallet.get_address() {
            Ok(a) => resp.send(Ok(AddressRes { address: a })).is_ok(),
            Err(err) => {
                log_rgb_err!(err, "get address: wid={id} error={:?}", err);
                resp.send(Err(err)).is_ok()
            }
        },
        WalletCmd::FailTransfer {
            batch_transfer_idx,
            no_asset_only,
            skip_sync,
            resp,
        } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            match w
                .wallet
                .fail_transfers(wo, batch_transfer_idx, no_asset_only, skip_sync)
            {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "fail transfer: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::Transfers { resp } => {
            match wallet_state
                .lock()
                .unwrap()
                .wallet
                .list_transfers(wallet::AssetFilter::AnyOrNone, wallet::TransferScope::All)
            {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "list transfers: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::TransfersFiltered {
            asset_id,
            batch_transfer_idx,
            txid,
            resp,
        } => {
            let filter = match &asset_id {
                Some(asset_id) => wallet::AssetFilter::Id(asset_id.clone()),
                None => wallet::AssetFilter::AnyOrNone,
            };
            let scope = match txid {
                Some(ref txid) => wallet::TransferScope::Txid(txid.clone()),
                None => match batch_transfer_idx {
                    Some(idx) => wallet::TransferScope::BatchTransfer(idx),
                    None => wallet::TransferScope::All,
                },
            };
            match wallet_state
                .lock()
                .unwrap()
                .wallet
                .list_transfers(filter, scope)
            {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(
                        err,
                        "list transfers: wid={id} asset={asset_id:?} batch={batch_transfer_idx:?} txid={txid:?} error={:?}",
                        err
                    );
                    resp.send(Err(err)).is_ok()
                }
            }
        }

        WalletCmd::TransfersByRecipient { recipient_id, resp } => {
            match wallet_state
                .lock()
                .unwrap()
                .wallet
                .list_transfers(wallet::AssetFilter::AnyOrNone, wallet::TransferScope::All)
                .map(|transfers| {
                    transfers
                        .into_iter()
                        .find(|t| t.recipient_id.as_deref() == Some(recipient_id.as_str()))
                }) {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(
                        err,
                        "list transfers by asset: wid={id} recipient={recipient_id} error={:?}",
                        err
                    );
                    resp.send(Err(err)).is_ok()
                }
            }
        }

        WalletCmd::Transactions { resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            match w.wallet.list_transactions(Some(wo), false) {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "list transactions: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }

        WalletCmd::ListUnspends { resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            match w.wallet.list_unspents(Some(wo), false, false) {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "list unspends: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::Assets { resp } => {
            match wallet_state.lock().unwrap().wallet.list_assets(Vec::new()) {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "list assets: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::AssetInfo { asset_id, resp } => {
            match wallet_state
                .lock()
                .unwrap()
                .wallet
                .get_asset_metadata(asset_id.clone())
            {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "get asset: wid={id} asset={asset_id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::GetReceivedMint { recipient_id, resp } => {
            match wallet_state
                .lock()
                .unwrap()
                .wallet
                .get_received_mint(recipient_id)
            {
                Ok(val) => resp.send(Ok(val.into_iter().next())).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "get received mint: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::InspectPsbt { psbt, resp } => {
            match wallet_state.lock().unwrap().wallet.inspect_psbt(psbt) {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "inspect PSBT: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::BtcBalance { resp } => {
            let mut w = wallet_state.lock().unwrap();

            match w.balance_btc() {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "btc balance: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::TokenBalance { asset_id, resp } => {
            match wallet_state.lock().unwrap().balance_token(&asset_id) {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(
                        err,
                        "token balance: wid={id} asset={asset_id} error={:?}",
                        err
                    );
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::Receive { kind, req, resp } => {
            let duration_seconds = req.duration_seconds();
            match wallet_state.lock().unwrap().receive_token(
                kind,
                req.asset_id,
                req.assignment,
                duration_seconds,
                req.min_confirmations,
            ) {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "receive: wid={id} kind={kind:?} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::CreateUtxoBegin { req, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            match w.wallet.create_utxos_begin(
                wo,
                req.up_to,
                req.num,
                req.size,
                req.fee_rate,
                false,
                false,
            ) {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "create utxo begin: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::CreateUtxoEnd { psbt, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            match w.wallet.create_utxos_end(wo, psbt) {
                Ok(val) => resp.send(Ok(val as usize)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "create utxo end: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::SendBegin { req, resp } => {
            let expiration_timestamp = match req.expiration() {
                Ok(expiration) => expiration,
                Err(err) => {
                    log_rgb_err!(err, "send begin: wid={id} error={:?}", err);
                    let _ = resp.send(Err(err));
                    return;
                }
            };
            let recipient_map: std::collections::HashMap<String, Vec<wallet::Recipient>> = req
                .recipient_map
                .into_iter()
                .map(|(asset_id, recipients)| {
                    (asset_id, recipients.into_iter().map(Into::into).collect())
                })
                .collect();
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let sender_proxy = w.sender_proxy.clone();
            match w.wallet.send_begin(
                wo,
                recipient_map,
                req.donation,
                req.fee_rate,
                req.min_confirmations,
                expiration_timestamp,
                sender_proxy,
                false,
            ) {
                Ok(val) => resp.send(Ok(val.psbt)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "send begin: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::SendEnd { psbt, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            match w.wallet.send_end(wo, psbt) {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "send end: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::BurnBegin { req, resp } => {
            let burn_reason = req.burn_reason();
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            match w.wallet.burn_begin(
                wo,
                req.asset_id,
                req.amount,
                burn_reason,
                req.fee_rate,
                req.min_confirmations,
                false,
            ) {
                Ok(val) => resp.send(Ok(val.psbt)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "burn begin: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::BurnEnd { psbt, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            match w.wallet.burn_end(wo, psbt) {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "burn end: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::GetConsignment { req, resp } => {
            let res = req.validate_txid().and_then(|()| {
                let w = wallet_state.lock().unwrap();
                // Only an asset this wallet knows may name a path under it.
                w.wallet.get_asset_metadata(req.asset_id.clone())?;
                let path = w.wallet.get_send_consignment_path(&req.asset_id, &req.txid);
                match std::fs::read(path) {
                    Ok(bytes) => Ok(GetConsignmentRes {
                        bytes_hex: hex::encode(bytes),
                    }),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        Err(rgb_lib::Error::NoConsignment)
                    }
                    Err(e) => Err(e.into()),
                }
            });
            if let Err(err) = &res {
                log_rgb_err!(
                    err,
                    "get consignment: wid={id} asset={} txid={} error={:?}",
                    req.asset_id,
                    req.txid,
                    err
                );
            }
            resp.send(res).is_ok()
        }
        #[cfg(feature = "server-signing")]
        WalletCmd::SendSigned { req, resp } => {
            let expiration_timestamp = match req.expiration() {
                Ok(expiration) => expiration,
                Err(err) => {
                    log_rgb_err!(err, "send: wid={id} error={:?}", err);
                    let _ = resp.send(Err(err));
                    return;
                }
            };
            let recipient_map: std::collections::HashMap<String, Vec<wallet::Recipient>> = req
                .recipient_map
                .into_iter()
                .map(|(asset_id, recipients)| {
                    (asset_id, recipients.into_iter().map(Into::into).collect())
                })
                .collect();
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let sender_proxy = w.sender_proxy.clone();
            let res = w.wallet.send(
                wo,
                recipient_map,
                req.donation,
                req.fee_rate,
                req.min_confirmations,
                expiration_timestamp,
                sender_proxy,
            );
            if let Err(err) = &res {
                log_rgb_err!(err, "send: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        #[cfg(feature = "server-signing")]
        WalletCmd::BurnSigned { req, resp } => {
            let burn_reason = req.burn_reason();
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let res = w.wallet.burn(
                wo,
                req.asset_id,
                req.amount,
                burn_reason,
                req.fee_rate,
                req.min_confirmations,
            );
            if let Err(err) = &res {
                log_rgb_err!(err, "burn: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        #[cfg(feature = "server-signing")]
        WalletCmd::InflateSigned { req, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let res = w.wallet.inflate(
                wo,
                req.asset_id,
                req.inflation_amounts,
                req.fee_rate,
                req.min_confirmations,
            );
            if let Err(err) = &res {
                log_rgb_err!(err, "inflate: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        #[cfg(feature = "server-signing")]
        WalletCmd::SendBtcSigned { req, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let res = w
                .wallet
                .send_btc(wo, req.address, req.amount, req.fee_rate, false);
            if let Err(err) = &res {
                log_rgb_err!(err, "send btc: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        #[cfg(feature = "server-signing")]
        WalletCmd::CreateUtxosSigned { req, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let res = w
                .wallet
                .create_utxos(wo, req.up_to, req.num, req.size, req.fee_rate, false);
            if let Err(err) = &res {
                log_rgb_err!(err, "create utxos: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        WalletCmd::SendBtcBegin { req, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            match w
                .wallet
                .send_btc_begin(wo, req.address, req.amount, req.fee_rate, false, false)
            {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "send btc begin: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::SendBtcEnd { psbt, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            match w.wallet.send_btc_end(wo, psbt) {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "send btc end: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::ListPendingVanillaTxs { resp } => {
            match wallet_state
                .lock()
                .unwrap()
                .wallet
                .list_pending_vanilla_txs()
            {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "list pending vanilla txs: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::AbortPendingVanillaTx { txid, resp } => {
            match wallet_state
                .lock()
                .unwrap()
                .wallet
                .abort_pending_vanilla_tx(txid.clone())
            {
                Ok(()) => {
                    log::info!("aborted pending vanilla tx: wid={id} txid={txid}");
                    resp.send(Ok(())).is_ok()
                }
                Err(err) => {
                    log_rgb_err!(
                        err,
                        "abort pending vanilla tx: wid={id} txid={txid} error={:?}",
                        err
                    );
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::IssueNiaToken { req, resp } => {
            let w = wallet_state.lock().unwrap();
            match w
                .wallet
                .issue_asset_nia(req.ticker, req.name, req.precision, req.amounts)
            {
                Ok(val) => resp.send(Ok(val)).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "issue token: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        WalletCmd::IssueIfaToken { req, resp } => {
            let w = wallet_state.lock().unwrap();
            let res = w.wallet.issue_asset_ifa(
                req.ticker,
                req.name,
                req.precision,
                req.amounts,
                req.inflation_amounts,
                req.reject_list_url,
                false,
                None,
                false,
            );
            if let Err(err) = &res {
                log_rgb_err!(err, "issue IFA: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        WalletCmd::IssueBfaToken { req, resp } => {
            let w = wallet_state.lock().unwrap();
            let res = w.wallet.issue_asset_bfa(
                req.ticker,
                req.name,
                req.precision,
                req.mint_rights,
                req.chain_id,
                req.contract_address,
                req.reject_list_address,
                req.link_right,
                req.linked_from_contract,
                false,
            );
            if let Err(err) = &res {
                log_rgb_err!(err, "issue BFA: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        WalletCmd::MintBegin { req, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let res = w
                .sender_proxy
                .clone()
                .ok_or(rgb_lib::Error::NoValidTransportEndpoint)
                .and_then(|endpoint| {
                    w.wallet.mint_begin(
                        wo,
                        req.asset_id,
                        req.recipient.into(),
                        req.before_block,
                        req.fee_rate,
                        req.min_confirmations,
                        endpoint,
                    )
                });
            if let Err(err) = &res {
                log_rgb_err!(err, "mint begin: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        WalletCmd::MintEnd { psbt, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let res = w.wallet.mint_end(wo, psbt);
            if let Err(err) = &res {
                log_rgb_err!(err, "mint end: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        WalletCmd::LinkBegin { req, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let res = w.wallet.link_begin(
                wo,
                req.asset_id,
                req.linked_to_contract,
                req.fee_rate,
                req.min_confirmations,
                false,
                req.dry_run,
            );
            if let Err(err) = &res {
                log_rgb_err!(err, "link begin: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        WalletCmd::LinkEnd { psbt, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let res = w.wallet.link_end(wo, psbt);
            if let Err(err) = &res {
                log_rgb_err!(err, "link end: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        WalletCmd::InflateBegin { req, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let res = w
                .wallet
                .inflate_begin(
                    wo,
                    req.asset_id,
                    req.inflation_amounts,
                    req.fee_rate,
                    req.min_confirmations,
                    false,
                )
                .map(|res| res.psbt);
            if let Err(err) = &res {
                log_rgb_err!(err, "inflate begin: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        WalletCmd::InflateEnd { psbt, resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            let res = w.wallet.inflate_end(wo, psbt);
            if let Err(err) = &res {
                log_rgb_err!(err, "inflate end: wid={id} error={:?}", err);
            }
            resp.send(res).is_ok()
        }
        WalletCmd::RefreshWallet { resp } => {
            let mut w = wallet_state.lock().unwrap();
            let wo = w.wallet_online;
            match w.wallet.refresh(wo, None, Vec::new(), false) {
                Ok(_) => resp.send(Ok(())).is_ok(),
                Err(err) => {
                    log_rgb_err!(err, "refresh wallet: wid={id} error={:?}", err);
                    resp.send(Err(err)).is_ok()
                }
            }
        }
        _ => return, // TODO: response error or warning
    };
}
