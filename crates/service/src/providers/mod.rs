//! Payment-provider integrations. Each provider gets its own module so the
//! controller logic stays free of vendor-specific quirks.

// One submodule per payment provider. Add e.g. `pub mod razorpay;` here as
// more integrations are ported.
pub mod ccavenue;
