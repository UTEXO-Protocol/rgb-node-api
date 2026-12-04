use crate::api_core::api_errors::{
    ApiError, ApiErrorCode, bad_requests, error_with, internal_server_error,
};
use crate::wallet::*;
use actix::fut::{Ready, ready};
use actix_web::FromRequest;
use actix_web::http::StatusCode;
use actix_web::web::{Bytes, Data, Json};
use serde::{Deserialize, Serialize};

const HEADER_XPUB_VAN: &str = "xpub-van";
const HEADER_XPUB_COL: &str = "xpub-col";
const HEADER_MASTER_FINGERPRINT: &str = "master-fingerprint";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct XWalletKey {
    xpub_col: String,
    xpub_van: String,
    master_fingerprint: String,
}

impl XWalletKey {
    fn from_headers(req: &actix_web::HttpRequest) -> Result<Self, ApiError> {
        let header = |name: &str| req.headers().get(name).and_then(|v| v.to_str().ok());
        match (
            header(HEADER_XPUB_COL),
            header(HEADER_XPUB_VAN),
            header(HEADER_MASTER_FINGERPRINT),
        ) {
            (Some(col), Some(van), Some(mf)) => Ok(XWalletKey {
                xpub_col: col.to_string(),
                xpub_van: van.to_string(),
                master_fingerprint: mf.to_string(),
            }),
            // Same JSON envelope as every other error the API returns.
            _ => Err(error_with(
                StatusCode::UNAUTHORIZED,
                ApiErrorCode::AccessDenied,
                "missing xpub-van/xpub-col/master-fingerprint header",
            )),
        }
    }
}

impl FromRequest for XWalletKey {
    type Error = actix_web::Error;
    type Future = Ready<Result<Self, Self::Error>>;

    fn from_request(
        req: &actix_web::HttpRequest,
        _payload: &mut actix_web::dev::Payload,
    ) -> Self::Future {
        ready(Self::from_headers(req).map_err(Into::into))
    }
}

/// Turn an `rgb_lib::Error` into an API error.
///
/// rgb-lib validates the request data (fee rate, amounts, recipients, PSBTs,
/// ...) inside the wallet, so most failures are the caller's, not ours: they
/// get a 4xx with the rgb-lib message and a `kind` detail holding the variant
/// name, so clients can react without parsing prose. Only genuine server-side
/// failures stay a 500 with an opaque message.
fn map_rgb_error(err: rgb_lib::Error) -> ApiError {
    let class = classify(&err);
    let kind = error_kind(&err);

    if class.is_client_error() {
        log::warn!("{kind}: {err:?}");
    } else {
        log::error!("{kind}: {err:?}");
    }

    let (http_code, code) = match class {
        ErrorClass::NotFound => (StatusCode::NOT_FOUND, ApiErrorCode::NotFound),
        ErrorClass::BadInput => (StatusCode::BAD_REQUEST, ApiErrorCode::BadInput),
        ErrorClass::InvalidAddress => (StatusCode::BAD_REQUEST, ApiErrorCode::InvalidAddress),
        ErrorClass::NotEnoughBalance => (StatusCode::BAD_REQUEST, ApiErrorCode::NotEnoughBalance),
        ErrorClass::NeedMoreUtxos => (StatusCode::BAD_REQUEST, ApiErrorCode::NeedMoreUtxos),
        ErrorClass::NotEnoughAssets => (StatusCode::BAD_REQUEST, ApiErrorCode::NotEnoughAssets),
        ErrorClass::InvalidFeeRate => (StatusCode::BAD_REQUEST, ApiErrorCode::InvalidFeeRate),
        ErrorClass::InvalidPsbt => (StatusCode::BAD_REQUEST, ApiErrorCode::InvalidPsbt),
        ErrorClass::InvalidRecipient => (StatusCode::BAD_REQUEST, ApiErrorCode::InvalidRecipient),
        ErrorClass::Conflict => (StatusCode::CONFLICT, ApiErrorCode::Conflict),
        ErrorClass::Unsupported => (StatusCode::BAD_REQUEST, ApiErrorCode::Unsupported),
        ErrorClass::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            ApiErrorCode::ServiceUnavailable,
        ),
        // Never leak internal details (db paths, stash state) to the client.
        ErrorClass::Internal => return internal_server_error().with_detail("kind", kind),
    };

    error_with(http_code, code, &err.to_string()).with_detail("kind", kind)
}

async fn derive_wctx(ctx: &WalletCtx, wallet_key: XWalletKey) -> Result<WalletCtx, ApiError> {
    ctx.for_ro_wallet(
        wallet_key.xpub_col,
        wallet_key.xpub_van,
        wallet_key.master_fingerprint,
    )
    .await
    .map_err(map_rgb_error)
}

