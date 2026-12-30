# The hoga entry crate

- Status: Implemented
- Related ADRs: ADR-0002, ADR-0003, ADR-0016
- Related specs: [core-traits](core-traits.md), [kis-traits](kis-traits.md), [kiwoom-traits](kiwoom-traits.md), [toss-traits](toss-traits.md)

## Scope

Covers what the crate `hoga` offers: the broker crates as modules behind features, and the common types and traits at its root. It has no behaviour of its own (ADR-0016); what the items do is covered by the specs of `hoga-core` and of each broker.

## Public API

```rust
// Cargo features: `kis`, `kiwoom`, `toss`. None is on by default.

#[cfg(feature = "kis")]
pub use hoga_kis as kis;
#[cfg(feature = "kiwoom")]
pub use hoga_kiwoom as kiwoom;
#[cfg(feature = "toss")]
pub use hoga_toss as toss;

// What a broker crate re-exports from hoga-core: the traits and their `dyn` companions, the
// response and order types, the foundation types, `jiff`, `rust_decimal` and the `mode` module.
pub use hoga_core::{Broker, MarketData, Symbol, Quote, Order, Error, Result, /* ... */};
pub use hoga_core::realtime::{Gap, Subscription, Update, WhenFull};
```

## Requirements

- **HOGA-CRATE-1**: Each broker crate is a module named after its feature: `hoga::kis` is `hoga-kis`, `hoga::kiwoom` is `hoga-kiwoom` and `hoga::toss` is `hoga-toss`, each whole. A broker whose feature is off is not compiled.
- **HOGA-CRATE-2**: The items at the root are the items of `hoga-core`, so they are the same types as the ones each broker module re-exports: `hoga::Symbol`, `hoga::kis::Symbol`, `hoga::kiwoom::Symbol` and `hoga::toss::Symbol` are one type. The external crates in the public API (`jiff`, `rust_decimal`) are re-exported at the root too.
- **HOGA-CRATE-3**: The root has every common trait and `dyn` companion ([core-traits](core-traits.md)), so code written against `hoga::Broker` takes the client of every enabled broker, and a `Box<dyn hoga::DynBroker>` holds any of them.
- **HOGA-CRATE-4**: No broker feature is on by default, and with none on the crate builds and offers the root items alone.
- **HOGA-CRATE-5**: The root does not re-export `hoga_core::broker`, the items for implementing a broker (ADR-0016), nor anything of `hoga-transport`.

## Edge cases

- **Features of a broker crate**: `hoga` turns a broker crate on with its default features (`hoga-kis` with `symbols`). A program that needs a broker crate without them depends on that crate directly; the types are the same.
- **A broker added later**: it gets a feature and a module of the same name.

## Verification

HOGA-CRATE-1 to 3 are checked by tests named `hoga_crate_N_…` in `crates/hoga/tests/crate.rs`, built with every feature on.

Requirements verified by code review: HOGA-CRATE-4, 5. A test cannot be built with the features off while the same build has them on; CI builds the crate without features in the lint job (`cargo clippy --all-targets` builds the library with the default features), and the re-export list in `crates/hoga/src/lib.rs` names each item.
