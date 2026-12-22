// SPDX-License-Identifier: GPL-3.0-only
//! Blocking HTTP/1.1 opening handshake. Caller supplies a fresh nonce,
//! a trusted Sec-WebSocket-Accept provider and fresh per-frame masks.
//! This adapter is tested. Its ws_upgrade primitives have exact contracts.
use std::io::{self, ErrorKind, Read, Write};
use ws_stream::WebSocket;

const LIMIT: usize = 8192;
fn invalid() -> io::Error { ErrorKind::InvalidData.into() }

fn receive<S: Read>(s: &mut S) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let mut state = 0;
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while head.len() < LIMIT {
        let size = buf.len().min(LIMIT - head.len());
        let n = match s.read(&mut buf[..size]) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let (next, used) = ws_upgrade::feed(state, &buf[..n]);
        state = next;
        head.extend_from_slice(&buf[..used]);
        if state == 4 { return Ok((head, buf[used..n].to_vec())); }
    }
    Err(invalid())
}

fn transmit<S: Write>(s: &mut S, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > LIMIT { return Err(invalid()); }
    s.write_all(bytes)?;
    loop {
        match s.flush() {
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            result => return result,
        }
    }
}

fn visible(xs: &[u8]) -> bool {
    !xs.is_empty() && xs.len() <= LIMIT && xs.iter().all(|&b| b >= 33 && b <= 126)
}

fn host(xs: &[u8]) -> bool {
    if !visible(xs) { return false; }
    let mut parts = xs.split(|&b| b == b':');
    let name = parts.next().unwrap_or_default();
    if name.is_empty() || !name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'.' || *b == b'-') {
        return false;
    }
    if let Some(port) = parts.next() {
        if port.is_empty() || port.len() > 5 || !port.iter().all(|b| b.is_ascii_digit()) { return false; }
        let mut n = 0u32;
        for b in port { n = 10 * n + (b - 48) as u32; }
        if n == 0 || n > 65535 { return false; }
    }
    parts.next().is_none()
}

fn path(xs: &[u8]) -> bool {
    visible(xs) && xs[0] == b'/' && !xs.contains(&b'#') && !xs.contains(&92)
}

fn trim(mut v: &[u8]) -> &[u8] {
    while !v.is_empty() && (v[0] == 32 || v[0] == 9) { v = &v[1..]; }
    while !v.is_empty() && (v[v.len()-1] == 32 || v[v.len()-1] == 9) { v = &v[..v.len()-1]; }
    v
}

fn contains_token(value: &[u8], wanted: &[u8], exact: bool) -> bool {
    let mut found = false;
    let mut seen: Vec<&[u8]> = Vec::new();
    for item in value.split(|&b| b == b',') {
        let t = trim(item);
        if !ws_upgrade::token(t) { return false; }
        if exact {
            if seen.contains(&t) { return false; }
            seen.push(t);
        }
        if (exact && t == wanted) || (!exact && t.eq_ignore_ascii_case(wanted)) { found = true; }
    }
    found || wanted.is_empty()
}

fn challenge_value<D: FnMut(&[u8]) -> io::Result<Vec<u8>>>(digest: &mut D, nonce: &[u8]) -> io::Result<Vec<u8>> {
    if !ws_upgrade::key(nonce) { return Err(invalid()); }
    let result = digest(nonce)?;
    if result.len()!=28 || !visible(&result) || result[27] != 61 { return Err(invalid()); }
    Ok(result)
}

struct Checked<'a> { authority: &'a [u8], target: &'a [u8], nonce: &'a [u8] }