#[derive(serde::Deserialize)]
pub struct DecodeInvoiceReq {
    pub invoice: String,
}

pub async fn decode_invoice(
    req: Json<DecodeInvoiceReq>,
) -> Result<Json<rgb_lib::wallet::InvoiceData>, ApiError> {
    let invoice = rgb_lib::wallet::Invoice::new(req.0.invoice).map_err(map_rgb_error)?;
    Ok(Json(invoice.invoice_data()))
}

#[cfg(feature = "server-signing")]
const HEADER_SIGNING_TOKEN: &str = "x-signing-token";

#[cfg(feature = "server-signing")]
/// The routes that keep keys and sign in the node are for private deployments:
/// they need the switch on and the shared secret in `x-signing-token`.
fn check_server_signing(
    ctx: &WalletCtx,
    headers: &actix_web::http::header::HeaderMap,
) -> Result<(), ApiError> {
    if !ctx.server_signing_enabled() {
        return Err(error_with(
            StatusCode::FORBIDDEN,
            ApiErrorCode::AccessDenied,
            "server-side signing is disabled (set allow_server_signing)",
        ));
    }
    let token = headers
        .get(HEADER_SIGNING_TOKEN)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if !ctx.signing_token_matches(token) {
        return Err(error_with(
            StatusCode::UNAUTHORIZED,
            ApiErrorCode::AccessDenied,
            "missing or wrong x-signing-token header",
        ));
    }
    Ok(())
}

#[cfg(feature = "server-signing")]
/// Runs before the other extractors, so a refused caller never makes the
/// server read a body or look at the wallet headers.
pub async fn signing_gate(
    req: actix_web::dev::ServiceRequest,
    next: actix_web::middleware::Next<impl actix_web::body::MessageBody + 'static>,
) -> Result<actix_web::dev::ServiceResponse<impl actix_web::body::MessageBody>, actix_web::Error> {
    let ctx = req
        .app_data::<Data<WalletCtx>>()
        .ok_or_else(|| actix_web::error::ErrorInternalServerError("no wallet context"))?;
    check_server_signing(ctx, req.headers())?;
    next.call(req).await
}

#[derive(serde::Serialize)]
pub struct RegisterRes {
    pub address: String,
    pub btc_balance: rgb_lib::wallet::BtcBalance,
}

#[derive(serde::Deserialize)]
pub struct AssetId {
    pub asset_id: String,
}

#[derive(serde::Deserialize)]
pub struct AssetBalanceReq {
    /// `assetId` is the pre-unification spelling, accepted for compatibility.
    #[serde(alias = "assetId")]
    pub asset_id: String,
}

/// Both filters are optional. With neither, every transfer is listed. With
/// both, a transfer must match both. Unknown fields are an error, so a typo
/// does not silently list everything.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListTransfersReq {
    #[serde(default)]
    pub asset_id: Option<String>,
    /// Only the transfers of this batch transfer.
    #[serde(default)]
    pub batch_transfer_idx: Option<i32>,
    /// Only the transfers anchored by this on-chain transaction. Combines
    /// with `asset_id` as an intersection; not with `batch_transfer_idx`.
    #[serde(default)]
    pub txid: Option<String>,
    /// Pagination and filters, as in RGB-Lightning-Node PR 161. When none of
    /// these is set the response keeps the legacy bare array.
    #[serde(default)]
    pub index_offset: Option<u64>,
    #[serde(default)]
    pub max_transfers: Option<u64>,
    #[serde(default)]
    pub status: Option<TransferStatusFilter>,
    #[serde(default)]
    pub created_after: Option<u64>,
    #[serde(default)]
    pub created_before: Option<u64>,
}

impl ListTransfersReq {
    fn wants_cursor(&self) -> bool {
        self.index_offset.is_some()
            || self.max_transfers.is_some()
            || self.status.is_some()
            || self.created_after.is_some()
            || self.created_before.is_some()
    }
}

/// Transfer status accepted by the filter. Mirrors rgb-lib's `TransferStatus`,
/// which the crate does not export.
#[derive(serde::Deserialize, serde::Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferStatusFilter {
    Initiated,
    WaitingCounterparty,
    WaitingSafeHeight,
    WaitingBroadcast,
    WaitingConfirmations,
    Settled,
    Failed,
}

impl TransferStatusFilter {
    fn matches(self, transfer: &rgb_lib::wallet::Transfer) -> bool {
        serde_json::to_value(self).ok() == serde_json::to_value(transfer.status).ok()
    }
}

#[derive(serde::Serialize)]
pub struct ListTransfersResponse {
    pub transfers: Vec<rgb_lib::wallet::Transfer>,
    pub first_index_offset: u64,
    pub last_index_offset: u64,
}

