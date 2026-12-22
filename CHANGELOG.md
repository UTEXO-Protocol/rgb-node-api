# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Breaking

- Remove `bfa_enabled`; BFA is enabled by setting all four optional `eth_*`
  fields. Leave all four unset to keep BFA disabled. On mainnet BFA also needs
  `allow_reckless_schemas = true`.
- Upgraded rgb-lib to `0.3.0-beta.9`. IFA and BFA have new schema IDs, so IFA/BFA
  assets held with rgb-lib `0.3.0-beta.8` are not recognised after upgrading.
  Before upgrading, move those assets to a wallet that stays on beta.8, and
  finish or fail their pending transfers. NIA, CFA and UDA are not affected.
- `/wallet/inspectpsbt` returns `fee_sat: null` when outputs exceed inputs in an
  unfinished PSBT, and rejects amounts or totals above `MAX_MONEY` with 400
  `invalid_psbt` (`InvalidPsbt`).
- `/wallet/issueassetifa` and `/wallet/issueassetbfa` responses return
  `ticker: null` for assets without a ticker.

### Added

- `/wallet/issueassetifa` and `/wallet/issueassetbfa` accept an optional
  `ticker` of 1 to 16 Unicode characters, else 400 `bad_input`
  (`InvalidTicker`). Omitted or null means no ticker; requests that include a
  ticker are unchanged. IFA tickers no longer require uppercase; NIA and UDA
  keep their ticker rules.
- `/wallet/linkbegin` describes dry-run results: nothing is saved,
  `batch_transfer_idx` and `details.fascia_path` are null, and the PSBT cannot
  be ended with `/wallet/linkend`.
- `allow_reckless_schemas` config option enables BFA on Bitcoin mainnet. The
  setting is recorded in the wallet manifest at creation; use a fresh wallet
  after changing it.

### Changed

- rgb-lib pinned to the crates.io release `=0.3.0-beta.9`.
- Dry-run link begins no longer write transfer files or reserve a transfer;
  `/wallet/linkend` returns 404 `UnknownTransfer` for a dry-run PSBT.
- `/wallet/sendend` ends only an `Initiated` send; any other status returns 409
  `conflict` (`CannotEndTransfer`) before any proxy call or broadcast. Ending a
  dry-run, unknown, or failed-and-deleted operation returns 404 `not_found`
  (`UnknownTransfer`) and broadcasts nothing; `/wallet/mintend` still completes a
  mint whose batch was deleted.
- One-step server-signing routes (`/wallet/send`, `/wallet/burn`,
  `/wallet/inflate`, `/wallet/sendbtc`, `/wallet/createutxos`) now perform a real
  begin.
- Error classification keeps its existing groups: `InvalidTicker` and
  `InvalidPsbt` are 400 `bad_input`/`invalid_psbt`, `RecipientIDDuplicated` is
  400 `invalid_recipient`, `UnknownTransfer` is 404 `not_found`, and
  `CannotEndTransfer` is 409 `conflict`.
- Includes rgb-lib beta.9 safety fixes for backups, PSBT and send amount
  validation, Electrum confirmations, released transaction validation, and
  multisig operations.

## [0.2.2] - 2026-12-18

### Breaking

- BFA asset responses no longer include `initial_supply`; use `known_circulating_supply`.
- BFA issuance with `linked_from_contract` and link operations validate that the
  referenced contract is known to the wallet and can be linked.
- RGB send recipients and receive requests use `assignment` for token amounts
  and rights (`Fungible`, `MintRight`, `LinkRight`) instead of `amount`.
- Requires `rgb-proxy-server` 0.4.0 or later (proxy protocol v1).
- BFA config needs `eth_chain_id` next to `eth_rpc_url`, and BFA is rejected on
  mainnet.
- `/wallet/sendbegin` recipients carry their invoice's `public_key`,
  `encryption` (default `Required`, as for an invoice without `enc`) and
  `expiration_timestamp`; rgb-lib needs the key and the expiration for proxy
  recipients. The transfer's `expiration_timestamp` is optional and defaults
  to the earliest invoice expiration, minus 10 minutes only for non-donations.
  An explicit one must be at least 5 minutes ahead and, for non-donation proxy
  transfers, at least 10 minutes before the earliest invoice expiration.
- Responses include `MintRight` and `LinkRight` allocations, `Mint` and `Link`
  transfers, `sender_transport_endpoint` and receive `public_key`.