fn check<'a>(head: &'a [u8], request: bool, protocol: &[u8], expected: &[u8]) -> io::Result<Checked<'a>> {
    let mut lines = head.split(|&b| b == 10);
    let line = lines.next().ok_or_else(invalid)?.strip_suffix(b"\r").ok_or_else(invalid)?;
    let mut fields = Vec::new();
    let mut checked = Checked { authority: &[], target: &[], nonce: &[] };
    if request {
        let target = line.strip_prefix(b"GET ").ok_or_else(invalid)?
            .strip_suffix(b" HTTP/1.1").ok_or_else(invalid)?;
        if !path(target) { return Err(invalid()); }
        checked.target = target;
    } else {
        let reason = line.strip_prefix(b"HTTP/1.1 101 ").ok_or_else(invalid)?;
        if !reason.iter().all(|&b| b >= 32 && b < 127) { return Err(invalid()); }
    }
    let mut selected = false;
    for raw in lines {
        let line = raw.strip_suffix(b"\r").ok_or_else(invalid)?;
        if line.is_empty() { break; }
        let pos = line.iter().position(|&b| b == b':').ok_or_else(invalid)?;
        let name = &line[..pos];
        let v = trim(&line[pos+1..]);
        if !ws_upgrade::token(name) || v.iter().any(|&b| (b < 32 && b != 9) || b >= 127) { return Err(invalid()); }
        let kind = if name.eq_ignore_ascii_case(b"host") {
            if !host(v) { return Err(invalid()); }
            checked.authority = v;
            1
        } else if name.eq_ignore_ascii_case(b"upgrade") {
            if !v.eq_ignore_ascii_case(b"websocket") { return Err(invalid()); }
            2
        } else if name.eq_ignore_ascii_case(b"connection") {
            if !contains_token(v, b"upgrade", false) { return Err(invalid()); }
            3
        } else if name.eq_ignore_ascii_case(b"sec-websocket-key") {
            if !ws_upgrade::key(v) { return Err(invalid()); }
            checked.nonce = v;
            4
        } else if name.eq_ignore_ascii_case(b"sec-websocket-version") {
            if v != b"13" { return Err(invalid()); }
            5
        } else if name.eq_ignore_ascii_case(b"sec-websocket-accept") {
            if v != expected { return Err(invalid()); }
            6
        } else if name.eq_ignore_ascii_case(b"sec-websocket-protocol") {
            if request {
                if !contains_token(v, protocol, true) { return Err(invalid()); }
            } else if protocol.is_empty() || v != protocol { return Err(invalid()); }
            selected = true;
            7
        } else if name.eq_ignore_ascii_case(b"transfer-encoding") ||
            name.eq_ignore_ascii_case(b"content-length") || name.eq_ignore_ascii_case(b"sec-websocket-extensions") {
            8
        } else { 0 };
        fields.push(kind);
        if fields.len() > 32 { return Err(invalid()); }
    }
    if !ws_upgrade::fields(request, &fields) || (!protocol.is_empty() && !selected) { return Err(invalid()); }
    Ok(checked)
}

fn complete(head: &mut Vec<u8>, protocol: &[u8]) {
    if !protocol.is_empty() {
        head.extend_from_slice(b"\r\nSec-WebSocket-Protocol: ");
        head.extend_from_slice(protocol);
    }
    head.extend_from_slice(b"\r\n\r\n");
}

fn protocol_ok(protocol: &[u8]) -> bool {
    protocol.is_empty() || (protocol.len() <= LIMIT && ws_upgrade::token(protocol))
}

/// Upgrade a connected blocking stream. Supply the Base64 of a fresh 16-byte nonce.
/// A nonempty protocol must be selected exactly. On error the stream is dropped.
pub fn client<S, D, F>(mut socket: S, authority: &[u8], target: &[u8], protocol: &[u8],
                        nonce: &[u8], mut digest: D, fresh: F) -> io::Result<WebSocket<S,F>>
where S: Read + Write, D: FnMut(&[u8]) -> io::Result<Vec<u8>>, F: FnMut() -> io::Result<[u8;4]> {
    if !host(authority) || !path(target) || !protocol_ok(protocol) { return Err(invalid()); }
    let expected = challenge_value(&mut digest, nonce)?;
    let mut head = b"GET ".to_vec();
    head.extend_from_slice(target);
    head.extend_from_slice(b" HTTP/1.1\r\nHost: ");
    head.extend_from_slice(authority);
    head.extend_from_slice(b"\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: ");
    head.extend_from_slice(nonce);
    complete(&mut head, protocol);
    transmit(&mut socket, &head)?;
    let (response, tail) = receive(&mut socket)?;
    check(&response, false, protocol, &expected)?;
    WebSocket::from_partially_read(socket, false, fresh, &tail)
}

fn no_mask() -> io::Result<[u8;4]> { Err(invalid()) }

/// Upgrade a blocking server stream only after the caller authorizes the
/// authority, request target and complete header bytes. The selected protocol
/// must have been offered. An empty protocol declines all offered protocols.
pub fn accept<S, D, A>(mut socket: S, protocol: &[u8], mut digest: D, authorize: A)
    -> io::Result<WebSocket<S, fn() -> io::Result<[u8;4]>>>
where S: Read + Write, D: FnMut(&[u8]) -> io::Result<Vec<u8>>, A: FnOnce(&[u8], &[u8], &[u8]) -> bool {
    if !protocol_ok(protocol) { return Err(invalid()); }
    let (request, tail) = receive(&mut socket)?;
    // RFC 6455 §4.1 requires the client to wait for our response.
    // Only a client may retain frame bytes coalesced with a 101.
    if !tail.is_empty() { return Err(invalid()); }
    let checked = check(&request, true, protocol, &[])?;
    if !authorize(checked.authority, checked.target, &request) { return Err(ErrorKind::PermissionDenied.into()); }
    let response = challenge_value(&mut digest, checked.nonce)?;
    let mut head = b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: ".to_vec();
    head.extend_from_slice(&response);
    complete(&mut head, protocol);
    transmit(&mut socket, &head)?;
    Ok(WebSocket::from_raw_socket(socket, true, no_mask as fn() -> io::Result<[u8;4]>))
}