/// A cursor page when pagination/filter fields are sent, the legacy bare array
/// otherwise.
#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum ListTransfersPayload {
    All(Vec<rgb_lib::wallet::Transfer>),
    Cursor(ListTransfersResponse),
}

/// Default page size when pagination is requested without a max field.
const DEFAULT_PAGE_SIZE: u64 = 100;

fn parse_list_transactions_req(body: &Bytes) -> Result<ListTransactionsReq, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(ListTransactionsReq::default());
    }
    serde_json::from_slice(body)
        .map_err(|err| bad_requests(&format!("invalid transaction list body: {err}")))
}

fn filter_transactions_by_txid(
    list: Vec<rgb_lib::wallet::Transaction>,
    txid: Option<&str>,
) -> Vec<rgb_lib::wallet::Transaction> {
    match txid {
        Some(txid) => list.into_iter().filter(|tx| tx.txid == txid).collect(),
        None => list,
    }
}

#[derive(Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListTransactionsReq {
    /// Pagination, same cursor contract as `listtransfers`. With no field the
    /// response keeps the legacy bare array.
    #[serde(default)]
    pub txid: Option<String>,
    #[serde(default)]
    pub index_offset: Option<u64>,
    #[serde(default)]
    pub max_transactions: Option<u64>,
}

impl ListTransactionsReq {
    fn wants_cursor(&self) -> bool {
        self.index_offset.is_some() || self.max_transactions.is_some()
    }
}

#[derive(serde::Serialize)]
pub struct ListTransactionsResponse {
    pub transactions: Vec<rgb_lib::wallet::Transaction>,
    pub first_index_offset: u64,
    pub last_index_offset: u64,
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum ListTransactionsPayload {
    All(Vec<rgb_lib::wallet::Transaction>),
    Cursor(ListTransactionsResponse),
}

fn in_time_range(ts: u64, after: Option<u64>, before: Option<u64>) -> bool {
    after.is_none_or(|a| ts >= a) && before.is_none_or(|b| ts <= b)
}

/// Newest-first cursor pagination over `(index, value)` pairs. `index_offset`
/// is an exclusive upper bound (0 = start from the newest); returns the page
/// plus its first (newest) and last (oldest) index, both 0 when empty.
fn paginate_newest_first<T>(
    mut items: Vec<(u64, T)>,
    index_offset: u64,
    max: Option<u64>,
) -> (Vec<T>, u64, u64) {
    items.sort_by_key(|(idx, _)| std::cmp::Reverse(*idx));
    let matched = items
        .into_iter()
        .filter(|(idx, _)| index_offset == 0 || *idx < index_offset);
    let page: Vec<(u64, T)> = match max {
        Some(m) => matched.take(m as usize).collect(),
        None => matched.collect(),
    };
    let first = page.first().map(|(idx, _)| *idx).unwrap_or(0);
    let last = page.last().map(|(idx, _)| *idx).unwrap_or(0);
    (page.into_iter().map(|(_, v)| v).collect(), first, last)
}

#[derive(serde::Deserialize)]
pub struct Psbt {
    /// `signedPsbt` is the pre-unification spelling, accepted for compatibility.
    #[serde(alias = "signedPsbt")]
    pub signed_psbt: String,
}

#[derive(serde::Deserialize)]
pub struct SendAssetEndReq {
    pub signed_psbt: String,
}

#[derive(serde::Deserialize)]
pub struct FailTransfer {
    pub batch_transfer_idx: Option<i32>,
    #[serde(default)]
    pub no_asset_only: bool,
    #[serde(default)]
    pub skip_sync: bool,
}

#[derive(serde::Deserialize)]
pub struct AbortPendingVanillaTx {
    /// TXID of a transaction that `/wallet/listpendingvanillatxs` returns.
    pub txid: String,
}

#[derive(serde::Serialize)]
pub struct SendResult {
    pub txid: String,
    pub batch_transfer_idx: i32,
}

/// Every endpoint answers with a JSON object: a bare string, number, boolean or
/// `null` is awkward to type and parse in statically typed clients.
#[derive(serde::Serialize)]
pub struct PsbtRes {
    /// The unsigned PSBT, base64 encoded, to be signed by the client.
    pub psbt: String,
}

#[derive(serde::Serialize)]
pub struct CreateUtxosRes {
    /// How many UTXOs the finalized transaction created.
    pub created: usize,
}

#[derive(serde::Serialize)]
pub struct SendBtcRes {
    /// TXID of the broadcast transaction.
    pub txid: String,
}

#[derive(serde::Serialize)]
pub struct FailTransferRes {
    /// Whether any transfer changed to the failed status.
    pub changed: bool,
}

/// An operation that carries no data back. Kept as an (empty) object so fields
/// can be added later without breaking clients.
#[derive(serde::Serialize)]
pub struct EmptyRes {}

pub async fn register(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
) -> Result<Json<RegisterRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;

