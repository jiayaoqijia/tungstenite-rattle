// SPDX-License-Identifier: GPL-3.0-only
//! Observe upstream writes and read progress with both directions active.
use super::*;
use std::io::ErrorKind;
use tungstenite::Error;

struct Link {
    input: Cursor<Vec<u8>>,
    output: Vec<u8>,
    chunk: usize,
    stall: Option<usize>,
}
impl Read for Link {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.chunk.min(b.len());
        self.input.read(&mut b[..n])
    }
}
impl Write for Link {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if Some(self.output.len()) == self.stall {
            self.stall = None;
            return Err(ErrorKind::WouldBlock.into());
        }
        let n = 2.min(b.len());
        self.output.extend_from_slice(&b[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

// Retain all header and payload bytes. Substitute deterministic test keys
// for upstream random keys before hashing the cross-implementation fixture.
fn normalized(raw: &[u8], server: bool) -> Vec<u8> {
    let mut out = raw.to_vec();
    let mut c = Cursor::new(raw);
    let mut f = 0u8;
    while c.position() < raw.len() as u64 {
        let (h, n) = FrameHeader::parse(&mut c).unwrap().unwrap();
        let start = c.position() as usize;
        let end = start + n as usize;
        assert!(end <= raw.len());
        assert_eq!(h.mask.is_none(), server);
        if let Some(k) = h.mask {
            f += 1;
            let stable = [0x37, 0xfa, 0x21, f];
            out[start - 4..start].copy_from_slice(&stable);
            for (i, b) in out[start..end].iter_mut().enumerate() {
                *b ^= k[i % 4] ^ stable[i % 4];
            }
        }
        c.set_position(end as u64);
    }
    out
}

fn exercise(out: &mut Vec<u8>, server: bool, scenario: u8, data: &[u8], chunk: usize) {
    let mut input = vec![];
    let mut frame = |op: u8, fin: bool, bytes: &[u8]| {
        let h = FrameHeader {
            opcode: op.into(), is_final: fin,
            mask: server.then_some([17, 28, 39, 40]),
            ..FrameHeader::default()
        };
        Frame::from_payload(h, bytes.to_vec().into()).format(&mut input).unwrap();
    };
    match scenario {
        0 => {}
        1..=3 => {
            frame(9, true, data);
            if scenario == 3 { frame(1, true, b"in"); }
        }
        4 => { frame(9, true, data); frame(9, true, b"second"); frame(8, true, &[3,232]); }
        5 => frame(8, true, data),
        6 => { frame(1, false, data); frame(8, true, &[]); }
        7 => { frame(1, false, &[0xf0]); frame(0, false, data); frame(9, true, b"p"); }
        8 => { frame(9, true, b"duplex"); frame(2, true, data); }
        _ => unreachable!(),
    }
    out.extend([scenario, server as u8, chunk as u8]);
    put(out, data);
    put(out, &input);
    let role = if server { Role::Server } else { Role::Client };
    let mut ws = WebSocket::from_raw_socket(Link {
        input: Cursor::new(input), output: vec![], chunk,
        stall: match scenario { 3 => Some(0), 8 => Some(2), _ => None },
    }, role, None);
    match scenario {
        0 => {
            ws.write(Message::Text("first".into())).unwrap();
            ws.send(Message::Binary(data.to_vec().into())).unwrap();
            ws.send(Message::Ping(b"p".to_vec().into())).unwrap();
            ws.send(Message::Pong(b"q".to_vec().into())).unwrap();
            ws.close(None).unwrap();
        }
        1..=4 => {
            assert_eq!(ws.read().unwrap(), Message::Ping(data.to_vec().into()));
            match scenario {
                1 => ws.write(Message::Pong(b"replace".to_vec().into())).unwrap(),
                2 => ws.write(Message::Binary(b"before".to_vec().into())).unwrap(),
                3 => assert_eq!(ws.read().unwrap(), Message::Text("in".into())),
                _ => {
                    assert_eq!(ws.read().unwrap(), Message::Ping(b"second".to_vec().into()));
                    assert!(matches!(ws.read(), Ok(Message::Close(Some(_)))));
                }
            }
        }
        5 => {
            let Message::Close(Some(actual)) = ws.read().unwrap() else { panic!() };
            let mut status = u16::from(actual.code).to_be_bytes().to_vec();
            status.extend_from_slice(actual.reason.as_bytes());
            put(out, &status);
        }
        6 | 7 => assert!(matches!(ws.read(), Err(Error::Utf8(_)))),
        8 => {
            assert!(matches!(ws.send(Message::Text("stalled".into())), Err(Error::Io(ref e)) if e.kind()==ErrorKind::WouldBlock));
            assert_eq!(ws.read().unwrap(), Message::Ping(b"duplex".to_vec().into()));
            assert_eq!(ws.read().unwrap(), Message::Binary(data.to_vec().into()));
        }
        _ => unreachable!(),
    }
    if let Err(e) = ws.flush() {
        assert!(server && (scenario==4 || scenario==5) && matches!(e, Error::ConnectionClosed));
    }
    assert!(ws.get_ref().stall.is_none());
    put(out, &normalized(&ws.get_ref().output, server));
}

pub fn generate(path: std::path::PathBuf) {
    let mut out = b"DUP1".to_vec();
    let mut count = 0;
    for server in [false, true] {
        for chunk in [1, 3, 29] {
            for n in [0, 1, 2, 7, 63, 124, 125, 126, 127, 512, 65535, 65536] {
                let data = (0..n).map(|i| (i * 131) as u8).collect::<Vec<_>>();
                exercise(&mut out, server, 0, &data, chunk);
                count += 1;
                if n < 126 {
                    for scenario in [1, 2, 3, 4, 8] {
                        exercise(&mut out, server, scenario, &data, chunk);
                        count += 1;
                    }
                }
            }
            for code in [0u16, 999, 1000, 1003, 1004, 1005, 1006, 1007, 1013, 1014, 1015, 1016, 2999, 3000, 4999, 5000] {
                exercise(&mut out, server, 5, &code.to_be_bytes(), chunk);
                count += 1;
            }
            for data in [&[0xff][..], &[0xc0], &[0xe0, 0x80], &[0xed, 0xa0], &[0xf4, 0x90]] {
                exercise(&mut out, server, 6, data, chunk);
                count += 1;
            }
            for b in [0, 127, 128, 143, 192, 255] {
                exercise(&mut out, server, 7, &[b], chunk);
                count += 1;
            }
        }
    }
    std::fs::write(path, out).unwrap();
    println!("{count} upstream duplex cases");
}
