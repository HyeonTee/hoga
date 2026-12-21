# ADR-0008: Cache tokens, and require the user to choose how they are stored

- Status: Accepted
- Date: 2026-12-17

## Context

Broker APIs work with an access token that has to be issued, and the number of token issuances is limited. Korea Investment & Securities (KIS) allows one issuance per minute and sends the user a notification on each issuance ([KIS](../brokers/kis.md)).

If the token is kept in memory only, a new one is issued every time the process restarts. Run a program twice within a minute and the second run fails on the issuance limit. It is the first problem people hit during development.

On the other hand, a token is a secret. It must not end up on disk without the user knowing.

Whichever is the default, a problem arises without the user knowing. With memory as the default they are surprised by the issuance limit; with a file as the default, by a token left on disk.

## Decision

- The token store is abstracted as the `TokenStore` trait.
- **Storage has no default.** If no storage is chosen on the builder, `build()` does not compile.
- The builder offers three options.
  - Keep the token in memory only. Nothing is written to disk. The documentation of this option states the issuance limit.
  - Keep it as a file in a directory the user specifies. hoga does not choose a default path.
  - Use a `TokenStore` the user implements (the operating system keychain, external storage and so on).

The file store keeps to the following.

- The file holds only the token and its expiry time. The app key and app secret are not written.
- Entries are kept apart per combination of broker, environment and key. A hash of the app key is used for this, not the app key itself. Paper tokens and live tokens do not mix.
- On Unix-like systems the file is created with permissions that let only the owner read and write it (0600). If an existing file has wider permissions, it is not read and an error is returned.
- The file is saved by writing to a temporary file and then renaming it, so that an interruption part-way through writing does not corrupt it.
- The documentation states that the same protection cannot be guaranteed on operating systems with a different permission model.

Issuance works as follows.

- When the client is built (`build()`), the token is looked up in the store, and if it is missing or expired a token is issued there and then. If the credentials are wrong, `build()` fails. Having a client value means authentication has succeeded at least once.
- If issuance in `build()` is rejected by the issuance limit, hoga does not wait and try again; it returns a `RateLimited` error. The error message states what the limit is.

Refresh works as follows.

- The token is refreshed a set time ahead of its expiry, to reduce the cases where it expires in the middle of a request.
- Even when several requests need a refresh at the same time, only one issuance request goes out. The same holds when several clients are built with the same key in the same process (the registry of ADR-0009).
- If issuance fails, the existing token keeps being used while it is still valid.
- A newly issued token is saved to the store before the waiting requests are notified, so that a client built again right afterwards finds the saved token. Reads and writes to the store have a time limit (10 seconds), so that an unresponsive store cannot block issuance.
- The expiry time reported by the broker is not trusted. An expiry further away than the validity period the broker promises is shortened to that period, and a token read from the store is not used if its expiry is further away than that.
- For brokers that have a separate connection key for the realtime connection, that key is handled the same way.

## Alternatives considered

- **In-memory storage as the default**: nothing is left on disk, but first-time users hit the issuance limit and learn the cause only by reading the documentation.
- **File storage as the default**: the issuance limit problem disappears at once, but a secret is left on disk without notice, and read-only file systems need special handling.
- **The operating system keychain as the default**: the safest, but it often does not work on headless servers and in containers, and the per-platform dependencies are heavy.
- **No caching, left to the user**: hoga gets simpler, but every user solves the same problem separately.
- **Issuing on the first request**: `build()` finishes without the network, but wrong credentials show up only at the first query or the first order.

## Consequences

- The code that builds a client is one line longer. In return the user knows where the token is kept, and chooses it.
- `build()` is asynchronous and may depend on the network. If the store has a valid token, the network is not used. Tests use a pre-filled store or a fake server endpoint.
- Several processes that use the same file store share the token. Coordination when two processes refresh at the same time is not guaranteed, however.

## Open questions

- Whether a stored token should be marked with its type (access token, realtime connection key). At present the store's key does not include the type. To be decided when the realtime connection key is implemented.

- Whether issuing a new token invalidates the existing one has to be verified per broker. If it does, refreshes need coordinating across processes (a file lock). For KIS we measured that it does not. Within six hours of issuance the same token is returned; after that a new token is given, but the existing token can still be used ([KIS](../brokers/kis.md)). KIS needs no coordination across processes.
