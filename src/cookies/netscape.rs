//! Netscape cookie file rules shared by the user-selected file (`stream`), the
//! DPAPI session cache, and the connector bridge. `Policy` selects what each
//! call site accepts.

/// maximum size of a user-selected Netscape cookie file
pub(crate) const COOKIE_LIMIT: usize = 4 * 1024 * 1024;

// the browser snapshot policy only compiles where its consumers are: the
// Windows DPAPI cache and the connector bridge.
#[cfg(any(windows, test))]
pub(crate) const COUNT_LIMIT: usize = 1024;

const LINE_LIMIT: usize = 16 * 1024;
const DOMAIN_LIMIT: usize = 253;
const LABEL_LIMIT: usize = 63;
const PATH_LIMIT: usize = 2048;
const NAME_LIMIT: usize = 256;
const VALUE_LIMIT: usize = 8192;
const HEADERS: [&str; 2] = ["# Netscape HTTP Cookie File", "# HTTP Cookie File"];
const SESSION_NAMES: [&str; 3] = ["SAPISID", "__Secure-3PAPISID", "__Secure-1PAPISID"];

/// one cookie line; `domain` never carries the leading dot
#[derive(Clone, Copy, Debug)]
pub(crate) struct Row<'a> {
    pub(crate) domain: &'a str,
    /// the file's subdomain flag, not the domain's leading dot
    pub(crate) subdomains: bool,
    pub(crate) path: &'a str,
    pub(crate) secure: bool,
    pub(crate) http_only: bool,
    /// 0 for a session cookie
    pub(crate) expires: u64,
    pub(crate) name: &'a str,
    pub(crate) value: &'a str,
}

impl Row<'_> {
    /// whether this row carries a usable signed-in YouTube session at `now`
    fn signed_in(&self, now: u64) -> bool {
        SESSION_NAMES.contains(&self.name)
            && !self.value.is_empty()
            && (self.expires == 0 || self.expires > now)
            && self.path == "/"
            && self.covers_www()
    }

    fn covers_www(&self) -> bool {
        let domain = self.domain.to_ascii_lowercase();
        matches!(
            (self.subdomains, domain.as_str()),
            (true, "youtube.com") | (false, "www.youtube.com")
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    /// not a well-formed Netscape cookie file under the policy
    Format,
    /// the policy requires a signed-in YouTube session and there is none
    SignInRequired,
}

/// acceptance rules; the values live in the call-site constructors below
#[derive(Clone, Copy)]
pub(crate) struct Policy {
    youtube_only: bool,
    /// `Some(now)` requires a signed-in session that is usable at `now`
    signed_in: Option<u64>,
    /// maximum bytes of the cookie text, input or serialized output
    bytes: usize,
    /// maximum number of rows
    rows: Option<usize>,
    /// browser cookie-store caps and the subdomain-flag/domain pairing rule
    browser: bool,
}

impl Policy {
    /// `stream`'s user-selected file: any domain, no session requirement, no
    /// browser caps, at most a 4 MiB file of 16 KiB lines.
    pub(crate) const fn file() -> Self {
        Self {
            youtube_only: false,
            signed_in: None,
            bytes: COOKIE_LIMIT,
            rows: None,
            browser: false,
        }
    }

    /// a browser cookie-store snapshot: YouTube-only, signed-in, browser caps,
    /// `bytes` bound. `cache` passes its cached-cookie limit and the
    /// connector bridge its native message limit.
    #[cfg(any(windows, test))]
    pub(crate) const fn snapshot(now: u64, bytes: usize) -> Self {
        Self {
            youtube_only: true,
            signed_in: Some(now),
            bytes,
            rows: Some(COUNT_LIMIT),
            browser: true,
        }
    }
}

/// parse cookie text; the result is all-or-nothing, with no partial rows
pub(crate) fn parse(bytes: &[u8], policy: Policy) -> Result<Vec<Row<'_>>, Error> {
    if bytes.is_empty() || bytes.len() > policy.bytes {
        return Err(Error::Format);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Error::Format)?;
    if !text
        .lines()
        .take(5)
        .any(|line| HEADERS.contains(&line.trim_end_matches('\r')))
    {
        return Err(Error::Format);
    }
    let mut rows = Vec::new();
    for line in text.lines() {
        if line.len() > LINE_LIMIT {
            return Err(Error::Format);
        }
        let (line, http_only) = match line.strip_prefix("#HttpOnly_") {
            Some(line) => (line, true),
            None if line.starts_with('#') || line.is_empty() => continue,
            None => (line, false),
        };
        if policy.rows.is_some_and(|limit| rows.len() >= limit) {
            return Err(Error::Format);
        }
        let fields: Vec<_> = line.split('\t').collect();
        if fields.len() != 7 {
            return Err(Error::Format);
        }
        let subdomains = match fields[1] {
            "TRUE" => true,
            "FALSE" => false,
            _ => return Err(Error::Format),
        };
        if policy.browser && subdomains != fields[0].starts_with('.') {
            return Err(Error::Format);
        }
        let row = Row {
            domain: fields[0].strip_prefix('.').unwrap_or(fields[0]),
            subdomains,
            path: fields[2],
            secure: match fields[3] {
                "TRUE" => true,
                "FALSE" => false,
                _ => return Err(Error::Format),
            },
            http_only,
            expires: fields[4].parse().map_err(|_| Error::Format)?,
            name: fields[5],
            value: fields[6],
        };
        if !accepted(&row, &policy) {
            return Err(Error::Format);
        }
        rows.push(row);
    }
    require_session(&rows, &policy)?;
    Ok(rows)
}

