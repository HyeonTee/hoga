# hoga-core

Foundation types for [hoga](https://github.com/HyeonTee/hoga), an async Rust SDK for the Open APIs of Korean brokers: errors, secrets, decimal types for price, quantity and amount, symbols and venues, modes, token stores, the rate limiter and the retry policy.

You do not normally depend on this crate. A broker crate such as [`hoga-kis`](https://crates.io/crates/hoga-kis) re-exports everything a program needs.

Requires Rust 1.89 or newer.

## License

`MIT OR Apache-2.0`. You may choose either one.
