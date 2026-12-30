# ADR-0004: Separate symbol and venue

- Status: Accepted
- Date: 2026-12-17

## Context

Since the alternative trading system (ATS) NXT (Nextrade) opened, the same symbol trades on both KRX and NXT. Broker APIs take the venue separately in orders and quote queries. Korea Investment & Securities (KIS) requires an order to specify one of KRX, NXT or SOR (smart order routing) ([KIS](../brokers/kis.md)).

NXT differs from KRX. Only some symbols can be traded there and that list changes, and its trading hours and permitted order types are different too. The criteria by which SOR picks a venue differ from broker to broker.

If the venue is part of the symbol identifier (`Symbol::krx("005930")`), the same stock becomes two symbols, and positions and quotes can no longer be handled together.

## Decision

Symbol identity and venue are expressed as different types.

- A `Symbol` identifies the symbol only. It consists of a market (country) and a symbol code and carries no venue information.
- The symbol code is kept as a string. It is not converted to a number, because some codes, such as those of preferred shares, contain letters.
- `Venue` is an enum of actual venues (`Krx`, `Nxt`). It is `#[non_exhaustive]`.
- An order has a `Routing`. `Routing::Venue(Venue)` sends it to a specific venue, and `Routing::Smart` leaves it to the broker's SOR.
- **An order that names no routing goes by the broker's default routing, which is KRX wherever the broker takes KRX orders.** KRX is supported for every symbol, and its behaviour is the most predictable. At such a broker NXT and SOR must be requested explicitly by the user.
- That default is chosen so that no unintended fill can happen. Where the KRX default is wrong (for example while KRX is closed), the order is rejected and the problem shows immediately. Where an SOR default is wrong, the order fills on a venue the user did not choose.
- A broker that cannot send an order to a venue has its only routing as its default: Toss Securities takes orders by consolidated routing alone (ADR-0022). An order that names no routing therefore holds none, and the client's supported scope says where it goes.
- Quote queries and realtime subscriptions also take a quote source. A call that names none uses the broker's default source: KRX where the broker has it, and the consolidated feed at a broker that has nothing else (ADR-0022). Where a broker has both, consolidated quotes are asked for explicitly.
- Trades, order book data and order statuses carry the venue where they occurred (or where the order was accepted).
- Amend and cancel requests go to the venue where the original order was accepted. hoga follows the original order's venue, so the user does not specify it again.
- If the broker does not support the requested venue or routing, the call returns `Unsupported` before the request is sent. hoga never silently switches to another venue.
- hoga does not check in advance whether a symbol can be traded on NXT, because the list of tradable symbols changes. If the broker rejects the order, it is classified as `OrderRejected`.

## Alternatives considered

- **Including the venue in `Symbol`**: one type, which is simple, but the same symbol splits in two.
- **SOR as the default routing**: the fill price may be better, but the behaviour differs between brokers, and trading hours and order type restrictions change without the user knowing.
- **No default, always explicit**: the clearest, but most uses would repeat the same value over and over. Unlike the token storage choice (ADR-0008), a wrong KRX default does not cause problems silently, so there is a default.
- **KRX as the default at every broker** (the decision until ADR-0022): the same everywhere, but at a broker that takes no KRX orders and has no KRX quotes, every call written against the common interface without a venue would fail.
- **Ignoring venues and supporting KRX only**: easy to implement, but it shuts out users who want NXT's trading hours, and adding venues later breaks the common types.

## Consequences

- Positions and profit and loss can be handled per symbol, regardless of venue.
- Adding overseas stocks means adding venues to `Venue`; the structure of `Symbol` stays the same.
- Trading hours and order type restrictions for each venue have to be verified per broker and recorded in `docs/brokers/`.

## Open questions

- Whether the market in `Symbol` stays at country level for overseas stocks or is divided more finely. To be decided when overseas stocks are handled.
- More advanced routing, such as a setting that lets the user change the default routing of a client. The KIS paper server rejects NXT orders and handles SOR orders as KRX orders ([KIS](../brokers/kis.md)), so per-venue behaviour could not be observed. To be decided after measuring on the live server.