    let address = ctx.address().await.map_err(map_rgb_error)?;
    let btc_balance = ctx.balance_btc().await.map_err(map_rgb_error)?;

    Ok(Json(RegisterRes {
        address: address.address,
        btc_balance,
    }))
}

pub async fn address(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
) -> Result<Json<AddressRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;

    let address = ctx.address().await.map_err(map_rgb_error)?;
    Ok(Json(address))
}

pub async fn btc_balance(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
) -> Result<Json<rgb_lib::wallet::BtcBalance>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let btc_balance = ctx.balance_btc().await.map_err(map_rgb_error)?;
    Ok(Json(btc_balance))
}

pub async fn asset_balance(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<AssetBalanceReq>,
) -> Result<Json<rgb_lib::wallet::Balance>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;

    let balance = ctx
        .balance_token(&req.asset_id)
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(balance))
}

pub async fn list_unspents(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
) -> Result<Json<Vec<rgb_lib::wallet::Unspent>>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;

    let list = ctx.list_unspends().await.map_err(map_rgb_error)?;
    Ok(Json(list))
}

pub async fn list_assets(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
) -> Result<Json<rgb_lib::wallet::Assets>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let list = ctx.assets().await.map_err(map_rgb_error)?;
    Ok(Json(list))
}

pub async fn list_transfers(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<ListTransfersReq>,
) -> Result<Json<ListTransfersPayload>, ApiError> {
    if req.txid.is_some() && req.batch_transfer_idx.is_some() {
        return Err(bad_requests(
            "txid and batch_transfer_idx select different scopes; send only one",
        ));
    }

    let ctx = derive_wctx(&ctx, wallet_key).await?;

    let mut list = ctx
        .transfers_filtered(
            req.asset_id.clone(),
            req.batch_transfer_idx,
            req.txid.clone(),
        )
        .await
        .map_err(map_rgb_error)?;

    let payload = if req.wants_cursor() {
        list.retain(|t| {
            req.status.is_none_or(|s| s.matches(t))
                && in_time_range(t.created_at as u64, req.created_after, req.created_before)
        });
        let indexed = list.into_iter().map(|t| (t.idx as u64, t)).collect();
        let (transfers, first_index_offset, last_index_offset) = paginate_newest_first(
            indexed,
            req.index_offset.unwrap_or(0),
            Some(req.max_transfers.unwrap_or(DEFAULT_PAGE_SIZE)),
        );
        ListTransfersPayload::Cursor(ListTransfersResponse {
            transfers,
            first_index_offset,
            last_index_offset,
        })
    } else {
        ListTransfersPayload::All(list)
    };

    Ok(Json(payload))
}

pub async fn list_transactions(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    body: Bytes,
) -> Result<Json<ListTransactionsPayload>, ApiError> {
    let req = parse_list_transactions_req(&body)?;
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let list = ctx.transactions().await.map_err(map_rgb_error)?;
    let list = filter_transactions_by_txid(list, req.txid.as_deref());

    let payload = if req.wants_cursor() {
        // rgb-lib lists newest first and has no stable index; assign a
        // descending index so the cursor walks a consistent snapshot.
        let count = list.len() as u64;
        let indexed = list
            .into_iter()
            .enumerate()
            .map(|(i, tx)| (count - i as u64, tx))
            .collect();
        let (transactions, first_index_offset, last_index_offset) = paginate_newest_first(
            indexed,
            req.index_offset.unwrap_or(0),
            Some(req.max_transactions.unwrap_or(DEFAULT_PAGE_SIZE)),
        );
        ListTransactionsPayload::Cursor(ListTransactionsResponse {
            transactions,
            first_index_offset,
            last_index_offset,
        })
    } else {
        ListTransactionsPayload::All(list)
    };

    Ok(Json(payload))
}

pub async fn fail_transfers(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<FailTransfer>,
) -> Result<Json<FailTransferRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let changed = ctx
        .fail_transfer(req.batch_transfer_idx, req.no_asset_only, req.skip_sync)
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(FailTransferRes { changed }))
}

pub async fn create_utxos_begin(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<CreateUtxoBeginReq>,
) -> Result<Json<PsbtRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;

    let psbt = ctx.create_utxo_begin(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(PsbtRes { psbt }))
}

pub async fn create_utxos_end(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<Psbt>,
) -> Result<Json<CreateUtxosRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let created = ctx
        .create_utxo_end(req.signed_psbt.clone())
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(CreateUtxosRes { created }))
}

pub async fn issue_nia(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<IssueNiaReq>,
) -> Result<Json<rgb_lib::wallet::AssetNIA>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let asset = ctx.issue_nia_token(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(asset))
}

