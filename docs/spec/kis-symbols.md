# KIS symbol list

- Status: Draft
- Related ADRs: ADR-0010, ADR-0011, ADR-0014, ADR-0018
- Related specs: [kis-http](kis-http.md), [kis-client](kis-client.md), [core-types](core-types.md), [core-symbols](core-symbols.md), [kis-serde](kis-serde.md)
- Broker facts: "Symbol master files" in [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-SYMBOL-1~11 |
| Not implemented | The fields after the group code (base price, listing date, trading halt and so on), English names, a cache between calls, conditional requests, symbols of other markets |

## Scope

Covers:

- Downloading the list of symbols listed on KOSPI, KOSDAQ and KONEX that Korea Investment & Securities (KIS) publishes as files, and reading each symbol's code, name, standard code and kind, and whether it trades on NXT

Does not cover:

- Looking a symbol up by name. The caller searches the list.
- Keeping the list. Each call downloads the files again; the caller keeps the result.
- The fields of a row whose positions have not been verified.

## Public API

```rust
impl<M: Mode> Kis<M> {
    pub async fn symbols(&self) -> Result<Vec<ListedSymbol>>;
}

// `ListedSymbol`, `Listing` and `SecurityKind` are defined in hoga-core (core-symbols) and
// re-exported. From KIS, `isin` is always Some, and `listed_on`, `shares`, `base_price` and
// `state` are always None.
```

`Kis::symbols` is behind the Cargo feature `symbols`, which is on by default (ADR-0018). The types are re-exported with or without it; they cost no dependency.

## Requirements

### Download

- **KIS-SYMBOL-1**: `symbols` exists for every mode. The files are the same whatever the environment.
- **KIS-SYMBOL-2**: A call sends five `GET` requests, one after another, to `https://new.real.download.dws.co.kr/common/master/<name>.mst.zip`, for `kospi_code`, `kosdaq_code`, `konex_code`, `nxt_kospi_code` and `nxt_kosdaq_code` in that order. The address is fixed and is not derived from the client's base URL.
- **KIS-SYMBOL-3**: A download carries no `appkey`, `appsecret` or `authorization` header and no other header of the Open API, and does not pass through the rate limiter. The server is not the Open API server and has no use for the key (ADR-0011).
- **KIS-SYMBOL-4**: A download uses the client's connect and request timeouts, TLS settings and retry policy (ADR-0010). A transport failure and an HTTP status of 500 or above are `Transport` errors and are retried. Any other status that is not 200 is an `Other` error with the status attached, and is not retried.
- **KIS-SYMBOL-5**: A response body larger than 4 MiB, and a file that unpacks to more than 16 MiB, are `Decode` errors. Unpacking stops at the size the archive declares.

### Reading

- **KIS-SYMBOL-6**: The body must be a zip archive that holds exactly one file, stored or deflated, not encrypted and not in the zip64 format, whose unpacked length and CRC-32 match what the archive declares. Anything else is a `Decode` error. No input makes the reader panic.
- **KIS-SYMBOL-7**: A file is rows separated by `\n`; a `\r` before it and empty rows are ignored. Every row of a file must have the same length in bytes, at least 63. Bytes 0–8 are the symbol code, bytes 9–20 the standard code, bytes 21–60 the name in CP949, and bytes 61–62 the group code. The code and the name are stripped of trailing spaces. The standard code becomes `isin`. The rest of the row is not read, so `listed_on`, `shares`, `base_price` and `state` are `None`.
- **KIS-SYMBOL-8**: `kind` follows the group code: `ST` `Stock`, `EF` `Etf`, `EN` `Etn`, `RT` `Reit`, `IF` `InfrastructureFund`, `MF` `MutualFund`, `BC` `BeneficiaryCertificate`, `SW` `Warrant`, `DR` `DepositaryReceipt`, `FS` `ForeignStock`. Any other code is `Other`.
- **KIS-SYMBOL-9**: The result holds the rows of `kospi_code`, then `kosdaq_code`, then `konex_code`, each in file order, with `listing` set to the file they came from. `nxt` is true when the symbol code also appears in `nxt_kospi_code` or `nxt_kosdaq_code`. A code that appears only in an NXT file is ignored.
- **KIS-SYMBOL-10**: A row whose code is not a valid `Symbol` (CORE-TYPE-1), whose standard code is not 12 ASCII digits or uppercase letters, or whose name is empty or not valid CP949 makes the call fail with a `Decode` error. The error names the file and the reason and contains nothing from the row.
- **KIS-SYMBOL-11**: `ListedSymbol`, `Listing` and `SecurityKind` implement `serde::Serialize` in the forms of KIS-SERDE-1 and KIS-SERDE-3 (CORE-SYMBOL-1, 4). What KIS does not give appears as `null`.

## Errors

| Kind | When |
|---|---|
| `Transport` | A file could not be downloaded, or the server answered with a status of 500 or above, after the retries of the policy |
| `Other` | The server answered with another status that is not 200. `Error::http_status` gives it |
| `Decode` | A body or file is too large, is not the expected archive, or has a row that cannot be read |

## Edge cases

- **One bad file**: The call returns either the whole list or an error. A list that silently lacked a market would be worse than a failure.
- **An empty file**: A file with no rows is accepted and contributes nothing.
- **New group codes**: They become `Other`, so a new kind of security does not make the call fail.
- **Symbols on both lists**: No code was seen in both `kospi_code` and `kosdaq_code`. If one were, it would be returned twice, once per listing.
- **Calling often**: KIS rebuilds the files in the morning. The documentation tells the caller to fetch once a day and keep the result.

## Open questions

- At what time of day the files are final, and whether they change during the day.
- The positions of the remaining fields.
