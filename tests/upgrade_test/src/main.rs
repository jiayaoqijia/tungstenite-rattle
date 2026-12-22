// SPDX-License-Identifier: GPL-3.0-only
//! Synthetic RFC example, coalesced first data frame and negative upgrades.
use std::io::{self, Read, Write, ErrorKind};
use ws_stream::Message;

const NONCE: &[u8] = b"dGhlIHNhbXBsZSBub25jZQ==";
const ACCEPT: &[u8] = b"s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";
const REQUEST: &str = "GET /chat HTTP/1.1\r\nHost: example.org:80\r\nConnection: keep-alive, UpgrADE\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: echo, chat\r\n\r\n";
const RESPONSE: &str = "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\nSec-WebSocket-Protocol: chat\r\n\r\n";

fn digest(x: &[u8]) -> io::Result<Vec<u8>> {
    assert_eq!(x, NONCE);
    Ok(ACCEPT.to_vec())
}
fn mask() -> io::Result<[u8;4]> { Ok([1,2,3,4]) }

struct Wire<'a> { input: &'a [u8], after: &'a [u8], output: Vec<u8>, chunk: usize }
impl Read for Wire<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.input.is_empty() && !self.after.is_empty() {
            assert_eq!(self.output, RESPONSE.as_bytes());
            self.input = self.after;
            self.after = &[];
        }
        let n = self.chunk.min(bytes.len());
        self.input.read(&mut bytes[..n])
    }
}
impl Write for Wire<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = self.chunk.min(bytes.len());
        self.output.extend_from_slice(&bytes[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

fn wire(input: &[u8], chunk: usize) -> Wire<'_> { Wire { input, after: &[], output: vec![], chunk } }

fn reject_server(bytes: &[u8]) {
    assert!(ws_handshake::accept(wire(bytes, 3), b"chat", digest, |_,_,_| true).is_err());
}
fn reject_client(bytes: &[u8]) {
    assert!(ws_handshake::client(wire(bytes, 2), b"localhost", b"/", b"chat", NONCE, digest, mask).is_err());
}

fn main() {
    let mut cases = 0usize;
    let mut incoming = REQUEST.as_bytes().to_vec();
    incoming.extend_from_slice(&[129,129,1,2,3,4,121]);
    let mut outgoing = RESPONSE.as_bytes().to_vec();
    outgoing.extend_from_slice(b"\x81\x01x");
    for n in 1..=incoming.len() {
        let mut separate = wire(REQUEST.as_bytes(), n);
        separate.after = &incoming[REQUEST.len()..];
        let mut server = ws_handshake::accept(separate, b"chat", digest,
            |host, path, header| host == b"example.org:80" && path == b"/chat" && header == REQUEST.as_bytes()).unwrap();
        assert_eq!(server.get_ref().output, RESPONSE.as_bytes());
        assert_eq!(server.read().unwrap(), Message::Text("x".into()));
        let mut client = ws_handshake::client(wire(&outgoing,n), b"example.org:80", b"/chat", b"chat", NONCE, digest, mask).unwrap();
        assert_eq!(client.get_ref().output, REQUEST.replace("keep-alive, UpgrADE","Upgrade").replace("echo, chat","chat").as_bytes());
        assert_eq!(client.read().unwrap(), Message::Text("x".into()));
        cases += 2;
    }

    // Reject bytes already read past a request before authorization,
    // even if those bytes form a syntactically valid first frame.
    for end in [REQUEST.len() + 1, incoming.len()] {
        let failed = ws_handshake::accept(wire(&incoming[..end], 8192), b"chat", digest,
            |_,_,_| panic!("unexpected authorization after premature bytes"));
        assert!(matches!(failed, Err(e) if e.kind() == ErrorKind::InvalidData));
        cases += 1;
    }
    for (old, new) in [
        ("GET", "POST"), ("GET", "get"), ("/chat", "relative"), ("/chat", "/chat#fragment"),
        ("1.1", "1.0"), ("Host:", "Host :"), ("example.org:80", "bad port"), ("example.org:80", ":80"),
        ("example.org:80", "abc:65536"), ("example.org:80", "abc:0"), ("example.org:80", "abc:80:81"),
        ("keep-alive, UpgrADE", "keep-alive, xupgrade"), ("keep-alive, UpgrADE", "upgrade,"),
        ("websocket", "bad"), ("13", "8"), ("ZQ==", "ZR=="), ("ZQ==", "ZQ=A"),
        ("b25j", "b2$j"), ("echo, chat", "echo, Chat"), ("echo, chat", "chat, chat"), ("echo, chat", "echo, bad token"),
        ("\r\nHost", "\nHost"), ("Host", " Host"), ("Upgrade:", "Upgrade:\r\nUpgrade:"),
        ("Host:", "Host: abc\r\nHost:"), ("GET", "GET\0"),
    ] {
        let bad = REQUEST.replace(old,new);
        assert_ne!(bad, REQUEST);
        reject_server(bad.as_bytes());
        cases += 1;
    }
    for field in ["Content-Length: 0","Transfer-Encoding: chunked","Sec-WebSocket-Extensions: x",
                  "Sec-WebSocket-Protocol: chat", "Sec-WebSocket-Version: 13",
                  "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==", "bad", "bad name: x", "a: v\0"] {
        let bad = REQUEST.replace("\r\n\r\n", &format!("\r\n{field}\r\n\r\n"));
        reject_server(bad.as_bytes());
        cases += 1;
    }
    for (old,new) in [
        ("101", "200"), ("101 ", "101"), ("HTTP/1.1", "HTTP/1.0"),
        ("s3pP","s3pX"), ("Upgrade: websocket", "Upgrade: not-websocket"),
        ("Connection: Upgrade", "Connection: xUpgrade"), ("chat","other"),
        ("chat","chat,other"), ("Sec-WebSocket-Protocol", "Unknown"),
        ("Connection:", "Connection: Upgrade\r\nConnection:"),
    ] {
        reject_client(RESPONSE.replace(old,new).as_bytes());
        cases += 1;
    }
    for n in 0..REQUEST.len() { reject_server(&REQUEST.as_bytes()[..n]); cases += 1; }
    for n in 0..RESPONSE.len() { reject_client(&RESPONSE.as_bytes()[..n]); cases += 1; }

    let denied = ws_handshake::accept(wire(REQUEST.as_bytes(), 2), b"chat", digest, |_,_,_| false);
    assert!(matches!(denied, Err(e) if e.kind() == ErrorKind::PermissionDenied));
    let mut big = REQUEST.as_bytes()[..REQUEST.len()-2].to_vec();
    big.extend_from_slice(b"X: ");
    big.resize(8192 - 4, b'1');
    big.extend_from_slice(b"\r\n\r\n");
    assert!(ws_handshake::accept(wire(&big,1024), b"chat", digest, |_,_,_| true).is_ok());
    big.insert(200, b'1');
    reject_server(&big);
    let mut fields = vec![1,2,3,4,5];
    fields.resize(32,0);
    assert!(ws_upgrade::fields(true,&fields));
    fields.push(0);
    assert!(!ws_upgrade::fields(true,&fields));
    for b in 0..=255u8 {
        let mut k = NONCE.to_vec();
        k[21] = b;
        assert_eq!(ws_upgrade::key(&k), b"AQgw".contains(&b));
        let valid = b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
        assert_eq!(ws_upgrade::token(&[b]), valid);
        cases += 2;
    }
    println!("upgrade_test: {} passed, 0 failed", cases);
}
