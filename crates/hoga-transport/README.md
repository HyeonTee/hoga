# hoga-transport

What the broker crates of [hoga](https://github.com/HyeonTee/hoga) share below their public API: obtaining and refreshing access tokens, and the pieces of the HTTP transport.

**This crate is not meant for use by programs.** Depend on `hoga-kis`, `hoga-kiwoom` or `hoga` instead. It is published because those crates depend on it, and it may break compatibility in any release (ADR-0016). A broker implementation outside this repository may use it on those terms.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
