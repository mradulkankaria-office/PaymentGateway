//! HTTP handler modules (the Rust split of `PaymentGatewayController.js`).

pub mod support; // shared helpers (loadOrderContext, buildRedirectUrl, ...)

pub mod payment_gateway; // getPaymentGateway + SSE events + health
pub mod crud; // thin CRUD pass-through handlers
pub mod ccavenue; // CC-Avenue / SSLCommerz payment flow
pub mod dynamic_qr; // HDFC UPI / dynamic-QR flow