- `/wallet/burnbegin` passes `burn_recipient` to rgb-lib as the burn reason
  (also accepted as `burn_reason`): 32 bytes, hex, optional `0x`.
- `/wallet/blindreceive` invoices always expire: omitted or null
  `duration_seconds` uses a two-hour default. Explicit durations are preserved.

### Added

- Optional full-wallet mode for private deployments, in a separate build
  (`--features server-signing`). It is off unless `allow_server_signing = true`
  and `server_signing_token` (16+ characters) is set. `POST /wallet/init` makes
  or restores a wallet whose keys stay in the node's memory. `/wallet/send`,
  `/burn`, `/inflate`, `/sendbtc` and `/createutxos` then begin, sign and end in
  one call, with the same bodies as the begin routes. The seed is not stored:
  call `/wallet/init` again with the same mnemonic after a restart. The token is
  checked before any body is read and never logged.
- `/wallet/listtransfers` takes optional `asset_id` and `batch_transfer_idx`. Unknown
  fields are rejected.
- `/wallet/listtransfers` accepts optional `index_offset`, `max_transfers`,
  `status`, `created_after` and `created_before` for cursor pagination and
  filtering, as in RGB-Lightning-Node PR 161. `/wallet/listtransactions` accepts
  optional `index_offset` and `max_transactions` with the same cursor logic.
  Without those fields the response stays a bare array; with them it is
  `{transfers|transactions, first_index_offset, last_index_offset}`. The max
  field defaults to 100. Existing calls are unchanged.
- `/wallet/listtransfers` and `/wallet/listtransactions` accept optional `txid`
  to return only the records anchored by that on-chain transaction. On
  transfers it combines with `asset_id` as an intersection and cannot be sent
  with `batch_transfer_idx`. An unknown txid returns an empty result. `txid`
  alone keeps the bare-array response; cursor or status/time fields switch to
  the cursor object.
- `/wallet/decodeinvoice` decodes an RGB invoice without wallet headers.
- `/wallet/getreceivedmint` returns checked mint details, including the EVM lock ID.
- `/wallet/issueassetbfa`, `/wallet/mintbegin` and `/wallet/mintend` expose BFA issuance
  and externally signed minting.
- `/wallet/linkbegin` and `/wallet/linkend` link an asset to another contract.
- `/wallet/getassetmetadata` returns asset metadata.
- `/wallet/inspectpsbt` returns Bitcoin inputs, outputs, fees and partial signature counts.
- `/wallet/sendbtcbegin` and `/wallet/sendbtcend` send BTC from the wallet's
  vanilla side with a PSBT signed by the client; the end call returns the
  broadcast `txid`.
- `/wallet/listpendingvanillatxs` lists the transactions begun by
  `/wallet/createutxosbegin` or `/wallet/sendbtcbegin` whose inputs stay
  reserved until their end call. `/wallet/abortpendingvanillatx` frees the
  inputs of one of them by `txid`.
- `/wallet/witnessreceive` creates an RGB invoice paid to a new output of the
  sender's transaction, so the wallet needs no colorable UTXO up front. It
  takes the same body as `/wallet/blindreceive`.
- Opt-in BFA support: set `bfa_enabled = true`, `eth_rpc_url`, `eth_chain_id`,
  `eth_min_mint_lock_blocks` and `eth_max_mint_lock_blocks`
  in `[wallet]`.
  Wallets then accept the BFA schema and validate BFA consignments against the
  EVM RPC. BFA stays disabled without the opt-in.
- IFA support on every network except mainnet, where rgb-lib does not allow
  IFA. No configuration is needed.
- `/wallet/issueassetifa` creates IFA tokens and reserves inflation rights.
- `/wallet/inflatebegin` and `/wallet/inflateend` create additional IFA tokens
  using the wallet's inflation rights and a PSBT signed by the client.
- `/wallet/burnbegin` and `/wallet/burnend` support burning BFA and IFA assets.
  An optional 32-byte hex burn reason is accepted as `burn_recipient` or
  `burn_reason`.
- `/wallet/getconsignment` returns the hex consignment of a send, burn or link by
  `asset_id` and `txid`.
- `/wallet/blindreceive` and `/wallet/witnessreceive` accept optional `quota`,
  the number of transfers the invoice can receive. Omitted, `null` or 1 is a
  single-use invoice; more makes it reusable, so one invoice works as a
  standing deposit and each payment gets its own transfer.
