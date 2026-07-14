# Node → Rust migration map

How the legacy JavaScript maps onto this workspace, and what remains to port.

## Module mapping

| Node (legacy) | Rust (this workspace) | Status |
|---|---|---|
| `BMSPGApiGateway/src/index.js` | `crates/gateway/src/main.rs` | ✅ scaffolded |
| `Graphql/typeDefs.js` + resolvers | `crates/gateway/src/graphql/` | ✅ pattern in place |
| `Adapter/BMSPGService/*` | `crates/gateway/src/adapter.rs` | ✅ done |
| `BMSPGService/src/index.js` | `crates/service/src/main.rs` | ✅ scaffolded |
| `Routes/routes.js` | `crates/service/src/routes.rs` | 🟡 2 of ~27 routes |
| `Controller/PaymentGatewayController.js` | `crates/service/src/handlers/` | 🟡 1 reference handler |
| `DB/Query/*.js` | `crates/service/src/db/` | 🟡 1 of ~24 queries |
| `DB/SSEManager/sseManager.js` | `crates/service/src/sse.rs` | ✅ improved (broadcast) |
| `Middleware/Encrypter.js` + `node-ccavenue` | `crates/common/src/crypto.rs` | ✅ CC-Avenue done; AES-256 TODO |
| `@reliablesofttech/bmsmessagehandler` (`erhandler`) | `crates/common/src/response.rs` | ✅ done |
| `@reliablesofttech/bmspgdas` | `crates/common/src/db.rs` | ✅ pool; queries per-module |
| `@reliablesofttech/nodeapilogger` | `crates/common/src/logging.rs` + `metrics.rs` | ✅ done |
| `@reliablesofttech/bmscriteriahandler` | *(fold into `QueryBuilder`)* | ⬜ TODO |

## Endpoints still to port (from `routes.js`)

Each follows the `get_payment_gateway` reference: a handler in
`handlers/payment_gateway.rs` + a bound-parameter query in `db/`.

- [ ] `getpaymentgatewaypaymode`
- [ ] `getpaymentgatewayrate`
- [ ] `insertpaymentgatewayorderp` / `updatepaymentgatewayorderp`
- [ ] `insertpaymentgatewayordert`
- [ ] `getCCAvenueParameterDetails`
- [ ] `getResponseCCAvenuePayment` (CC-Avenue + SSLCommerz branches)
- [ ] `insertBmsPgOrderDetails`
- [ ] `getPaymentGatewayOrderP` / `getClientRedirectionUrl`
- [ ] `getPGSOrderStatus` (+ SSE push) / `getPGSOrderStatusSyncService`
- [ ] `getCCAvenuePaymentStatus` / `getCCAvenuePaymentStatusHook`
- [ ] `getPgMerchantTransactions` / `pgsCancelPayment` / `getOnlinePaymentsFromPGS`
- [ ] `upiCallbackResponse` / dynamic-QR endpoints / `MyNetDataPaymentSyncHook`
- [ ] `insertPgsClientDetailAndProviderLinking` / `insertPgsRate`

## Deliberate improvements over the legacy code

1. **No SQL injection** — every filter is a bound parameter (`QueryBuilder::push_bind`)
   instead of string interpolation.
2. **Secrets out of source** — config comes from the environment; `.env` is
   git-ignored and `.env.example` ships placeholders only.
3. **SSE scales** — per-order `broadcast` channels instead of a single
   `{ orderId: res }` map; supports multiple watchers and reconnects.
4. **Typed errors** — `AppError` renders the standard envelope with correct HTTP
   status; no unhandled `try/catch` swallowing.
5. **Compile-time safety** — the ~3,100-line controller becomes small, typed,
   independently testable handlers.

## Open decisions before completing the port

- **Shared packages**: reimplement `@reliablesofttech/*` in Rust vs. keep calling
  the Node versions during a transition. The `common` crate assumes reimplementation.
- **`Encrypter` (aes-256-cbc)**: reconcile exact key derivation with
  `@reliablesofttech/bmsmiddleware` before handling real client payloads.
- **GraphQL contract**: confirm field names/types match what existing clients send.
