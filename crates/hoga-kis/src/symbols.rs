//! The list of listed symbols (`docs/spec/kis-symbols.md`).
//!
//! Korea Investment & Securities (KIS) publishes the list as files outside the Open API: a zip
//! archive per market, each holding one text file with a fixed-width row per symbol. This
//! module downloads them, takes them apart and reads the start of each row, whose layout was
//! measured ("Symbol master files" in `docs/brokers/kis.md`).

mod archive;

use std::collections::HashSet;

use hoga_core::{Error, ErrorKind, ListedSymbol, Listing, Mode, Result, SecurityKind, Symbol};

use crate::client::Kis;
use crate::http::BaseUrl;

/// Where KIS publishes the files (KIS-SYMBOL-2).
const OFFICIAL_URL: &str = "https://new.real.download.dws.co.kr";

/// The most a downloaded archive may weigh (KIS-SYMBOL-5). The largest measured was 118 KB.
const MAX_ARCHIVE_BYTES: usize = 4 * 1024 * 1024;

/// The most an unpacked file may weigh (KIS-SYMBOL-5). The largest measured was 748 KB.
const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;

/// Byte ranges at the start of a row, the same in every file (KIS-SYMBOL-7).
const CODE: std::ops::Range<usize> = 0..9;
const ISIN: std::ops::Range<usize> = 9..21;
const NAME: std::ops::Range<usize> = 21..61;
const GROUP: std::ops::Range<usize> = 61..63;

/// The files that list every symbol of a market, in the order their rows are returned.
const LISTS: [(&str, Listing); 3] = [
    ("kospi_code", Listing::Kospi),
    ("kosdaq_code", Listing::Kosdaq),
    ("konex_code", Listing::Konex),
];

/// The files that list the symbols tradable on NXT.
const NXT_LISTS: [&str; 2] = ["nxt_kospi_code", "nxt_kosdaq_code"];

/// The kind a two-letter group code stands for (KIS-SYMBOL-8). The kinds are the codes whose
/// meaning was worked out from the rows measured.
fn kind_of(group: &[u8]) -> SecurityKind {
    match group {
        b"ST" => SecurityKind::Stock,
        b"EF" => SecurityKind::Etf,
        b"EN" => SecurityKind::Etn,
        b"RT" => SecurityKind::Reit,
        b"IF" => SecurityKind::InfrastructureFund,
        b"MF" => SecurityKind::MutualFund,
        b"BC" => SecurityKind::BeneficiaryCertificate,
        b"SW" => SecurityKind::Warrant,
        b"DR" => SecurityKind::DepositaryReceipt,
        b"FS" => SecurityKind::ForeignStock,
        _ => SecurityKind::Other,
    }
}

