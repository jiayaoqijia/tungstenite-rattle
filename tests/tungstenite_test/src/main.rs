// SPDX-License-Identifier: GPL-3.0-only
//! Exercise short reads and writes against tungstenite 0.30.0 transcripts.
use ws_stream as websocket;
use websocket::{Message, WebSocket};
use std::io::{self, ErrorKind, Read, Write};

struct Wire<'a> {
    source: &'a [u8],
    target: Vec<u8>,
    chunk: usize,
    stall: Option<usize>,
    stall_flush: bool,
    interrupted: [bool; 3],
    zero: bool,
    flushes: usize,
    require_reply: bool,
    reset: u8,
}

impl Read for Wire<'_> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        if self.source.is_empty() {
            if self.require_reply { assert_eq!(self.flushes, 1); }
            if self.reset == 1 { return Err(ErrorKind::ConnectionReset.into()); }
        }
        if self.interrupted[0] {
            self.interrupted[0] = false;
            return Err(ErrorKind::Interrupted.into());
        }
        let n = dst.len().min(self.chunk);
        self.source.read(&mut dst[..n])
    }
}
impl Write for Wire<'_> {
    fn write(&mut self, src: &[u8]) -> io::Result<usize> {
        if self.reset == 2 { return Err(ErrorKind::ConnectionReset.into()); }
        if self.zero { return Ok(0); }
        if self.interrupted[1] {
            self.interrupted[1] = false;
            return Err(ErrorKind::Interrupted.into());
        }
        if Some(self.target.len()) == self.stall {
            self.stall = None;
            return Err(ErrorKind::WouldBlock.into());
        }
        let n = src.len().min(2);
        self.target.extend(&src[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.reset == 3 { return Err(ErrorKind::ConnectionReset.into()); }
        self.flushes += 1;
        if self.interrupted[2] {
            self.interrupted[2] = false;
            return Err(ErrorKind::Interrupted.into());
        }
        if self.stall_flush && !self.target.is_empty() {
            self.stall_flush = false;
            return Err(ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

fn wire(source: &[u8], chunk: usize) -> Wire<'_> {
    Wire { source, target: vec![], chunk, stall: None, stall_flush: false, interrupted: [false;3], zero: false, flushes: 0, require_reply: false, reset: 0 }
}

// A deterministic fixture, never a production mask provider.
fn key() -> io::Result<[u8; 4]> { Ok([0x37, 0xfa, 0x21, 0x3d]) }

fn take<'a>(buf: &mut &'a [u8], n: usize) -> &'a [u8] {
    let (x, rem) = buf.split_at(n);
    *buf = rem;
    x
}
fn blob<'a>(buf: &mut &'a [u8]) -> &'a [u8] {
    let n = u32::from_le_bytes(take(buf, 4).try_into().unwrap());
    take(buf, n as usize)
}

fn replay(file: &[u8]) -> usize {
    let mut buf = file;
    assert_eq!(take(&mut buf, 4), b"TWS1");
    let mut count = 0;
    let mut reads = 0;
    let mut refused = 0;
    while !buf.is_empty() {
        let server = take(&mut buf, 1)[0] == 1;
        let input = blob(&mut buf);
        let n = take(&mut buf, 1)[0];
        let mut conn = WebSocket::from_raw_socket(wire(input, 1 + count % 29), server, key);
        for _ in 0..n {
            let tag = take(&mut buf, 1)[0];
            let body = blob(&mut buf);
            let message = conn.read();
            if tag == 255 {
                assert_eq!(message.unwrap_err().kind(), ErrorKind::InvalidData);
                refused += 1;
            } else {
                let value = message.unwrap();
                assert_eq!(value.parts(), (tag, body));
                if n == 1 {
                    let mut reverse = WebSocket::from_raw_socket(wire(&[], 7), !server, key);
                    reverse.send(&value).unwrap();
                    assert_eq!(reverse.get_ref().target, input);
                }
            }
            reads += 1;
        }
        count += 1;
    }
    assert_eq!(count, 2562);
    assert_eq!(refused, 260);
    println!("{count} reference streams, {reads} reads, {refused} expected errors");
    reads
}

