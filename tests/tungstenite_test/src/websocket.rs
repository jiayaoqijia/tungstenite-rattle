// SPDX-License-Identifier: GPL-3.0-only
//! Tested Rust byte-stream adapter. The codec, message state and buffers
//! are Rattle libraries. The I/O loop and provider calls have no proof.
use std::io::{self, ErrorKind, Read, Write};
use tungstenite::WebSocketContext;
use ws_buffer::Buffer;

const FRAME: usize = 16 * 1024 * 1024 + 14;
const REPLY: usize = 131;

#[derive(Debug, PartialEq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close(Vec<u8>),
}

impl Message {
    pub fn parts(&self) -> (u8, &[u8]) {
        match self {
            Self::Text(t) => (1, t.as_bytes()),
            Self::Binary(x) => (2, x),
            Self::Close(x) => (8, x),
            Self::Ping(x) => (9, x),
            Self::Pong(x) => (10, x),
        }
    }
}

#[derive(Debug)]
pub enum SendError {
    Rejected(io::Error),
    Queued(io::Error),
}

pub struct WebSocket<S, F> {
    socket: S,
    server: bool,
    fresh: F,
    context: WebSocketContext,
    input: Buffer,
    output: Buffer,
    failed: bool,
    flushed: bool,
}

fn protocol() -> io::Error { ErrorKind::InvalidData.into() }

impl<S: Read + Write, F: FnMut() -> io::Result<[u8; 4]>> WebSocket<S, F> {
    /// The input stream has already completed its opening handshake.
    /// A client must obtain a fresh unpredictable key on every call.
    pub fn from_raw_socket(socket: S, server: bool, fresh: F) -> Self {
        Self {
            socket, server, fresh, context: WebSocketContext::new(server),
            input: Buffer::new(FRAME), output: Buffer::new(FRAME + REPLY), failed: false, flushed: true,
        }
    }

    pub fn get_ref(&self) -> &S { &self.socket }
    pub fn closed(&self) -> bool { self.context.closed() && self.flushed && self.output.pending().is_empty() }

    fn enqueue(&mut self, op: u8, xs: &[u8], reply: bool) -> io::Result<()> {
        if self.failed { return Err(ErrorKind::BrokenPipe.into()); }
        if xs.len() > 16 * 1024 * 1024 { return Err(ErrorKind::InvalidInput.into()); }
        let base = if xs.len() < 126 { 2 } else if xs.len() < 65536 { 4 } else { 10 };
        let size = base + xs.len() + if self.server { 0 } else { 4 };
        let reserve = if reply { 0 } else { REPLY };
        if size + reserve > self.output.available() { return Err(ErrorKind::WouldBlock.into()); }
        let k = if self.server { None } else { Some((self.fresh)()?) };
        let key = k.as_ref().map(|a| &a[..]).unwrap_or_default();
        let bytes = self.context.write(op, xs, key).ok_or(ErrorKind::InvalidInput)?;
        self.flushed = false;
        if !self.output.push(&bytes) {
            self.failed = true;
            return Err(protocol());
        }
        Ok(())
    }

    pub fn write(&mut self, msg: &Message) -> io::Result<()> {
        let (op, bytes) = msg.parts();
        self.enqueue(op, bytes, false)
    }

    /// Retry a rejected message after making space. Resume a queued message with flush.
    pub fn send(&mut self, msg: &Message) -> Result<(), SendError> {
        self.write(msg).map_err(SendError::Rejected)?;
        self.flush().map_err(SendError::Queued)
    }

    pub fn close(&mut self, payload: &[u8]) -> io::Result<()> {
        if self.context.can_write() { self.enqueue(8, payload, false)?; }
        self.flush()
    }

    pub fn flush(&mut self) -> io::Result<()> {
        while !self.output.pending().is_empty() {
            match self.socket.write(self.output.pending()) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => if !self.output.consume(n) { return Err(protocol()); },
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        self.flushed = false;
        self.socket.flush()?;
        self.flushed = true;
        Ok(())
    }

    pub fn read(&mut self) -> io::Result<Message> {
        if self.failed { return Err(ErrorKind::BrokenPipe.into()); }
        self.flush()?;
        if !self.context.can_read() { return Err(ErrorKind::NotConnected.into()); }
        loop {
            match ws_frame::decode(self.input.pending(), self.server) {
                Ok((op, fin, data, consumed)) => {
                    if !self.input.consume(consumed) { return Err(protocol()); }
                    let item = match self.context.accept(op, fin, &data) {
                        Ok(Some(item)) => item,
                        Ok(None) => continue,
                        Err(_) => { self.failed = true; return Err(protocol()); }
                    };
                    let (tag, body) = item;
                    let reply = if tag == 9 && self.context.can_write() { Some(10) }
                        else if tag == 8 && !self.context.closed() { Some(8) }
                        else { None };
                    if let Some(code) = reply {
                        if let Err(e) = self.enqueue(code, &body, true) {
                            self.failed = true;
                            return Err(e);
                        }
                    }
                    return Ok(match tag {
                        1 => Message::Text(String::from_utf8(body).map_err(|_| protocol())?),
                        2 => Message::Binary(body),
                        8 => Message::Close(body),
                        9 => Message::Ping(body),
                        10 => Message::Pong(body),
                        _ => return Err(protocol()),
                    });
                }
                Err(ws_frame::Error::NeedMore) => {
                    let mut chunk = [0u8; 8192];
                    let size = chunk.len().min(self.input.available());
                    if size == 0 { self.failed = true; return Err(protocol()); }
                    match self.socket.read(&mut chunk[..size]) {
                        Ok(0) => { self.failed = true; return Err(ErrorKind::UnexpectedEof.into()); }
                        Ok(n) => if !self.input.push(&chunk[..n]) { return Err(protocol()); },
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e),
                    }
                }
                Err(_) => { self.failed = true; return Err(protocol()); }
            }
        }
    }
}