pub async fn issue_ifa(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<IssueIfaReq>,
) -> Result<Json<rgb_lib::wallet::AssetIFA>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let asset = ctx.issue_ifa_token(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(asset))
}

pub async fn issue_bfa(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<IssueBfaReq>,
) -> Result<Json<rgb_lib::wallet::AssetBFA>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    Ok(Json(
        ctx.issue_bfa_token(req.0).await.map_err(map_rgb_error)?,
    ))
}

pub async fn mint_begin(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<MintBeginReq>,
) -> Result<Json<rgb_lib::wallet::MintBeginResult>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    Ok(Json(ctx.mint_begin(req.0).await.map_err(map_rgb_error)?))
}

pub async fn mint_end(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<Psbt>,
) -> Result<Json<SendResult>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let res = ctx
        .mint_end(req.0.signed_psbt)
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(SendResult {
        txid: res.txid,
        batch_transfer_idx: res.batch_transfer_idx,
    }))
}

pub async fn link_begin(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<LinkBeginReq>,
) -> Result<Json<rgb_lib::wallet::LinkBeginResult>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    Ok(Json(ctx.link_begin(req.0).await.map_err(map_rgb_error)?))
}

pub async fn link_end(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<Psbt>,
) -> Result<Json<SendResult>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let res = ctx
        .link_end(req.0.signed_psbt)
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(SendResult {
        txid: res.txid,
        batch_transfer_idx: res.batch_transfer_idx,
    }))
}

pub async fn inflate_begin(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<InflateBeginReq>,
) -> Result<Json<PsbtRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let psbt = ctx.inflate_begin(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(PsbtRes { psbt }))
}

pub async fn inflate_end(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<Psbt>,
) -> Result<Json<SendResult>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let res = ctx
        .inflate_end(req.0.signed_psbt)
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(SendResult {
        txid: res.txid,
        batch_transfer_idx: res.batch_transfer_idx,
    }))
}

pub async fn send_begin(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<SendBeginReq>,
) -> Result<Json<PsbtRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let psbt = ctx.send_begin(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(PsbtRes { psbt }))
}

pub async fn send_end(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<SendAssetEndReq>,
) -> Result<Json<SendResult>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let res = ctx
        .send_end(req.signed_psbt.clone())
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(SendResult {
        txid: res.txid,
        batch_transfer_idx: res.batch_transfer_idx,
    }))
}

pub async fn burn_begin(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<BurnBeginReq>,
) -> Result<Json<PsbtRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let psbt = ctx.burn_begin(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(PsbtRes { psbt }))
}

pub async fn burn_end(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<Psbt>,
) -> Result<Json<SendResult>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let res = ctx
        .burn_end(req.signed_psbt.clone())
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(SendResult {
        txid: res.txid,
        batch_transfer_idx: res.batch_transfer_idx,
    }))
}

#[cfg(feature = "server-signing")]
/// Body of `/wallet/init`. The mnemonic is optional: without it the node makes one.
#[derive(serde::Deserialize, Default)]
struct InitReq {
    #[serde(default)]
    mnemonic: Option<String>,
}

#[cfg(feature = "server-signing")]
/// Make a wallet that keeps its keys in the node's memory and signs there.
/// With `mnemonic` it restores that wallet (call it again after a restart),
/// without one it makes new keys. The response holds the mnemonic and the three
/// values for the `xpub-van`, `xpub-col` and `master-fingerprint` headers.
pub async fn init(
    ctx: Data<WalletCtx>,
    body: actix_web::web::Bytes,
) -> Result<actix_web::HttpResponse, ApiError> {
    // No body at all means "make new keys". A body that does not parse is an
    // error, never a silent switch to new keys.
    let req: InitReq = if body.iter().all(u8::is_ascii_whitespace) {
        InitReq::default()
    } else {
        serde_json::from_slice(&body).map_err(|_| {
            error_with(
                StatusCode::BAD_REQUEST,
                ApiErrorCode::BadInput,
                "body must be a JSON object with an optional string field: mnemonic",
            )
        })?
    };
    let keys = ctx
        .init_full_wallet(req.mnemonic)
        .await
        .map_err(map_rgb_error)?;
    // The body holds a mnemonic: no cache may keep it.
    Ok(actix_web::HttpResponse::Ok()
        .insert_header((actix_web::http::header::CACHE_CONTROL, "no-store"))
        .json(keys))
}

#[cfg(feature = "server-signing")]
/// Send assets in one call: begin, sign inside the node, end.
pub async fn send(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<SendBeginReq>,
) -> Result<Json<SendResult>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let res = ctx.send_signed(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(SendResult {
        txid: res.txid,
        batch_transfer_idx: res.batch_transfer_idx,
    }))
}

