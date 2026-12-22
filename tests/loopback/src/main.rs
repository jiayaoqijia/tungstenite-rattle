// SPDX-License-Identifier: GPL-3.0-only
//! A peer of tests/oracle/src/bin/interop.rs. Standard I/O is reserved
//! for the trusted external provider. TCP is for the WebSocket only.
use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use ws_stream::{Message, WebSocket};

fn digest(nonce: &[u8]) -> io::Result<Vec<u8>> {
    assert_eq!(nonce.len(), 24);
    let mut output = io::stdout();
    output.write_all(nonce)?;
    output.flush()?;
    let mut value = vec![0u8;28];
    io::stdin().read_exact(&mut value)?;
    Ok(value)
}

fn mask() -> io::Result<[u8;4]> {
    let mut bytes = [0u8;4];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn echo<F: FnMut() -> io::Result<[u8;4]>>(mut ws: WebSocket<TcpStream, F>, server: bool, initiate: bool) {
    assert_eq!(ws.read().unwrap(), Message::Ping(b"go".to_vec()));
    let body = ws.read().unwrap();
    assert_eq!(body, Message::Text("a🙂z".into()));
    ws.write(&body).unwrap();
    ws.send(&Message::Binary(vec![0x5a;512])).unwrap();
    ws.send(&Message::Ping(b"back".to_vec())).unwrap();
    assert_eq!(ws.read().unwrap(), Message::Pong(b"back".to_vec()));
    if initiate { ws.try_close(&[]).unwrap(); }
    assert_eq!(ws.read().unwrap(), Message::Close(vec![]));
    ws.flush().unwrap();
    assert!(ws.exchanged());
    if !server {
        assert!(!ws.closed());
        assert_eq!(ws.read().unwrap_err().kind(), ErrorKind::NotConnected);
    }
    assert!(ws.closed());
}

fn main() {
    let server = std::env::args().nth(1).unwrap() == "server";
    let port: u16 = std::env::args().nth(2).unwrap().parse().unwrap();
    let protocol = std::env::args().nth(3).unwrap();
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    if server {
        let ws = ws_handshake::accept(stream, protocol.as_bytes(), digest,
            |host, path, _| host == b"localhost" && path == b"/echo").unwrap();
        echo(ws, true, !protocol.is_empty());
    } else {
        let mut nonce = [0u8;24];
        io::stdin().read_exact(&mut nonce).unwrap();
        let ws = ws_handshake::client(stream, b"localhost", b"/echo", protocol.as_bytes(), &nonce,
                                      digest, mask).unwrap();
        echo(ws, false, !protocol.is_empty());
    }
}
