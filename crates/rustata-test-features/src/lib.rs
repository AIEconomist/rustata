//! Empty on purpose: only this crate's `Cargo.toml` matters.
//!
//! Cargo picks the features of a third-party crate from the packages a command selects. Without
//! this crate, `cargo test --workspace`, `cargo test -p rustata-stata-test`, `cargo test -p
//! rustata-kernel` and the `cargo build --bin rustata-cli` the test harness runs all resolved
//! `reqwest`, `serde_json` or `tokio` differently, and each difference compiled the whole of
//! `rustata-kernel` again.
//!
//! Every workspace crate lists this one as a dev-dependency, so any test build gets the same
//! features. Dev-dependencies are not part of `cargo build -p rustata-cli`, the desktop app or the
//! WASM build: what ships does not change.
//!
//! `harness_and_manifest one_feature_graph` fails when a new dependency splits the graph again and
//! names the crate. Add the missing feature here.