#[cfg(feature = "server-signing")]
/// Burn assets in one call: begin, sign inside the node, end.
pub async fn burn(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<BurnBeginReq>,
) -> Result<Json<SendResult>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let res = ctx.burn_signed(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(SendResult {
        txid: res.txid,
        batch_transfer_idx: res.batch_transfer_idx,
    }))
}

#[cfg(feature = "server-signing")]
/// Inflate an IFA asset in one call: begin, sign inside the node, end.
pub async fn inflate(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<InflateBeginReq>,
) -> Result<Json<SendResult>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let res = ctx.inflate_signed(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(SendResult {
        txid: res.txid,
        batch_transfer_idx: res.batch_transfer_idx,
    }))
}

#[cfg(feature = "server-signing")]
/// Send BTC in one call: begin, sign inside the node, end.
pub async fn send_btc(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<SendBtcReq>,
) -> Result<Json<SendBtcRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let txid = ctx.send_btc_signed(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(SendBtcRes { txid }))
}

#[cfg(feature = "server-signing")]
/// Create UTXOs in one call: begin, sign inside the node, end.
pub async fn create_utxos(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<CreateUtxoBeginReq>,
) -> Result<Json<CreateUtxosRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let created = ctx
        .create_utxos_signed(req.0)
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(CreateUtxosRes {
        created: usize::from(created),
    }))
}

pub async fn get_asset_metadata(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<AssetId>,
) -> Result<Json<rgb_lib::wallet::Metadata>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let metadata = ctx.asset_info(&req.asset_id).await.map_err(map_rgb_error)?;
    Ok(Json(metadata))
}

pub async fn get_received_mint(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<GetReceivedMintReq>,
) -> Result<Json<GetReceivedMintRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let mint = ctx
        .get_received_mint(req.0.recipient_id)
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(GetReceivedMintRes { mint }))
}

pub async fn inspect_psbt(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<InspectPsbtReq>,
) -> Result<Json<rgb_lib::wallet::PsbtInspection>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let inspection = ctx.inspect_psbt(req.0.psbt).await.map_err(map_rgb_error)?;
    Ok(Json(inspection))
}

pub async fn get_consignment(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<GetConsignmentReq>,
) -> Result<Json<GetConsignmentRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let res = ctx.get_consignment(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(res))
}

pub async fn blind_receive(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<ReceiveReq>,
) -> Result<Json<rgb_lib::wallet::ReceiveData>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let res = ctx
        .receive_token(ReceiveKind::Blind, req.0)
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(res))
}

pub async fn witness_receive(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<ReceiveReq>,
) -> Result<Json<rgb_lib::wallet::ReceiveData>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let res = ctx
        .receive_token(ReceiveKind::Witness, req.0)
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(res))
}

pub async fn send_btc_begin(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<SendBtcReq>,
) -> Result<Json<PsbtRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let psbt = ctx.send_btc_begin(req.0).await.map_err(map_rgb_error)?;
    Ok(Json(PsbtRes { psbt }))
}

pub async fn send_btc_end(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<Psbt>,
) -> Result<Json<SendBtcRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let txid = ctx
        .send_btc_end(req.0.signed_psbt)
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(SendBtcRes { txid }))
}

pub async fn list_pending_vanilla_txs(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
) -> Result<Json<Vec<rgb_lib::wallet::PendingVanillaTx>>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    let list = ctx.pending_vanilla_txs().await.map_err(map_rgb_error)?;
    Ok(Json(list))
}

pub async fn abort_pending_vanilla_tx(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
    req: Json<AbortPendingVanillaTx>,
) -> Result<Json<EmptyRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    ctx.abort_pending_vanilla_tx(req.0.txid)
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(EmptyRes {}))
}

pub async fn refresh(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
) -> Result<Json<EmptyRes>, ApiError> {
    let ctx = derive_wctx(&ctx, wallet_key).await?;
    ctx.refresh_wallet().await.map_err(map_rgb_error)?;
    Ok(Json(EmptyRes {}))
}

