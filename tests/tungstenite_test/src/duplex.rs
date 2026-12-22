// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use ws_stream::SendError;

pub fn replay(mut buf: &[u8]) -> usize {
    assert_eq!(take(&mut buf, 4), b"DUP1");
    let mut count = 0;
    let mut strict = 0;
    let mut bad_gateway = 0;
    while !buf.is_empty() {
        let scenario = take(&mut buf, 1)[0];
        let server = take(&mut buf, 1)[0] != 0;
        let chunk = take(&mut buf, 1)[0] as usize;
        let data = blob(&mut buf);
        let mut socket = wire(blob(&mut buf), chunk);
        socket.stall = match scenario { 3 => Some(0), 8 => Some(2), _ => None };
        let mut i = 0u8;
        let mut ws = WebSocket::from_raw_socket(socket, server, move || {
            i += 1;
            Ok([0x37, 0xfa, 0x21, i])
        });
        let mut different = false;
        match scenario {
            0 => {
                ws.write(&Message::Text("first".into())).unwrap();
                ws.send(&Message::Binary(data.to_vec())).unwrap();
                ws.send(&Message::Ping(b"p".to_vec())).unwrap();
                ws.send(&Message::Pong(b"q".to_vec())).unwrap();
                ws.close(&[]).unwrap();
            }
            1..=4 => {
                assert_eq!(ws.read().unwrap(), Message::Ping(data.to_vec()));
                match scenario {
                    1 => ws.write(&Message::Pong(b"replace".to_vec())).unwrap(),
                    2 => ws.write(&Message::Binary(b"before".to_vec())).unwrap(),
                    3 => assert_eq!(ws.read().unwrap(), Message::Text("in".into())),
                    _ => {
                        assert_eq!(ws.read().unwrap(), Message::Ping(b"second".to_vec()));
                        assert_eq!(ws.read().unwrap(), Message::Close(vec![3,232]));
                    }
                }
            }
            5 => {
                let status = blob(&mut buf);
                let code = u16::from_be_bytes([data[0], data[1]]);
                if status != data { assert_eq!(status, b"\x03\xeaProtocol violation"); }
                if code == 1014 {
                    assert_ne!(status, data);
                    assert_eq!(ws.read().unwrap(), Message::Close(data.to_vec()));
                    ws.flush().unwrap();
                    let decoded = ws_frame::decode(&ws.get_ref().target, !server).unwrap();
                    assert_eq!(decoded.2, data);
                    bad_gateway += 1;
                    different = true;
                } else if status != data {
                    assert_eq!(ws.read().unwrap_err().kind(), ErrorKind::InvalidData);
                    assert!(ws.get_ref().target.is_empty());
                    strict += 1;
                    different = true;
                } else {
                    assert_eq!(ws.read().unwrap(), Message::Close(data.to_vec()));
                }
            }
            6 | 7 => assert_eq!(ws.read().unwrap_err().kind(), ErrorKind::InvalidData),
            8 => {
                assert!(matches!(ws.send(&Message::Text("stalled".into())), Err(SendError::Queued(e)) if e.kind()==ErrorKind::WouldBlock));
                assert_eq!(ws.read().unwrap(), Message::Ping(b"duplex".to_vec()));
                assert_eq!(ws.read().unwrap(), Message::Binary(data.to_vec()));
            }
            _ => unreachable!(),
        }
        let expected = blob(&mut buf);
        if different {
            assert!(!expected.is_empty());
        } else {
            if scenario != 6 && scenario != 7 { ws.flush().unwrap(); }
            assert_eq!(ws.get_ref().target, expected, "scenario {scenario} case {count}");
        }
        assert!(ws.get_ref().stall.is_none());
        count += 1;
    }
    assert_eq!(count, 444);
    assert_eq!((strict, bad_gateway), (54, 6));
    println!("{count} duplex cases including {strict} strict invalid codes and {bad_gateway} code 1014 differences");
    count
}