/// `parse` as the DPAPI session cache's yes/no answer.
#[cfg(any(windows, test))]
pub(crate) fn validate(bytes: &[u8], policy: Policy) -> bool {
    parse(bytes, policy).is_ok()
}

/// serialize rows, validating each against `policy` and bounding the output by
/// `policy.bytes`
#[cfg(any(windows, test))]
pub(crate) fn serialize(rows: &[Row<'_>], policy: Policy) -> Result<Vec<u8>, Error> {
    use std::fmt::Write as _;

    if policy.rows.is_some_and(|limit| rows.len() > limit) {
        return Err(Error::Format);
    }
    let mut output = String::from("# Netscape HTTP Cookie File\n");
    for row in rows {
        if !accepted(row, &policy) {
            return Err(Error::Format);
        }
        // writing to a `String` cannot fail
        let _ = writeln!(
            output,
            "{}{}{}\t{}\t{}\t{}\t{}\t{}\t{}",
            if row.http_only { "#HttpOnly_" } else { "" },
            if row.subdomains { "." } else { "" },
            row.domain,
            if row.subdomains { "TRUE" } else { "FALSE" },
            row.path,
            if row.secure { "TRUE" } else { "FALSE" },
            row.expires,
            row.name,
            row.value,
        );
        if output.len() > policy.bytes {
            return Err(Error::Format);
        }
    }
    require_session(rows, &policy)?;
    Ok(output.into_bytes())
}

fn accepted(row: &Row<'_>, policy: &Policy) -> bool {
    valid_domain(row.domain)
        && (!policy.youtube_only || youtube_domain(row.domain))
        && valid_path(row.path, policy.browser)
        && valid_name(row.name, policy.browser)
        && valid_value(row.value, policy.browser)
}

fn require_session(rows: &[Row<'_>], policy: &Policy) -> Result<(), Error> {
    let Some(now) = policy.signed_in else {
        return Ok(());
    };
    if rows.iter().any(|row| row.signed_in(now)) {
        return Ok(());
    }
    Err(Error::SignInRequired)
}

fn youtube_domain(domain: &str) -> bool {
    let domain = domain.to_ascii_lowercase();
    domain == "youtube.com" || domain.ends_with(".youtube.com")
}

fn valid_domain(domain: &str) -> bool {
    domain.len() <= DOMAIN_LIMIT
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= LABEL_LIMIT
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn valid_path(path: &str, browser: bool) -> bool {
    path.starts_with('/')
        && (!browser || path.len() <= PATH_LIMIT)
        && path
            .bytes()
            .all(|byte| (0x21..=0x7e).contains(&byte) && byte != b';')
}

fn valid_name(name: &str, browser: bool) -> bool {
    !name.is_empty() && (!browser || name.len() <= NAME_LIMIT) && name.bytes().all(header_token)
}

fn valid_value(value: &str, browser: bool) -> bool {
    (!browser || value.len() <= VALUE_LIMIT) && !value.chars().any(char::is_control)
}

/// HTTP token bytes; cookie names and request header names share the grammar
pub(crate) fn header_token(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn file(lines: &[&str]) -> Vec<u8> {
        let mut text = String::from("# Netscape HTTP Cookie File\n");
        for line in lines {
            text.push_str(line);
            text.push('\n');
        }
        text.into_bytes()
    }

    fn snapshot() -> Policy {
        Policy::snapshot(NOW, COOKIE_LIMIT)
    }

    #[test]
    fn user_files_accept_any_domain_without_a_session() {
        let bytes = file(&[
            ".example.com\tTRUE\t/\tFALSE\t0\tpreference\tsynthetic",
            ".youtube.com\tFALSE\t/\tTRUE\t0\tSID\tsynthetic",
        ]);
        let rows = parse(&bytes, Policy::file()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].domain, "example.com");
        assert!(rows[0].subdomains && !rows[0].http_only && !rows[0].secure);
        assert!(!rows[1].subdomains);
        assert_eq!(parse(&bytes, snapshot()).unwrap_err(), Error::Format);
    }

    #[test]
    fn headers_comments_and_httponly_rows_parse() {
        for header in ["# Netscape HTTP Cookie File", "# HTTP Cookie File"] {
            let bytes = format!("{header}\n\n# a comment\n#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic\n");
            let rows = parse(bytes.as_bytes(), snapshot()).unwrap();
            assert_eq!(rows.len(), 1);
            assert!(rows[0].http_only && rows[0].secure && rows[0].subdomains);
            assert_eq!(rows[0].path, "/");
            assert_eq!(rows[0].expires, 0);
        }
        for invalid in [
            b"not a netscape file".as_slice(),
            b"\xff\xfe",
            b"\n\n\n\n\n\n# Netscape HTTP Cookie File\n",
            b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tname\n",
            b"# Netscape HTTP Cookie File\n.youtube.com\tMAYBE\t/\tTRUE\t0\tname\tvalue\n",
            b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\tyesterday\tname\tvalue\n",
            b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\trelative\tTRUE\t0\tname\tvalue\n",
            b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tname\tbad\rvalue\n",
        ] {
            assert_eq!(parse(invalid, Policy::file()).unwrap_err(), Error::Format);
        }
        assert!(parse(b"# Netscape HTTP Cookie File\n", Policy::file())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn browser_snapshots_require_a_signed_in_youtube_session() {
        for line in [
            ".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic",
            ".youtube.com\tTRUE\t/\tTRUE\t0\t__Secure-3PAPISID\tsynthetic",
            ".youtube.com\tTRUE\t/\tTRUE\t0\t__Secure-1PAPISID\tsynthetic",
            "www.youtube.com\tFALSE\t/\tTRUE\t0\tSAPISID\tsynthetic",
            ".youtube.com\tTRUE\t/\tFALSE\t0\tSAPISID\tsynthetic",
        ] {
            assert!(parse(&file(&[line]), snapshot()).is_ok(), "{line}");
        }
        for line in [
            ".youtube.com\tTRUE\t/\tTRUE\t0\tSID\tsynthetic",
            ".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\t",
            ".youtube.com\tTRUE\t/watch\tTRUE\t0\tSAPISID\tsynthetic",
            ".youtube.com\tTRUE\t/\tTRUE\t1\tSAPISID\tsynthetic",
            ".music.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic",
            "youtube.com\tFALSE\t/\tTRUE\t0\tSAPISID\tsynthetic",
        ] {
            assert_eq!(
                parse(&file(&[line]), snapshot()).unwrap_err(),
                Error::SignInRequired,
                "{line}"
            );
            assert!(parse(&file(&[line]), Policy::file()).is_ok(), "{line}");
        }
    }

    #[test]
    fn browser_snapshots_cap_fields_and_pair_the_subdomain_flag() {
        let line = |name: &str, value: &str, path: &str| {
            format!(".youtube.com\tTRUE\t{path}\tTRUE\t0\t{name}\t{value}")
        };
        for rejected in [
            line(&"n".repeat(NAME_LIMIT + 1), "synthetic", "/"),
            line("SAPISID", &"v".repeat(VALUE_LIMIT + 1), "/"),
            line(
                "SAPISID",
                "synthetic",
                &format!("/{}", "p".repeat(PATH_LIMIT)),
            ),
        ] {
            let bytes = file(&[&rejected]);
            assert!(parse(&bytes, Policy::file()).is_ok());
            assert_eq!(parse(&bytes, snapshot()).unwrap_err(), Error::Format);
        }
        for rejected in [
            ".youtube.com\tFALSE\t/\tTRUE\t0\tSAPISID\tsynthetic",
            "www.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic",
        ] {
            let bytes = file(&[rejected]);
            assert!(parse(&bytes, Policy::file()).is_ok());
            assert_eq!(parse(&bytes, snapshot()).unwrap_err(), Error::Format);
        }
    }

    #[test]
    fn browser_snapshots_bound_rows_bytes_and_lines() {
        let rows: Vec<String> = (0..=COUNT_LIMIT)
            .map(|index| format!(".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID{index}\tsynthetic"))
            .collect();
        let lines: Vec<&str> = rows.iter().map(String::as_str).collect();
        let bytes = file(&lines);
        assert_eq!(parse(&bytes, snapshot()).unwrap_err(), Error::Format);
        assert!(parse(&bytes, Policy::file()).is_ok());

        let bytes = file(&[".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic"]);
        assert_eq!(
            parse(&bytes, Policy::snapshot(NOW, 32)).unwrap_err(),
            Error::Format
        );
        assert!(validate(&bytes, snapshot()));
        let expiring = file(&[".youtube.com\tTRUE\t/\tTRUE\t1800000005\tSAPISID\tsynthetic"]);
        assert!(validate(&expiring, snapshot()));
        assert!(!validate(
            &expiring,
            Policy::snapshot(NOW + 5, COOKIE_LIMIT)
        ));

        let long = file(&[&format!(
            ".example.com\tTRUE\t/\tFALSE\t0\tname\t{}",
            "v".repeat(LINE_LIMIT)
        )]);
        assert_eq!(parse(&long, Policy::file()).unwrap_err(), Error::Format);
    }

    #[test]
    fn serialization_writes_the_file_and_enforces_its_bounds() {
        let row = Row {
            domain: "youtube.com",
            subdomains: true,
            path: "/",
            secure: true,
            http_only: true,
            expires: 0,
            name: "SAPISID",
            value: "synthetic",
        };
        let scoped = Row {
            domain: "www.youtube.com",
            subdomains: false,
            path: "/watch",
            secure: false,
            http_only: false,
            expires: 1234,
            name: "preference",
            ..row
        };
        let bytes = serialize(&[row, scoped], snapshot()).unwrap();
        assert_eq!(
            String::from_utf8(bytes.clone()).unwrap(),
            "# Netscape HTTP Cookie File\n#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic\nwww.youtube.com\tFALSE\t/watch\tFALSE\t1234\tpreference\tsynthetic\n"
        );
        assert_eq!(parse(&bytes, Policy::file()).unwrap().len(), 2);
        assert_eq!(
            serialize(&[row, scoped], Policy::snapshot(NOW, 32)).unwrap_err(),
            Error::Format
        );
        assert_eq!(
            serialize(&[], snapshot()).unwrap_err(),
            Error::SignInRequired
        );
        for invalid in [
            Row {
                name: "name=value",
                ..row
            },
            Row {
                value: "synthetic\rvalue",
                ..row
            },
            Row {
                path: "/path;injection",
                ..row
            },
            Row {
                domain: "youtube.com.evil.test",
                ..row
            },
            Row {
                name: "preference",
                ..row
            },
        ] {
            let expected = if invalid.name == "preference" {
                Error::SignInRequired
            } else {
                Error::Format
            };
            assert_eq!(
                serialize(&[invalid], snapshot()).unwrap_err(),
                expected,
                "{invalid:?}"
            );
        }
        let many = vec![row; COUNT_LIMIT + 1];
        assert_eq!(serialize(&many, snapshot()).unwrap_err(), Error::Format);
    }

    #[test]
    fn header_tokens_follow_the_rfc_7230_grammar() {
        for byte in b"!#$%&'*+-.^_`|~0aZ9" {
            assert!(header_token(*byte), "{byte}");
        }
        for byte in b"\"(),/:;<=>?@[\\]{}\t \n" {
            assert!(!header_token(*byte), "{byte}");
        }
        assert!(!header_token(0x7f));
    }
}