impl<M: Mode> Kis<M> {
    /// Returns every symbol listed on KOSPI, KOSDAQ and KONEX.
    ///
    /// The list comes from files that Korea Investment & Securities (KIS) publishes outside
    /// the Open API, so the call downloads five small files and sends neither the app key nor
    /// the token. KIS rebuilds the files each morning; fetch the list once a day and keep it,
    /// rather than calling this before every lookup.
    ///
    /// The rows come in the order of the files: KOSPI, then KOSDAQ, then KONEX.
    ///
    /// Every row has the standard code ([`ListedSymbol::isin`]). The files read here carry no
    /// listing day, share count, base price or state, so those are `None`. The kind comes from
    /// a two-letter group code; a code whose meaning is not known is [`SecurityKind::Other`].
    ///
    /// Requires the `symbols` feature, which is on by default.
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, Paper, SecurityKind};
    ///
    /// # async fn example(kis: &Kis<Paper>) -> hoga_kis::Result<()> {
    /// let symbols = kis.symbols().await?;
    /// let samsung = symbols.iter().find(|listed| listed.name == "삼성전자");
    /// if let Some(listed) = samsung {
    ///     println!("{} {:?} nxt={}", listed.symbol, listed.listing, listed.nxt);
    /// }
    /// let etfs = symbols.iter().filter(|listed| listed.kind == SecurityKind::Etf).count();
    /// println!("{etfs} ETFs");
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Transport`]: a file could not be downloaded, after the configured policy
    ///   has retried.
    /// - [`ErrorKind::Decode`]: a file does not have the expected shape, or is larger than
    ///   hoga accepts.
    /// - [`ErrorKind::Other`]: the server answered with an unexpected HTTP status.
    pub async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        self.symbols_from(&BaseUrl::parse(OFFICIAL_URL)?).await
    }

    /// [`Kis::symbols`] against the given server. Tests point it at a fake one.
    pub(crate) async fn symbols_from(&self, base: &BaseUrl) -> Result<Vec<ListedSymbol>> {
        let mut symbols = Vec::new();
        for (name, listing) in LISTS {
            let file = self.master_file(base, name).await?;
            for row in rows(&file, name)? {
                symbols.push(listed(row, listing, name)?);
            }
        }
        let mut on_nxt = HashSet::new();
        for name in NXT_LISTS {
            let file = self.master_file(base, name).await?;
            for row in rows(&file, name)? {
                on_nxt.insert(code(row, name)?);
            }
        }
        for listed in &mut symbols {
            listed.nxt = on_nxt.contains(&listed.symbol);
        }
        Ok(symbols)
    }

    /// Downloads one file and unpacks it.
    async fn master_file(&self, base: &BaseUrl, name: &'static str) -> Result<Vec<u8>> {
        let url = base.join(&format!("/common/master/{name}.mst.zip"), &[]);
        let archive = self.download(&url, MAX_ARCHIVE_BYTES).await?;
        archive::unpack(&archive, MAX_FILE_BYTES).map_err(|reason| malformed(name, reason))
    }
}

/// An error about a file. It names the file and the reason, never the contents.
fn malformed(file: &str, reason: &str) -> Error {
    Error::new(ErrorKind::Decode, format!("symbol file `{file}`: {reason}"))
}

/// Splits a file into rows and checks that they all have the same length (KIS-SYMBOL-7).
fn rows<'a>(file: &'a [u8], name: &'static str) -> Result<impl Iterator<Item = &'a [u8]>> {
    let row = |line: &'a [u8]| line.strip_suffix(b"\r").unwrap_or(line);
    let mut lines = file
        .split(|byte| *byte == b'\n')
        .map(row)
        .filter(|line| !line.is_empty());
    let width = lines.next().map_or(0, <[u8]>::len);
    if lines.any(|line| line.len() != width) {
        return Err(malformed(name, "the rows do not all have the same length"));
    }
    if width != 0 && width < GROUP.end {
        return Err(malformed(name, "the rows are too short"));
    }
    Ok(file
        .split(|byte| *byte == b'\n')
        .map(row)
        .filter(|line| !line.is_empty()))
}

/// Reads the symbol code at the start of a row.
fn code(row: &[u8], name: &'static str) -> Result<Symbol> {
    row.get(CODE)
        .map(<[u8]>::trim_ascii_end)
        .and_then(|code| std::str::from_utf8(code).ok())
        .and_then(|code| Symbol::kr(code).ok())
        .ok_or_else(|| malformed(name, "a row has a symbol code that cannot be read"))
}

/// Reads the start of a row (KIS-SYMBOL-7, 8).
fn listed(row: &[u8], listing: Listing, file: &'static str) -> Result<ListedSymbol> {
    let symbol = code(row, file)?;
    let isin = row
        .get(ISIN)
        .filter(|isin| {
            isin.iter()
                .all(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase())
        })
        .and_then(|isin| std::str::from_utf8(isin).ok())
        .ok_or_else(|| malformed(file, "a row has a standard code that cannot be read"))?;
    let name = row
        .get(NAME)
        .and_then(|name| {
            encoding_rs::EUC_KR.decode_without_bom_handling_and_without_replacement(name)
        })
        .map(|name| name.trim_end().to_owned())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| malformed(file, "a row has a name that cannot be read"))?;
    let kind = row
        .get(GROUP)
        .map(kind_of)
        .ok_or_else(|| malformed(file, "the rows are too short"))?;
    Ok(ListedSymbol::new(symbol, name, listing, kind, false).with_isin(isin.to_owned()))
}

#[cfg(test)]
mod tests;
