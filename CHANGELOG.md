# Changelog

Notable changes to the crates of this repository. The crates share one version number and follow [Semantic Versioning](https://semver.org/); before 1.0, a minor version may change the public API.

## 0.1.0 (unreleased)

The first release: `hoga-kis`, a client for the Open API of Korea Investment & Securities (KIS), and `hoga-core`, the foundation types it is built on.

- Paper trading by default; the live server and live orders are asked for explicitly, and the order permission is part of the client's type
- Access tokens issued, cached in memory or in a file, and refreshed before they expire
- A built-in rate limiter shared by the clients of one app key, and retries for queries only
- Quote, order book, daily to yearly candles and minute candles, for KRX, NXT or the consolidated feed
- Balance and positions, buying power, and the market calendar
- Orders: place, amend, cancel, today's orders, and finding an order whose outcome is unknown. An order is never resent
- Realtime trades, order books and order updates over WebSocket, with reconnection, resubscription and gaps reported in the stream
- `serde::Serialize` for the values the client returns, except those that hold an account number
- Minimum supported Rust version: 1.89
