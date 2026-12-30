# Modes and environments

- Status: Implemented
- Related ADRs: ADR-0006

## Scope

Covers the types that represent a client's mode (its environment and its order permission). The builder that selects a mode is covered by each broker's client spec (for example [kis-client](kis-client.md)).

The types live in the `mode` module of `hoga-core`. The commonly used modes and traits are also exported from the crate root.

## Public API

```rust
pub enum Paper {}
pub enum LiveReadOnly {}
pub enum LiveTrading {}

/// An environment. Used as the type parameter of credentials.
pub trait Environment { const NAME: &'static str; const LIVE: bool; }
pub enum PaperEnvironment {}
pub enum LiveEnvironment {}

/// An order permission.
pub trait OrderPermission { const ALLOWED: bool; }
pub enum Permitted {}
pub enum Forbidden {}

pub trait Mode {
    type Environment: Environment;
    type Orders: OrderPermission;
    const NAME: &'static str;
    const LIVE: bool = <Self::Environment as Environment>::LIVE;
    const ALLOWS_ORDERS: bool = <Self::Orders as OrderPermission>::ALLOWED;
}

pub trait OrdersAllowed: Mode<Orders = Permitted> {}
impl<M: Mode<Orders = Permitted>> OrdersAllowed for M {}

pub trait LiveMode: Mode<Environment = LiveEnvironment> {}
impl<M: Mode<Environment = LiveEnvironment>> LiveMode for M {}
```

## Requirements

- **CORE-MODE-1**: There are exactly three modes: `Paper`, `LiveReadOnly` and `LiveTrading`. `Mode`, `Environment` and `OrderPermission` cannot be implemented outside hoga.
- **CORE-MODE-2**: The environment of `Paper` is `PaperEnvironment`; the environment of `LiveReadOnly` and `LiveTrading` is `LiveEnvironment`. `Mode::LIVE` is derived from the environment.
- **CORE-MODE-3**: The order permission of `Paper` and `LiveTrading` is `Permitted`; that of `LiveReadOnly` is `Forbidden`. `OrdersAllowed` is implemented only for modes whose order permission is `Permitted`, and `Mode::ALLOWS_ORDERS` is derived from the order permission. `ALLOWS_ORDERS` and `OrdersAllowed` therefore cannot disagree.
- **CORE-MODE-5**: `LiveMode` is implemented only for modes whose environment is `LiveEnvironment`: `LiveReadOnly` and `LiveTrading`. A broker without a paper trading server bounds its client's mode with it, so a paper client of that broker cannot be named ([toss-client](toss-client.md)).
- **CORE-MODE-4**: Modes, environments and order permissions are types without values. They cost nothing at run time.

## Verification

That `LiveReadOnly` is not `OrdersAllowed` is checked with a `compile_fail` example. That `Paper` and `LiveTrading` are is checked with the matching examples that compile. That `Paper` is not a `LiveMode` is checked the same way.

## Open questions

None.