pub fn regressions() {
    // With the entire stream already buffered, a second chance to emit
    // the Pong must come between fragments, even without another read.
    for via_key in [false, true] {
        let mut socket = wire(b"\x89\x01p\x01\x01a\x00\x01b\x80\x01c", 32);
        if !via_key { socket.stall = Some(2); }
        let mut attempts = 0;
        let mut ws = WebSocket::from_raw_socket(socket, false, move || {
            attempts += 1;
            if via_key && attempts == 1 { return Err(ErrorKind::WouldBlock.into()); }
            assert_eq!(attempts, if via_key { 2 } else { 1 });
            Ok([1,2,3,4])
        });
        assert_eq!(ws.read().unwrap(), Message::Ping(vec![112]));
        assert_eq!(ws.read().unwrap(), Message::Text("abc".into()));
        assert_eq!(ws.get_ref().target, &[138,129,1,2,3,4,113]);
        assert_eq!(ws.get_ref().flushes, 1);
    }
    let mut socket = wire(b"\x88\0", 2);
    socket.require_reply = true;
    let mut first = true;
    let mut closing = WebSocket::from_raw_socket(socket, false, move || {
        if first {
            first = false;
            return Err(ErrorKind::WouldBlock.into());
        }
        Ok([1,2,3,4])
    });
    assert_eq!(closing.read().unwrap(), Message::Close(vec![]));
    assert_eq!(closing.read().unwrap_err().kind(), ErrorKind::WouldBlock);
    assert!(!closing.closed());
    assert_eq!(closing.read().unwrap_err().kind(), ErrorKind::NotConnected);
    assert!(closing.closed());
    assert_eq!(closing.get_ref().target, &[136,128,1,2,3,4]);
    for reset in [0,1,2,3] {
        let incoming: &[u8] = if reset == 0 { b"" } else { b"\x88\0" };
        let mut socket = wire(incoming, 2);
        socket.reset = if reset == 0 { 1 } else { reset };
        let mut ws = WebSocket::from_raw_socket(socket, false, key);
        if reset != 0 { assert_eq!(ws.read().unwrap(), Message::Close(vec![])); }
        assert_eq!(ws.read().unwrap_err().kind(), ErrorKind::ConnectionReset);
        assert!(!ws.closed());
        assert_eq!(ws.read().unwrap_err().kind(), ErrorKind::BrokenPipe);
        assert_eq!(ws.flush().unwrap_err().kind(), ErrorKind::BrokenPipe);
    }
    // After another call blocks on a fresh mask, neither the accepted
    // message nor the automatic response is duplicated or discarded.
    for op in [8u8, 9] {
        let mut attempts = 0;
        let incoming = [128 + op, 0];
        let mut ws = WebSocket::from_raw_socket(wire(&incoming, 1), false, move || {
            attempts += 1;
            if attempts == 1 { return Err(ErrorKind::WouldBlock.into()); }
            if attempts == 2 { return Err(ErrorKind::Interrupted.into()); }
            assert_eq!(attempts, 3);
            Ok([1,2,3,4])
        });
        assert_eq!(ws.read().unwrap().parts().0, op);
        assert!(ws.get_ref().target.is_empty());
        assert_eq!(ws.flush().unwrap_err().kind(), ErrorKind::WouldBlock);
        assert!(ws.get_ref().target.is_empty());
        ws.flush().unwrap();
        ws.flush().unwrap();
        let reply = if op == 8 { 136 } else { 138 };
        assert_eq!(ws.get_ref().target, &[reply, 128, 1, 2, 3, 4]);
        assert_eq!(ws.get_ref().flushes, 1);
        if op == 8 {
            assert!(ws.exchanged() && !ws.closed());
            assert_eq!(ws.read().unwrap_err().kind(), ErrorKind::NotConnected);
            assert!(ws.closed());
        } else {
            assert_eq!(ws.read().unwrap_err().kind(), ErrorKind::UnexpectedEof);
        }
    }
    let mut tries = 0;
    let mut ws = WebSocket::from_raw_socket(wire(b"\x89\x01p\x81\x01x", 20), false, move || {
        tries += 1;
        if tries == 1 { return Err(ErrorKind::WouldBlock.into()); }
        Ok([1,2,3,4])
    });
    assert_eq!(ws.read().unwrap(), Message::Ping(vec![112]));
    assert_eq!(ws.read().unwrap(), Message::Text("x".into()));
    assert!(ws.get_ref().target.is_empty());
    ws.flush().unwrap();
    assert_eq!(ws.get_ref().target, &[138,129,1,2,3,4,113]);

    // A local Close has reserved space even with a full data queue.
    let mut socket = wire(b"\x88\x80\0\0\0\0", 2);
    socket.stall = Some(2);
    socket.stall_flush = true;
    let mut ws = WebSocket::with_write_limit(socket, true, key, 3);
    assert_eq!(ws.write(&Message::Binary(vec![42,42])).unwrap_err().kind(), ErrorKind::InvalidInput);
    ws.write(&Message::Binary(vec![42])).unwrap();
    assert_eq!(ws.write(&Message::Text(String::new())).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert!(matches!(ws.try_close(&[]), Err(SendError::Queued(e)) if e.kind()==ErrorKind::WouldBlock));
    assert_eq!(ws.read().unwrap(), Message::Close(vec![]));
    assert!(!ws.closed());
    ws.flush().unwrap();
    assert!(ws.closed());
    ws.flush().unwrap();
    assert!(ws.closed());
    assert_eq!(ws.get_ref().flushes, 2);
    assert_eq!(ws.get_ref().target, &[130,1,42,136,0]);

    let mut blocked = WebSocket::from_raw_socket(wire(&[], 1), false, || Err(ErrorKind::WouldBlock.into()));
    assert!(matches!(blocked.try_close(&[]), Err(SendError::Rejected(e)) if e.kind()==ErrorKind::WouldBlock));
    assert!(!blocked.exchanged());
    let mut late = WebSocket::from_raw_socket(wire(b"\x88\0\x81\x01x", 5), false, key);
    assert_eq!(late.read().unwrap(), Message::Close(vec![]));
    assert_eq!(late.read().unwrap_err().kind(), ErrorKind::InvalidData);
    assert!(!late.closed());
    let mut eof = WebSocket::from_raw_socket(wire(b"\x81\x02x", 3), false, key);
    assert_eq!(eof.read().unwrap_err().kind(), ErrorKind::UnexpectedEof);
    let mut socket = wire(b"\x81\x01x", 1);
    socket.interrupted = [true;3];
    let mut ws = WebSocket::from_raw_socket(socket, false, key);
    assert_eq!(ws.read().unwrap(), Message::Text("x".into()));
    ws.send(&Message::Binary(vec![7])).unwrap();
    assert_eq!(ws.get_ref().flushes, 2);
    let mut socket = wire(&[], 1);
    socket.zero = true;
    let mut ws = WebSocket::from_raw_socket(socket, true, key);
    assert!(matches!(ws.send(&Message::Binary(vec![1])), Err(SendError::Queued(e)) if e.kind()==ErrorKind::WriteZero));

    // A prefix split at a scalar boundary, a valid unfinished scalar, an
    // impossible one and a truncated FIN have distinct scanner outcomes.
    let mut ctx = tungstenite::WebSocketContext::new(false);
    assert_eq!(ctx.accept(1, false, &[240, 144]), Ok(None));
    assert_eq!(ctx.accept(9, true, b"p"), Ok(Some((9, vec![112]))));
    assert_eq!(ctx.accept(0, false, &[255]), Err(tungstenite::Error::Utf8));
    assert_eq!(ctx.buffered(), 2);
    assert_eq!(ctx.accept(0, true, &[128]), Err(tungstenite::Error::Utf8));
    assert_eq!(ctx.accept(0, true, &[128,128]), Ok(Some((1, vec![240,144,128,128]))));
}