pub async fn drop(
    ctx: Data<WalletCtx>,
    wallet_key: XWalletKey,
) -> Result<Json<EmptyRes>, ApiError> {
    // Remove the wallet from memory without re-registering it first.
    ctx.with_id(wallet_key.master_fingerprint)
        .drop_wallet()
        .await
        .map_err(map_rgb_error)?;
    Ok(Json(EmptyRes {}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_request_data_is_a_bad_request() {
        let err = map_rgb_error(rgb_lib::Error::InvalidFeeRate {
            details: "value under minimum 1".to_string(),
        });

        assert_eq!(err.http_code, StatusCode::BAD_REQUEST);
        assert_eq!(err.code, ApiErrorCode::InvalidFeeRate as u16);
        assert_eq!(err.message, "Invalid fee rate: value under minimum 1");
        assert_eq!(
            err.details.get("kind").map(String::as_str),
            Some("InvalidFeeRate")
        );
    }

    /// Clients must never get a bare string, number, boolean or `null` back.
    #[test]
    fn every_response_is_a_json_object() {
        let bodies = [
            serde_json::to_string(&PsbtRes {
                psbt: "cHNidP8B".to_string(),
            })
            .unwrap(),
            serde_json::to_string(&CreateUtxosRes { created: 3 }).unwrap(),
            serde_json::to_string(&SendBtcRes {
                txid: "f00d".to_string(),
            })
            .unwrap(),
            serde_json::to_string(&FailTransferRes { changed: true }).unwrap(),
            serde_json::to_string(&AddressRes {
                address: "bcrt1qxy".to_string(),
            })
            .unwrap(),
            serde_json::to_string(&EmptyRes {}).unwrap(),
            serde_json::to_string(&GetReceivedMintRes { mint: None }).unwrap(),
        ];

        assert_eq!(
            bodies,
            [
                r#"{"psbt":"cHNidP8B"}"#,
                r#"{"created":3}"#,
                r#"{"txid":"f00d"}"#,
                r#"{"changed":true}"#,
                r#"{"address":"bcrt1qxy"}"#,
                r#"{}"#,
                r#"{"mint":null}"#,
            ]
        );
    }

    #[test]
    fn aborting_a_tx_without_reservations_is_a_conflict() {
        let err = map_rgb_error(rgb_lib::Error::CannotAbortPendingVanillaTx);

        assert_eq!(err.http_code, StatusCode::CONFLICT);
        assert_eq!(err.code, ApiErrorCode::Conflict as u16);
        assert_eq!(
            err.details.get("kind").map(String::as_str),
            Some("CannotAbortPendingVanillaTx")
        );
    }

    #[test]
    fn internal_failures_stay_opaque() {
        let err = map_rgb_error(rgb_lib::Error::Database {
            details: "disk full".to_string(),
        });

        assert_eq!(err.http_code, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(err.code, ApiErrorCode::InternalError as u16);
        assert!(!err.message.contains("disk full"));
    }

    #[test]
    fn list_transfers_reads_cursor_fields() {
        let req: ListTransfersReq = serde_json::from_value(serde_json::json!({
            "index_offset": 7,
            "max_transfers": 2,
            "status": "Settled",
            "created_after": 100,
            "created_before": 200
        }))
        .unwrap();
        assert!(req.wants_cursor());
        assert_eq!(req.index_offset, Some(7));
        assert_eq!(req.max_transfers, Some(2));
        assert_eq!(req.status, Some(TransferStatusFilter::Settled));
        assert_eq!(req.created_after, Some(100));
        assert_eq!(req.created_before, Some(200));

        let bad = serde_json::from_value::<ListTransfersReq>(serde_json::json!({
            "status": "NotAStatus"
        }));
        assert!(bad.is_err());
    }

    #[test]
    fn list_transfers_reads_txid_filter() {
        let txid = "ab".repeat(32);
        let req: ListTransfersReq =
            serde_json::from_value(serde_json::json!({ "txid": txid.clone() })).unwrap();
        assert!(!req.wants_cursor());
        assert_eq!(req.txid.as_deref(), Some(txid.as_str()));

        let req: ListTransfersReq = serde_json::from_value(serde_json::json!({
            "txid": txid.clone(),
            "max_transfers": 1
        }))
        .unwrap();
        assert!(req.wants_cursor());
    }

    #[test]
    fn list_transfers_without_cursor_fields_keeps_legacy_shape() {
        for body in [
            serde_json::json!({}),
            serde_json::json!({"asset_id": "rgb1xyz"}),
            serde_json::json!({"batch_transfer_idx": 1}),
        ] {
            let req: ListTransfersReq = serde_json::from_value(body).unwrap();
            assert!(!req.wants_cursor());
        }
    }

    #[test]
    fn transfer_payload_is_bare_array_without_cursor() {
        let payload = ListTransfersPayload::All(vec![]);
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            serde_json::json!([])
        );
    }

    #[test]
    fn transfer_payload_reports_cursor_edges() {
        let payload = ListTransfersPayload::Cursor(ListTransfersResponse {
            transfers: vec![],
            first_index_offset: 0,
            last_index_offset: 0,
        });
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            serde_json::json!({
                "transfers": [],
                "first_index_offset": 0,
                "last_index_offset": 0
            })
        );
    }

    #[test]
    fn time_range_bounds_are_inclusive_and_open_ended() {
        assert!(in_time_range(50, None, None));
        assert!(in_time_range(50, Some(50), Some(50)));
        assert!(!in_time_range(49, Some(50), None));
        assert!(!in_time_range(51, None, Some(50)));
        assert!(in_time_range(50, Some(40), Some(60)));
    }

    #[test]
    fn no_max_returns_every_match_newest_first() {
        let items = vec![(1u64, "a"), (3, "c"), (2, "b")];
        let (page, first, last) = paginate_newest_first(items, 0, None);
        assert_eq!(page, vec!["c", "b", "a"]);
        assert_eq!((first, last), (3, 1));
    }

    #[test]
    fn index_offset_is_an_exclusive_upper_bound() {
        let items = vec![(1u64, "a"), (2, "b"), (3, "c"), (4, "d")];
        let (page, first, last) = paginate_newest_first(items, 3, None);
        assert_eq!(page, vec!["b", "a"]);
        assert_eq!((first, last), (2, 1));
    }

    #[test]
    fn max_caps_the_page_and_reports_its_edges() {
        let items = vec![(1u64, "a"), (2, "b"), (3, "c"), (4, "d")];
        let (page, first, last) = paginate_newest_first(items, 0, Some(2));
        assert_eq!(page, vec!["d", "c"]);
        assert_eq!((first, last), (4, 3));
    }

    #[test]
    fn max_zero_returns_an_empty_page() {
        let items = vec![(1u64, "a"), (2, "b")];
        let (page, first, last) = paginate_newest_first(items, 0, Some(0));
        assert!(page.is_empty());
        assert_eq!((first, last), (0, 0));
    }

    #[test]
    fn empty_input_reports_zero_edges() {
        let (page, first, last) = paginate_newest_first::<&str>(vec![], 0, None);
        assert!(page.is_empty());
        assert_eq!((first, last), (0, 0));
    }

    #[test]
    fn list_transactions_reads_cursor_fields() {
        let txid = "ab".repeat(32);
        let req: ListTransactionsReq = serde_json::from_value(serde_json::json!({
            "txid": txid.clone(),
            "index_offset": 4,
            "max_transactions": 2
        }))
        .unwrap();
        assert!(req.wants_cursor());
        assert_eq!(req.txid.as_deref(), Some(txid.as_str()));
        assert_eq!(req.index_offset, Some(4));
        assert_eq!(req.max_transactions, Some(2));

        let bad = serde_json::from_value::<ListTransactionsReq>(
            serde_json::json!({"max_transaction": 2}),
        );
        assert!(bad.is_err());
    }

    #[test]
    fn transactions_are_filtered_by_txid_before_paging() {
        let tx = |txid: &str| rgb_lib::wallet::Transaction {
            transaction_type: rgb_lib::wallet::TransactionType::Incoming,
            txid: txid.to_string(),
            received: 1,
            sent: 0,
            fee: 0,
            confirmation_time: None,
        };
        let list = || vec![tx("aa"), tx("bb")];

        let all = filter_transactions_by_txid(list(), None);
        assert_eq!(all.len(), 2);

        let only = filter_transactions_by_txid(list(), Some("aa"));
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].txid, "aa");

        assert!(filter_transactions_by_txid(list(), Some("cc")).is_empty());
    }

    #[test]
    fn list_transactions_body_is_optional_and_legacy_by_default() {
        for body in [
            Bytes::new(),
            Bytes::from_static(b"   \n"),
            Bytes::from_static(b"{}"),
        ] {
            assert!(!parse_list_transactions_req(&body).unwrap().wants_cursor());
        }
        assert!(
            parse_list_transactions_req(&Bytes::from_static(br#"{"max_transactions":2}"#))
                .unwrap()
                .wants_cursor()
        );
        assert!(
            !parse_list_transactions_req(&Bytes::from_static(br#"{"txid":"ab"}"#))
                .unwrap()
                .wants_cursor()
        );
        assert!(
            parse_list_transactions_req(&Bytes::from_static(
                br#"{"txid":"ab","max_transactions":2}"#
            ))
            .unwrap()
            .wants_cursor()
        );
        assert!(parse_list_transactions_req(&Bytes::from_static(b"not json")).is_err());
    }

    #[test]
    fn transaction_payload_is_bare_array_without_cursor() {
        let payload = ListTransactionsPayload::All(vec![]);
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            serde_json::json!([])
        );
    }

    #[test]
    fn transaction_payload_reports_cursor_edges() {
        let payload = ListTransactionsPayload::Cursor(ListTransactionsResponse {
            transactions: vec![],
            first_index_offset: 0,
            last_index_offset: 0,
        });
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            serde_json::json!({
                "transactions": [],
                "first_index_offset": 0,
                "last_index_offset": 0
            })
        );
    }
}