fn edges() {
    use websocket::SendError;
    let mut slow = wire(b"\x88\0", 2);
    slow.stall_flush = true;
    let mut close = WebSocket::from_raw_socket(slow, false, key);
    assert_eq!(close.read().unwrap(), Message::Close(vec![]));
    assert_eq!(close.flush().unwrap_err().kind(), ErrorKind::WouldBlock);
    assert!(!close.closed());
    close.flush().unwrap();
    assert!(close.exchanged() && !close.closed());
    assert_eq!(close.read().unwrap_err().kind(), ErrorKind::NotConnected);
    assert!(close.closed());
    let mut slow = wire(&[], 1);
    slow.stall = Some(2);
    let mut stalled = WebSocket::from_raw_socket(slow, true, key);
    let message = Message::Binary(vec![1]);
    assert!(matches!(stalled.send(&message), Err(SendError::Queued(e)) if e.kind() == ErrorKind::WouldBlock));
    stalled.flush().unwrap();
    assert_eq!(stalled.get_ref().target, &[130, 1, 1]);
    let mut blocked = WebSocket::from_raw_socket(wire(&[], 1), false, || Err(ErrorKind::WouldBlock.into()));
    assert!(matches!(blocked.send(&message), Err(SendError::Rejected(e)) if e.kind() == ErrorKind::WouldBlock));
    assert!(blocked.get_ref().target.is_empty());
    let mut wire_out = wire(&[], 1);
    wire_out.stall = Some(2);
    let mut ws = WebSocket::from_raw_socket(wire_out, true, key);
    ws.write(&Message::Text("hi".into())).unwrap();
    assert!(ws.get_ref().target.is_empty());
    assert_eq!(ws.flush().unwrap_err().kind(), ErrorKind::WouldBlock);
    ws.flush().unwrap();
    assert_eq!(ws.get_ref().target, b"\x81\x02hi");
    ws.close(&[]).unwrap();
    assert!(ws.write(&Message::Binary(vec![1])).is_err());
    assert_eq!(ws.get_ref().target, b"\x81\x02hi\x88\0");

    let mut v = WebSocket::from_raw_socket(wire(b"\x89\x02hi\x88\x02\x03\xe8", 2), false, key);
    assert_eq!(v.read().unwrap(), Message::Ping(b"hi".to_vec()));
    assert_eq!(v.read().unwrap(), Message::Close(vec![3, 232]));
    assert!(!v.closed());
    v.flush().unwrap();
    assert!(v.exchanged() && !v.closed());
    assert_eq!(v.read().unwrap_err().kind(), ErrorKind::NotConnected);
    assert!(v.closed());
    let out = &v.get_ref().target;
    let pong = ws_frame::decode(out, true).unwrap();
    assert_eq!(pong, (10, true, b"hi".to_vec(), 8));
    assert_eq!(ws_frame::decode(&out[pong.3..], true).unwrap(), (8, true, vec![3, 232], 8));

    use ws_frame::Error::{Invalid, NeedMore, TooLarge};
    for raw in [&[0xc1, 0][..], &[0x83, 0], &[0x09, 0], &[0x89, 126],
        &[0x82, 126, 0, 125], &[0x82, 127, 0, 0, 0, 0, 0, 0, 255, 255],
        &[0x82, 127, 128, 0, 0, 0, 0, 0, 0, 0], &[0x82, 128]] {
        assert_eq!(ws_frame::decode(raw, false), Err(Invalid));
    }
    assert_eq!(ws_frame::decode(&[0x82, 127, 0, 0, 0, 0, 1, 0, 0, 1], false), Err(TooLarge));
    assert_eq!(ws_frame::decode(&[0x82, 1], true), Err(Invalid));
    let hello = b"\x81\x85\x37\xfa\x21\x3d\x7f\x9f\x4d\x51\x58";
    for i in 0..hello.len() {
        assert_eq!(ws_frame::decode(&hello[..i], true), Err(NeedMore));
    }
    assert_eq!(ws_frame::decode(hello, true).unwrap(), (1, true, b"Hello".to_vec(), hello.len()));
    let mut b = ws_buffer::Buffer::new(4);
    assert!(b.push(b"abcd"));
    assert!(!b.push(b"x"));
    assert!(!b.consume(5));
    assert_eq!(b.pending(), b"abcd");
    assert!(b.consume(2));
    assert!(b.push(b"XY"));
    assert_eq!(b.pending(), b"cdXY");
}

mod duplex;

fn main() {
    let file = std::fs::read(std::env::args_os().nth(1).expect("fixture path")).unwrap();
    let reads = replay(&file);
    let duplex_file = std::fs::read(std::env::args_os().nth(2).expect("duplex path")).unwrap();
    let cases = duplex::replay(&duplex_file);
    duplex::regressions();
    edges();
    let mut strings = 0;
    for a in 0..=255u8 {
        for b in 0..=255u8 {
            for s in [&[a, b][..], &[a, b, 128], &[a, b, 191, 128]] {
                assert_eq!(ws_text::valid(s), std::str::from_utf8(s).is_ok());
                strings += 1;
            }
        }
    }
    println!("tungstenite_test: {} passed, 0 failed", reads + strings + cases);
}
