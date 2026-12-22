// SPDX-License-Identifier: GPL-3.0-only
//! Generate synthetic transcripts through the pinned frame writer and reader.
//! Fixed masks are fixtures only. No sockets, secret keys or network traffic.
use std::io::{self, Cursor, Read, Write};
use tungstenite::{Message, WebSocket, protocol::{Role, frame::{Frame, FrameHeader}}};

struct Wire<'a>(Cursor<&'a [u8]>);
impl Read for Wire<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> { self.0.read(b) }
}
impl Write for Wire<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> { Ok(b.len()) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

fn put(out: &mut Vec<u8>, b: &[u8]) {
    out.extend(u32::try_from(b.len()).unwrap().to_le_bytes());
    out.extend(b);
}

fn record(out: &mut Vec<u8>, server: bool, frames: &[(u8, bool, &[u8])], reads: u8) {
    let mut bytes = Vec::new();
    for &(op, fin, payload) in frames {
        let header = FrameHeader {
            opcode: op.into(),
            is_final: fin,
            mask: server.then_some([0x37, 0xfa, 0x21, 0x3d]),
            ..FrameHeader::default()
        };
        Frame::from_payload(header, payload.to_vec().into()).format(&mut bytes).unwrap();
    }
    out.push(server as u8);
    put(out, &bytes);
    out.push(reads);
    let role = if server { Role::Server } else { Role::Client };
    let mut socket = WebSocket::from_raw_socket(Wire(Cursor::new(&bytes)), role, None);
    for _ in 0..reads {
        let (tag, body) = match socket.read() {
            Ok(Message::Text(t)) => (1, t.as_bytes().to_vec()),
            Ok(Message::Binary(b)) => (2, b.to_vec()),
            Ok(Message::Ping(b)) => (9, b.to_vec()),
            Ok(Message::Pong(b)) => (10, b.to_vec()),
            Ok(Message::Close(None)) => (8, vec![]),
            Ok(Message::Close(Some(f))) => {
                let mut b = u16::from(f.code).to_be_bytes().to_vec();
                b.extend(f.reason.as_bytes());
                (8, b)
            }
            Ok(Message::Frame(_)) => unreachable!(),
            Err(tungstenite::Error::Protocol(_) | tungstenite::Error::Utf8(_)) => (255, vec![]),
            Err(e) => panic!("{e:?}"),
        };
        out.push(tag);
        put(out, &body);
    }
}

mod duplex;
fn main() {
    duplex::generate(std::path::PathBuf::from(std::env::args_os().nth(1).unwrap()).with_file_name("duplex.bin"));
    let mut out = b"TWS1".to_vec();
    let mut count = 0;
    for s in [false, true] {
        for n in (0..=256).chain([1023, 65535, 65536, 70000]) {
            let payload = (0..n).map(|i| (i * 37) as u8).collect::<Vec<_>>();
            record(&mut out, s, &[(2, true, &payload)], 1);
            count += 1;
            if n <= 125 {
                for op in [9, 10] {
                    record(&mut out, s, &[(op, true, &payload)], 1);
                    count += 1;
                }
            }
        }
        let msg = "απ🙂𐍈WebSocket".as_bytes();
        for i in 0..=msg.len() {
            for j in i..=msg.len() {
                for op in [1, 2] {
                    record(&mut out, s, &[(op, false, &msg[..i]), (9, true, b"ping"),
                        (0, false, &msg[i..j]), (10, true, b"pong"), (0, true, &msg[j..])], 3);
                    count += 1;
                }
            }
        }
        for b in 0..=255 {
            record(&mut out, s, &[(1, true, &[b])], 1);
            count += 1;
        }
        for b in [&[][..], &[3, 232], &[3, 233, 98, 121, 101], &[15, 160]] {
            record(&mut out, s, &[(8, true, b)], 1);
            count += 1;
        }
        record(&mut out, s, &[(0, true, b"orphan")], 1);
        record(&mut out, s, &[(1, false, b"a"), (2, true, b"b")], 1);
        count += 2;
    }
    std::fs::write(std::env::args_os().nth(1).unwrap(), out).unwrap();
    println!("{count} reference transcripts");
}