- `/wallet/blindreceive` and `/wallet/witnessreceive` accept optional
  `receive_amount_policy`: `Whatever` (default, any amount, as before), `Exact`
  or `AtLeast`. A refused transfer is failed and not credited. `Exact` and
  `AtLeast` need a non-zero amount in `assignment`.
- Opt-in address reuse: `address_reuse_vanilla` and `address_reuse_colored_auto`
  in `[wallet]` make `get_address`, `create_utxos` and the change of the RGB
  operations reuse the first address. Off by default; rgb-lib records the
  settings in the wallet manifest when the wallet is created, so set them before
  that wallet's first call and keep them stable. Reuse links on-chain activity
  and costs privacy.

### Changed

- Responses follow the pinned rgb-lib models: `listassets` has a `bfa` group,
  transfers can be `WaitingBroadcast`, allocations can be `MintRight` and
  UTXOs carry `derivation_index`.
- rgb-lib pinned to the crates.io release `=0.3.0-beta.8`, instead of
  tracking the `master` branch of its git repository.
- Receives list one transport endpoint (the first configured proxy): rgb-lib
  now refuses more, because each proxy enforces the invoice quota on its own.
- Receives pass `Whatever` as the new rgb-lib receive amount policy, which keeps
  the previous behaviour of accepting any amount.
- New rgb-lib error variants are classified: `AssetIdMismatch` and
  `NoReceiveAmount` are 4xx, `SendCancelled` and `WalletAlreadyOpen` are 409,
  and `WalletRestoreIncomplete` is a 500.
- Docker builds support the private upstream dependencies listed in README.
- Updated error mapping, EVM chain configuration and transfer queries for bfa.8.
- Transfer responses expose `change_utxos`; BFA assets include `known_circulating_supply`.
- BFA mint validation reads finalized bridge contract state.

## [0.2.0] - 2026-08-03

### Breaking

- Endpoints that answered with a bare string, number, boolean or `null` now
  return JSON objects:

  | endpoint                   | before          | after                |
  |----------------------------|-----------------|----------------------|
  | `/wallet/createutxosbegin` | `"cHNidP8B..."` | `{"psbt": "..."}`    |
  | `/wallet/sendbegin`        | `"cHNidP8B..."` | `{"psbt": "..."}`    |
  | `/wallet/createutxosend`   | `3`             | `{"created": 3}`     |
  | `/wallet/address`          | `"bcrt1q..."`   | `{"address": "..."}` |
  | `/wallet/failtransfers`    | `true`          | `{"changed": true}`  |
  | `/wallet/refresh`          | `null`          | `{}`                 |
  | `/wallet/drop`             | `null`          | `{}`                 |

- Failures no longer come back as `500 internal_error` by default. Invalid
  request data is a 4xx with a specific code — clients branching on the status
  or code must be updated.
- A missing wallet key header returns the standard JSON error envelope with
  code 401 `access_denied` instead of a `text/plain` body.

### Added

- Error codes for the cases the API can actually report: 1005
  `not_enough_assets`, 1006 `invalid_fee_rate`, 1007 `invalid_psbt`, 1008
  `invalid_recipient`, 1009 `conflict`, 1010 `unsupported`.
- Error responses carry `details.kind`, the underlying rgb-lib error variant
  (e.g. `InvalidFeeRate`), as a precise discriminator for clients.
- Swagger documents the error envelope, the full code table and the statuses
  each endpoint can return.

### Changed

- Every rgb-lib error is classified into an HTTP status and code: validation
  errors are 4xx with the rgb-lib message, unreachable dependencies (indexer,
  proxy, network) are 503, and only genuine server-side faults stay an opaque
  500.
- Client-caused failures are logged at `warn` instead of `error`, so operator
  logs are no longer full of other people's bad requests.
- `/wallet/blindreceive` treats `amount: 0` the same as an omitted amount — no
  amount restriction — instead of building an invoice demanding zero units.

### Fixed

- `/wallet/blindreceive` failed with `InvalidExpiration` on every request:
  `duration_seconds` was passed to rgb-lib as an absolute expiration timestamp,
  placing every invoice's expiry in 1970. It is now converted to
  `now + duration_seconds`.

### Notes

- This release also adds `wallet-cli`, a local signing helper that keeps keys
  off the node; the API itself remains watch-only.
