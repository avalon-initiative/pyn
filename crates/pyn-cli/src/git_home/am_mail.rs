//! Reading patch emails as `git am` does: an mbox split into messages, and one message into the author, date,
//! commit message and patch. UTF-8 and ASCII bodies only.

use anyhow::{Result, bail};

/// One email read for `am`.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Mail {
    pub name: String,
    pub email: String,
    pub date: Option<String>,
    pub subject: String,
    pub message_id: Option<String>,
    /// The message after the subject, without leading or trailing blank lines.
    pub body: Vec<u8>,
    /// From the `---` line or the first diff line to the end.
    pub patch: Vec<u8>,
}

fn is_from_line(line: &[u8]) -> bool {
    if line.len() < 20 || !line.starts_with(b"From ") {
        return false;
    }
    let text = String::from_utf8_lossy(line);
    let Some(colon) = text.rfind(':') else {
        return false;
    };
    let digits = |at: Option<usize>| {
        at.and_then(|a| text.as_bytes().get(a..a + 2))
            .is_some_and(|d| d.iter().all(u8::is_ascii_digit))
    };
    digits(colon.checked_sub(2)) && digits(Some(colon + 1))
}

/// The messages of an mbox; input that does not begin with a `From ` line is one message. A file that does not
/// look like mail is refused (`detect`); standard input is taken as it comes.
pub(super) fn split_mbox(input: &[u8], detect: bool) -> Result<Vec<Vec<u8>>> {
    let start = input.iter().take_while(|b| **b == b'\n').count();
    let input = input.get(start..).unwrap_or_default();
    if detect
        && !input.starts_with(b"From ")
        && !input.starts_with(b"From: ")
        && !looks_like_mail(input)
    {
        bail!("Patch format detection failed.");
    }
    if !is_from_line(input.split(|b| *b == b'\n').next().unwrap_or_default()) {
        return Ok(vec![input.to_vec()]);
    }
    let mut mails: Vec<Vec<u8>> = Vec::new();
    for line in input.split_inclusive(|b| *b == b'\n') {
        if is_from_line(line) {
            mails.push(Vec::new());
        }
        if let Some(last) = mails.last_mut() {
            last.extend_from_slice(line);
        }
    }
    Ok(mails)
}

fn looks_like_mail(input: &[u8]) -> bool {
    input.split(|b| *b == b'\n').next().is_some_and(|l| {
        l.iter()
            .position(|b| *b == b':')
            .is_some_and(|i| i > 0 && l.get(..i).is_some_and(|k| !k.contains(&b' ')))
    })
}

fn q_decode(text: &str) -> Vec<u8> {
    let mut b = text.as_bytes();
    let mut out = Vec::new();
    while let Some((&c, rest)) = b.split_first() {
        let hex = (c == b'=')
            .then(|| rest.get(..2))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        b = rest;
        match (c, hex) {
            (_, Some(v)) => {
                out.push(v);
                b = rest.get(2..).unwrap_or_default();
            }
            (b'_', None) => out.push(b' '),
            (c, None) => out.push(c),
        }
    }
    out
}

fn b_decode(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in text.bytes().filter(|c| *c != b'=') {
        let Some((_, v)) = ALPHABET.iter().zip(0u32..).find(|(a, _)| **a == c) else {
            continue;
        };
        acc = ((acc << 6) | v) & 0xffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.extend(u8::try_from((acc >> bits) & 0xff).ok());
        }
    }
    out
}

/// A header value with its RFC 2047 words decoded (UTF-8 and ASCII charsets).
fn decode_words(value: &str) -> Result<String> {
    let mut out = Vec::new();
    let mut rest = value;
    let mut after_word = false;
    while let Some((plain, marked)) = rest.split_once("=?") {
        let mut parts = marked.splitn(3, '?');
        let word = match (parts.next(), parts.next(), parts.next()) {
            (Some(cs), Some(enc), Some(tail)) => tail
                .split_once("?=")
                .map(|(data, after)| (cs, enc, data, after)),
            _ => None,
        };
        let Some((charset, enc, data, after)) = word else {
            out.extend_from_slice(plain.as_bytes());
            out.extend_from_slice(b"=?");
            rest = marked;
            after_word = false;
            continue;
        };
        if !(after_word && plain.trim().is_empty()) {
            out.extend_from_slice(plain.as_bytes());
        }
        if !charset.eq_ignore_ascii_case("utf-8") && !charset.eq_ignore_ascii_case("us-ascii") {
            bail!("pyn am cannot read the charset {charset} yet");
        }
        match enc {
            "q" | "Q" => out.extend(q_decode(data)),
            "b" | "B" => out.extend(b_decode(data)),
            _ => bail!("unknown header encoding {enc}"),
        }
        rest = after;
        after_word = true;
    }
    out.extend_from_slice(rest.as_bytes());
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Name and address from a `From:` header value.
fn parse_from(value: &str) -> (String, String) {
    let value = value.trim();
    if let Some((before, after)) = value.split_once('<')
        && let Some((inside, _)) = after.rsplit_once('>')
    {
        let email = inside.trim().to_string();
        let mut name = before.trim().to_string();
        if let Some(inner) = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')) {
            let mut plain = String::new();
            let mut chars = inner.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    plain.extend(chars.next());
                } else {
                    plain.push(c);
                }
            }
            name = plain;
        }
        return (if name.is_empty() { email.clone() } else { name }, email);
    }
    if let Some((before, after)) = value.split_once('(')
        && let Some((inside, _)) = after.rsplit_once(')')
    {
        return (inside.trim().to_string(), before.trim().to_string());
    }
    (value.to_string(), value.to_string())
}

