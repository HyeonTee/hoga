# ADR-0003: Split the common interface into capability traits

- Status: Accepted
- Date: 2026-12-17

## Context

Brokers differ in the features they offer. Some provide no realtime data, or its scope is unclear ([Toss Securities](../brokers/toss.md)), and some leave features out of paper trading. If every feature goes into one trait, unsupported methods can still be called, and that only shows up when they are called during market hours.

## Decision

The common interface is split into five traits.

| Trait | Contents |
|---|---|
| `MarketData` | Quote, order book, candle and symbol information queries |
| `Account` | Balance, position, order history and fill history queries |
| `Trading` | Place, amend and cancel orders |
| `RealtimeMarketData` | Realtime trades and order book |
| `RealtimeOrders` | Realtime updates on your own orders |

- `Trading` holds only requests that change the state of the account. Order history and fill history are queries, so they go in `Account`. A client that does not implement `Trading` (live read-only, ADR-0006) can therefore still see its own orders and fills, and the trait boundary coincides with the boundary of "requests that must not be resent" (ADR-0007).
- A broker client implements only the traits it supports. Code that uses an unsupported feature does not compile.
- The methods of `Account`, `Trading` and `RealtimeOrders` take no account argument: the value that implements the trait already stands for one account. Where a broker's keys are tied to one account, the client implements the traits itself. Where one set of keys reaches several accounts, the client hands out a value bound to one account, and that value implements them. That value implements `MarketData` as well, through its client, so that it is a `Broker` by itself. The broker crate then has no methods that take an account on each call, so there is one way to do each thing.
- Realtime is two traits because the two streams do not need the same things. At KIS the updates on your own orders need an identifier that market data does not (the HTS ID), so the value that implements `RealtimeOrders` is obtained by giving that identifier, and code that leaves it out does not compile.
- The traits return the response types of `hoga-core`, one type per kind of response for every broker. They have no associated types for responses. A field that not every broker supplies is an `Option`. Where brokers define a field of the same meaning differently (for example profit and loss before or after selling costs), the field is shared and each broker crate documents its definition.
- An order is referred to by one common type that carries the symbol, the order number and the routing, plus the branch that only some brokers need. A broker that needs a part that is missing answers with an error before any request is sent.
- When only part of a trait is unsupported (a particular order type, a particular venue, a feature missing from paper trading), the call returns an `Unsupported` error before any network request is sent.
- So that callers can know what is `Unsupported` before calling, a trait in which part can be unsupported has a method that returns the client's supported scope as a value: `MarketData::market_data_support` and `Trading::trading_support`. The value is asked with a method per question (`support.routing(Routing::Smart)`), so it keeps its shape when a venue or an order type is added. A client that cannot place orders has no trading scope to ask about.
- The supported scope also covers what a broker's server is measured to refuse for a whole mode (for example an order for NXT on the KIS paper server). Such a request is answered `Unsupported` without being sent. Only refusals recorded as measured in `docs/brokers/` are treated this way; what depends on the symbol or the moment is left to the broker (ADR-0004).
- The provided methods answer that everything is supported, so an implementation outside hoga that says nothing keeps compiling and claims the whole trait.
- There is a convenience trait, `Broker`, for types that implement `MarketData`, `Account` and `Trading`. `Broker` adds no methods. The realtime traits are not part of it, because they are implemented by a realtime connection and not by the client.
- Trait methods are async, and static dispatch is the default. The returned futures are `Send`: each method is declared as a `fn` returning `impl Future + Send`, which an implementation writes as `async fn`.
- A query that can be asked of a venue comes in two trait methods: one that takes the quote source, which an implementation writes, and a provided one that asks KRX.
- For callers that choose a broker at run time, each trait has a companion trait that can be used as `dyn` (for example `DynTrading`). The companion trait returns boxed futures and is implemented automatically for every type that implements the original trait. Only users of `dyn` pay the boxing cost. The `dyn` companion in turn implements the original trait, as do `&T`, `Box<T>` and `Arc<T>`, so code written against the original traits also takes a broker chosen at run time (`Box<dyn DynBroker>`). The methods of a companion have their own names (`dyn_place`), so bringing both traits into scope makes no call ambiguous.
- The traits are not sealed. Third parties can implement other brokers.
- Live order permission is expressed the same way. A client without the permission does not implement `Trading` (ADR-0006).

## Alternatives considered

- **One trait and run-time errors**: the simplest, but support is not visible at compile time.
- **One trait and a capability query method**: callers can check before calling, but nothing forces them to. This approach is used only as a supplement, for the finer differences within a trait.
- **One value for the whole client, from a trait of its own**: everything is in one place, but the value then answers about calls its client does not have, such as the routings of a read-only client.
- **The supported scope as lists of values**: it can be printed and iterated, but an order type that carries a price cannot be listed without a second enum for its kind.
- **A supported scope limited to what hoga itself refuses**: always true by construction, but with two brokers it answers yes to almost everything, and the differences that matter are the ones the servers enforce.
- **Putting the order history query in `Trading`**: placing an order and checking its result sit in one trait, but a client without order permission cannot see its own orders, and `Trading` ends up mixing requests that may be retried with requests that may not.
- **One trait per method**: precise, but the bounds in strategy code grow long.
- **Trait methods that take an account**: one client value serves every account, but a broker whose keys are tied to one account gets an argument it can only compare with its own, and a mismatch is a run-time error.
- **A default account set on the builder**: the client implements every trait, but calling an account method without having set the account fails at run time.
- **Associated types for responses**: no broker loses a field, but code that is generic over brokers has to be generic over every response type too, and the companion traits for `dyn` cannot name them.
- **One realtime trait, with the identifier given to the realtime builder or the credentials**: one trait fewer, but a missing identifier shows up only when the subscription is made.
- **Every method returns a boxed future**: one trait covers `dyn` as well, but users for whom static dispatch is enough pay an allocation on every call.
- **Sealing the traits**: methods can be added freely, but third parties cannot implement brokers that hoga does not cover.

## Consequences

- Strategy code asks only for the traits it needs, so a program that only queries also works with a broker that has no realtime data.
- When a feature spans two traits, someone has to judge where it belongs. The test is "if a broker did not support this feature, what else would be missing along with it?".
- A caller with several accounts at one broker holds one account-bound value for each.
- A value that one broker does not supply is `None`, so code that runs against any broker has to handle its absence.
- When a broker lifts a refusal that the supported scope records, hoga has to be changed before the request is sent again.
- Adding a method to a trait breaks external implementations. Added methods get a default implementation (returning `Unsupported`).

