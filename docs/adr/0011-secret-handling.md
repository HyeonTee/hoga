# ADR-0011: Hide secrets and account numbers with types

- Status: Accepted
- Date: 2026-12-17

## Context

If an app key, app secret or access token leaks, someone else can place orders on the account. Leaks mostly happen in unintended places: a configuration struct printed with `{:?}`, request details carried in an error message, a URL left in a log, debug output pasted into an issue, a response file saved for tests. A rule that says "take care not to log it" does not get followed, so the types have to prevent it.

An account number is not a means of authentication, but it is personal financial information. On the other hand, when there are several accounts, logs must make it possible to tell which account something concerns.

## Decision

Secrets (app key, app secret, access token, realtime connection key) are wrapped in a dedicated type.

- `Debug` prints a fixed text in place of the value. `Display` and `Serialize` are not implemented.
- Taking the value out requires an explicit call to a method whose name makes that plain.
- The contents are wiped when the value is freed from memory.
- The type is defined inside hoga itself, so that no external crate's type is exposed in the public API.
- Secrets attached to every request (app key, app secret, `Bearer` token) are built once as HTTP header values, kept and reused. Those header values are marked so that the HTTP library hides them in debug output. So one more copy of each secret exists outside the secret type (in the header value), and that copy is not wiped when it is freed. Building a new header value per request would create as many unwiped copies as there are requests, so we judge building it once to be better.
- At construction a secret accepts only characters that can go in an HTTP header (visible ASCII). Building the header value therefore cannot fail.
- An endpoint supplied by the user may contain user information (a password), so an endpoint that fails validation is not printed as it is in debug output.

An account number is an `AccountId` (CORE-TYPE-40 to CORE-TYPE-45).

- `Debug` and `Display` mask everything except the last four digits. Accounts can be told apart, but the full number is not revealed.
- Serialization is not provided, so that the full number is not written to a configuration file or a log by mistake.
- The full number can be taken out only through an explicit method.

The rules for logging are as follows.

- Request and response bodies and headers are not recorded in `tracing`, whatever the log level.
- Only the path of a URL is recorded, because the query string of a query request contains the account number.
- Error types do not carry request bodies or headers.
- If a debugging feature that records bodies is added later, it must be turned on explicitly and must mask known secret fields before printing.
- Responses recorded for tests are committed to the repository only after secrets, account numbers and balances are masked. A masking tool is provided, and CI checks that no unmasked form remains. The recording feature and that CI check do not exist yet; they will be built when recorded responses are first committed to the repository. Until then the test data consists of values written out by hand.

## Alternatives considered

- **Asking for care in the documentation**: costs nothing, but does not prevent mistakes.
- **Using the secret type of an existing crate**: a proven implementation, but that type would appear in the public API and tie hoga's SemVer to that crate. The functionality needed is small, so hoga defines its own.
- **Masking the account number completely**: safer, but problems cannot be traced through logs when several accounts are in operation.
- **Not masking the account number**: convenient, but personal financial information ends up in logs and issues.

## Consequences

- Printing a builder, a client or an error with `{:?}` does not reveal secrets.
- Investigating transport problems is inconvenient because bodies cannot be seen. If a body recording feature becomes necessary, it is added under the conditions above.
- The original text of a broker's error message is kept as it is (ADR-0010). If a broker's messages are found to contain personal information, that broker's implementation masks it.
- Wiping memory is best effort. Copies may remain elsewhere (in the HTTP client's buffers and so on).