/// Removes `Re:` and bracketed tags such as `[PATCH 1/2]` from the front of a subject.
fn clean_subject(subject: &str) -> String {
    let mut s = subject.trim_start();
    loop {
        if let Some(rest) = s
            .get(..3)
            .filter(|p| p.eq_ignore_ascii_case("re:"))
            .and_then(|_| s.get(3..))
        {
            s = rest.trim_start();
        } else if s.starts_with('[')
            && let Some((_, rest)) = s.split_once(']')
        {
            s = rest.trim_start();
        } else {
            break;
        }
    }
    s.trim().to_string()
}

fn patch_break(line: &[u8]) -> bool {
    line.starts_with(b"diff -")
        || line.starts_with(b"Index: ")
        || (line.starts_with(b"---")
            && (line.get(3) == Some(&b'\n')
                || (line.get(3) == Some(&b' ')
                    && line.get(4).is_some_and(|c| !c.is_ascii_whitespace()))))
}

/// Reads the headers into `(name, value)` pairs with continuation lines joined; returns where the body starts.
fn headers(mail: &[u8]) -> (Vec<(String, String)>, usize) {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut pos = 0;
    let mut first = true;
    while pos < mail.len() {
        let pos_before = pos;
        let rest = mail.get(pos..).unwrap_or_default();
        let len = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
        let end = pos + len;
        let line = String::from_utf8_lossy(rest.get(..len).unwrap_or_default())
            .trim_end_matches('\r')
            .to_string();
        pos = (end + 1).min(mail.len());
        if line.is_empty() {
            break;
        }
        if first && line.starts_with("From ") {
            first = false;
            continue;
        }
        first = false;
        let header_like = line.split_once(':').is_some_and(|(k, _)| {
            !k.is_empty() && k.bytes().all(|b| (b'!'..=b'~').contains(&b) && b != b':')
        });
        if !header_like && !line.starts_with([' ', '\t']) {
            return (out, pos_before);
        }
        if line.starts_with([' ', '\t']) {
            if let Some((_, v)) = out.last_mut() {
                v.push(' ');
                v.push_str(line.trim());
            }
        } else if let Some((k, v)) = line.split_once(':') {
            out.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    (out, pos)
}

pub(super) fn parse_mail(mail: &[u8]) -> Result<Mail> {
    let (heads, body_at) = headers(mail);
    let get = |name: &str| {
        heads
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    };
    if let Some(t) = get("content-type") {
        let lower = t.to_ascii_lowercase();
        if lower.contains("multipart") {
            bail!("pyn am does not read multipart messages yet");
        }
        if let Some(cs) = lower.split("charset=").nth(1) {
            let cs = cs.trim_matches(|c: char| c == '"' || c == ';' || c.is_whitespace());
            if !cs.is_empty() && !matches!(cs, "utf-8" | "us-ascii") {
                bail!("pyn am cannot read the charset {cs} yet");
            }
        }
    }
    if let Some(enc) = get("content-transfer-encoding")
        && !matches!(enc.to_ascii_lowercase().as_str(), "7bit" | "8bit")
    {
        bail!("pyn am cannot read the transfer encoding {enc} yet");
    }
    let (mut name, mut email) = (String::new(), String::new());
    if let Some(from) = get("from") {
        (name, email) = parse_from(&decode_words(&from)?);
    }
    let mut date = get("date");
    let mut subject = decode_words(&get("subject").unwrap_or_default())?;
    let message_id = get("message-id");
    let body = mail.get(body_at..).unwrap_or_default();
    // A header block at the top of the body overrides the email's own headers.
    let mut seen_any = false;
    let mut pending: Option<(String, String)> = None;
    let mut inbody_done = false;
    let mut message: Vec<u8> = Vec::new();
    let mut patch: Vec<u8> = Vec::new();
    for line in body.split_inclusive(|b| *b == b'\n') {
        if !patch.is_empty() || patch_break(line) {
            patch.extend_from_slice(line);
            continue;
        }
        if !inbody_done {
            let text = String::from_utf8_lossy(line)
                .trim_end_matches(['\n', '\r'])
                .to_string();
            if let Some((k, v)) = text.split_once(':')
                && matches!(k.to_ascii_lowercase().as_str(), "from" | "subject" | "date")
                && !k.contains(' ')
            {
                if let Some((pk, pv)) = pending.take() {
                    apply_inbody(&pk, &pv, &mut name, &mut email, &mut date, &mut subject)?;
                }
                pending = Some((k.to_ascii_lowercase(), v.trim().to_string()));
                seen_any = true;
                continue;
            }
            if text.starts_with([' ', '\t'])
                && let Some((_, pv)) = pending.as_mut()
            {
                pv.push(' ');
                pv.push_str(text.trim());
                continue;
            }
            if let Some((pk, pv)) = pending.take() {
                apply_inbody(&pk, &pv, &mut name, &mut email, &mut date, &mut subject)?;
            }
            inbody_done = true;
            if seen_any && text.is_empty() {
                continue;
            }
        }
        message.extend_from_slice(line);
    }
    if let Some((pk, pv)) = pending.take() {
        apply_inbody(&pk, &pv, &mut name, &mut email, &mut date, &mut subject)?;
    }
    Ok(Mail {
        name,
        email,
        date,
        subject: clean_subject(&subject),
        message_id,
        body: message,
        patch,
    })
}

fn apply_inbody(
    key: &str,
    value: &str,
    name: &mut String,
    email: &mut String,
    date: &mut Option<String>,
    subject: &mut String,
) -> Result<()> {
    let value = decode_words(value)?;
    match key {
        "from" => (*name, *email) = parse_from(&value),
        "date" => *date = Some(value),
        _ => *subject = value,
    }
    Ok(())
}
