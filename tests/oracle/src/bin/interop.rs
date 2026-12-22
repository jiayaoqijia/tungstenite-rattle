// SPDX-License-Identifier: GPL-3.0-only
//! Run both WebSocket roles on loopback. A separate pipe supplies the
//! challenge and digest, independently of the TCP stream carrying frames.
use std::{io::{Read, Write}, net::{TcpListener, TcpStream}, process::{Command, Stdio}, time::Duration};
use tungstenite::{
    client::IntoClientRequest,
    handshake::{client::generate_key, derive_accept_key, server::{Request, Response}},
    protocol::frame::{Frame, coding::{OpCode, Data}},
    Message, WebSocket,
};

fn peer(stream: TcpStream, server: bool, named: bool) -> WebSocket<TcpStream> {
    let timeout = Some(Duration::from_secs(8));
    stream.set_read_timeout(timeout).unwrap();
    stream.set_write_timeout(timeout).unwrap();
    if server {
        tungstenite::accept_hdr(stream, move |req: &Request, mut resp: Response| {
            assert_eq!(req.uri().path(), "/echo");
            if named {
                assert_eq!(req.headers()["Sec-WebSocket-Protocol"], "chat");
                resp.headers_mut().insert("Sec-WebSocket-Protocol", "chat".parse().unwrap());
            }
            Ok(resp)
        }).unwrap()
    } else {
        let mut req = "ws://localhost/echo".into_client_request().unwrap();
        if named {
            req.headers_mut().insert("Sec-WebSocket-Protocol", "other, chat".parse().unwrap());
        }
        let (ws, response) = tungstenite::client(req, stream).unwrap();
        if named { assert_eq!(response.headers()["Sec-WebSocket-Protocol"], "chat"); }
        ws
    }
}

fn run(path: &std::ffi::OsStr, server: bool, named: bool) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut child = Command::new(path)
        .arg(if server { "server" } else { "client" })
        .arg(listener.local_addr().unwrap().port().to_string())
        .arg(if named { "chat" } else { "" })
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut output = child.stdout.take().unwrap();
    let mut input = child.stdin.take().unwrap();
    let provider = std::thread::spawn(move || {
        if !server { input.write_all(generate_key().as_bytes()).unwrap(); }
        let mut request = [0; 24];
        output.read_exact(&mut request).unwrap();
        input.write_all(derive_accept_key(&request).as_bytes()).unwrap();
    });
    let mut socket = None;
    for _ in 0..800 {
        assert!(child.try_wait().unwrap().is_none(), "Rattle peer failed during startup");
        if let Ok((stream, _)) = listener.accept() { socket = Some(stream); break; }
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut ws = peer(socket.expect("connection timeout"), !server, named);
    provider.join().unwrap();
    let text = "a🙂z";
    ws.write(Message::Frame(Frame::message(text.as_bytes()[..3].to_vec(), OpCode::Data(Data::Text), false))).unwrap();
    ws.write(Message::Ping(b"go".to_vec().into())).unwrap();
    ws.send(Message::Frame(Frame::message(text.as_bytes()[3..].to_vec(), OpCode::Data(Data::Continue), true))).unwrap();
    assert_eq!(ws.read().unwrap(), Message::Pong(b"go".to_vec().into()));
    assert_eq!(ws.read().unwrap(), Message::Text(text.into()));
    assert_eq!(ws.read().unwrap(), Message::Binary(vec![0x5a;512].into()));
    assert_eq!(ws.read().unwrap(), Message::Ping(b"back".to_vec().into()));
    ws.flush().unwrap();
    if !named { ws.close(None).unwrap(); }
    assert_eq!(ws.read().unwrap(), Message::Close(None));
    if named {
        match ws.flush() {
            Ok(()) | Err(tungstenite::Error::ConnectionClosed) => {}
            Err(e) => panic!("{e:?}"),
        }
    }
    drop(ws);
    assert!(child.wait().unwrap().success());
    println!("Rattle server={server}, protocol chat={named}, fragmented echo and close passed");
}

// The upstream server must reject premature bytes before writing a 101.
fn request_tail() {
    use tungstenite::{error::ProtocolError, Error, HandshakeError};
    struct Early(Vec<u8>);
    impl Read for Early {
        fn read(&mut self, dst: &mut [u8]) -> std::io::Result<usize> {
            assert!(self.0.len() <= dst.len());
            let n = self.0.len();
            dst[..n].copy_from_slice(&self.0);
            self.0.clear();
            Ok(n)
        }
    }
    impl Write for Early {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> { panic!("unexpected 101") }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    for extra in [&[129u8][..], &[129,129,1,2,3,4,121]] {
        let mut req = b"GET /chat HTTP/1.1\r\nHost: example.org:80\r\nConnection: keep-alive, UpgrADE\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: echo, chat\r\n\r\n".to_vec();
        req.extend_from_slice(extra);
        assert!(matches!(tungstenite::accept(Early(req)),
            Err(HandshakeError::Failure(Error::Protocol(ProtocolError::JunkAfterRequest)))));
    }
    println!("upstream rejected both premature request tails");
}

fn main() {
    request_tail();
    let path = std::env::args_os().nth(1).unwrap();
    for server in [false, true] {
        for named in [false, true] { run(&path, server, named); }
    }
    println!("interop: 4 passed, 0 failed");
}
