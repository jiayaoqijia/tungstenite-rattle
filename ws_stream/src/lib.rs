// SPDX-License-Identifier: GPL-3.0-only
//! Tested Rust byte-stream adapter. The codec, message state and buffers
//! are Rattle libraries. The I/O loop and provider calls have no proof.
use std::io::{self, ErrorKind, Read, Write};
use tungstenite::WebSocketContext;
use ws_buffer::Buffer;
use ws_control::{Reply, Terminal};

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
    write_limit: usize,
    reply: Reply,
    terminal: Terminal,
    eof: bool,
    control_dirty: bool,
    failed: bool,
    flushed: bool,
}

fn protocol() -> io::Error { ErrorKind::InvalidData.into() }

impl<S: Read + Write, F: FnMut() -> io::Result<[u8; 4]>> WebSocket<S, F> {
    /// The input stream has already completed its opening handshake.
    /// A client must obtain a fresh unpredictable key on every call.
    pub fn from_raw_socket(socket: S, server: bool, fresh: F) -> Self {
        Self::with_write_limit(socket, server, fresh, FRAME)
    }

    /// The data limit is in encoded bytes. Reserve one extra control frame.
    pub fn with_write_limit(socket: S, server: bool, fresh: F, limit: usize) -> Self {
        Self {
            socket, server, fresh, context: WebSocketContext::new(server),
            input: Buffer::new(FRAME), output: Buffer::new(limit.min(FRAME) + REPLY),
            write_limit: limit.min(FRAME), reply: Reply::new(), terminal: Terminal::new(), eof: false,
            control_dirty: false, failed: false, flushed: true,
        }
    }

    /// Keep bytes read beyond the HTTP header in front of all later input.
    pub fn from_partially_read(socket: S, server: bool, fresh: F, tail: &[u8]) -> io::Result<Self> {
        let mut ws = Self::from_raw_socket(socket, server, fresh);
        if !ws.input.push(tail) { return Err(ErrorKind::InvalidInput.into()); }
        Ok(ws)
    }

    pub fn get_ref(&self) -> &S { &self.socket }
    pub fn closed(&self) -> bool { self.terminal.closed() }
    pub fn exchanged(&self) -> bool { self.context.closed() }

    fn finish(&mut self) {
        self.terminal.advance(self.server, self.context.closed(), self.flushed, self.eof);
    }

    fn enqueue(&mut self, op: u8, xs: &[u8], priority: bool) -> io::Result<()> {
        if self.failed { return Err(ErrorKind::BrokenPipe.into()); }
        if xs.len() > 16 * 1024 * 1024 || (op >= 8 && xs.len() > 125) {
            return Err(ErrorKind::InvalidInput.into());
        }
        let base = if xs.len() < 126 { 2 } else if xs.len() < 65536 { 4 } else { 10 };
        let size = base + xs.len() + if self.server { 0 } else { 4 };
        // A frame wider than the queue can never progress by retrying.
        if !priority && size > self.write_limit { return Err(ErrorKind::InvalidInput.into()); }
        if !ws_control::fits(self.output.available(), size, priority) {
            return Err(ErrorKind::WouldBlock.into());
        }
        let k = if self.server { None } else {
            loop {
                match (self.fresh)() {
                    Ok(k) => break Some(k),
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e),
                }
            }
        };
        let key = k.as_ref().map(|a| &a[..]).unwrap_or_default();
        let bytes = self.context.write(op, xs, key).ok_or(ErrorKind::InvalidInput)?;
        self.flushed = false;
        if !self.output.push(&bytes) {
            self.failed = true;
            return Err(protocol());
        }
        Ok(())
    }

    /// This operation only queues. A failure never means the message was queued.
    /// A manual Pong supersedes a response that has not yet been serialized.
    pub fn write(&mut self, msg: &Message) -> io::Result<()> {
        if !self.context.can_write() { return Err(ErrorKind::NotConnected.into()); }
        let (op, bytes) = msg.parts();
        self.enqueue(op, bytes, op == 8)?;
        if op == 8 || op == 10 { self.reply.transferred(); }
        Ok(())
    }

    /// Retry a rejected message after making space. Resume a queued message with flush.
    pub fn send(&mut self, msg: &Message) -> Result<(), SendError> {
        self.write(msg).map_err(SendError::Rejected)?;
        self.flush().map_err(SendError::Queued)
    }

    /// After Queued, retry only the flush. A rejected Close can be submitted again.
    pub fn try_close(&mut self, payload: &[u8]) -> Result<(), SendError> {
        if self.context.can_write() {
            self.enqueue(8, payload, true).map_err(SendError::Rejected)?;
            self.reply.transferred();
        }
        self.flush().map_err(SendError::Queued)
    }

    /// Safe to repeat. Use try_close to distinguish the two kinds of backpressure.
    pub fn close(&mut self, payload: &[u8]) -> io::Result<()> {
        self.try_close(payload).map_err(|e| match e {
            SendError::Rejected(e) | SendError::Queued(e) => e,
        })
    }

    fn drain(&mut self) -> io::Result<()> {
        while !self.output.pending().is_empty() {
            match self.socket.write(self.output.pending()) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => if !self.output.consume(n) { return Err(protocol()); },
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::ConnectionReset => {
                    self.failed = true;
                    return Err(e);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        if self.closed() { return Ok(()); }
        if self.failed { return Err(ErrorKind::BrokenPipe.into()); }
        let (op, data) = self.reply.pending();
        if op != 0 {
            let payload = data.to_vec();
            if self.output.available() < REPLY { self.drain()?; }
            // Keep the response until both masking and queuing succeed.
            self.enqueue(op, &payload, true)?;
            self.reply.transferred();
            self.control_dirty = true;
        }
        self.drain()?;
        if !self.flushed {
            loop {
                match self.socket.flush() {
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == ErrorKind::ConnectionReset => {
                        self.failed = true;
                        return Err(e);
                    }
                    result => { result?; break; }
                }
            }
            self.flushed = true;
            self.control_dirty = false;
        }
        self.finish();
        Ok(())
    }

    fn service_control(&mut self) -> io::Result<()> {
        // Retry between fragments as well as public calls. A blocked Pong
        // still permits inbound progress. Once Close arrives we must send
        // its reply before attempting a potentially blocking EOF read.
        if self.reply.pending().0 != 0 || self.control_dirty || !self.context.can_write() {
            if let Err(e) = self.flush() {
                if e.kind() != ErrorKind::WouldBlock || !self.context.can_read() {
                    return Err(e);
                }
            }
        }
        if self.closed() { return Err(ErrorKind::NotConnected.into()); }
        if self.eof || (self.server && !self.context.can_read()) {
            return Err(ErrorKind::WouldBlock.into());
        }
        Ok(())
    }

    pub fn read(&mut self) -> io::Result<Message> {
        if self.failed { return Err(ErrorKind::BrokenPipe.into()); }
        if self.closed() { return Err(ErrorKind::NotConnected.into()); }
        self.service_control()?;
        loop {
            match ws_frame::decode(self.input.pending(), self.server) {
                Ok((op, fin, data, consumed)) => {
                    if !self.input.consume(consumed) { return Err(protocol()); }
                    let (tag, body) = match self.context.accept(op, fin, &data) {
                        Ok(Some(item)) => item,
                        Ok(None) => {
                            self.service_control()?;
                            continue;
                        }
                        Err(_) => { self.failed = true; return Err(protocol()); }
                    };
                    if tag == 9 && self.context.can_write() {
                        if !self.reply.offer(10, &body) { return Err(protocol()); }
                    } else if tag == 8 && !self.context.closed() {
                        if !self.reply.offer(8, &body) { return Err(protocol()); }
                    }
                    self.finish();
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
                        Ok(0) if !self.context.can_read() && self.input.pending().is_empty() => {
                            self.eof = true;
                            self.finish();
                            if self.closed() { return Err(ErrorKind::NotConnected.into()); }
                            return Err(ErrorKind::WouldBlock.into());
                        }
                        Ok(0) => { self.failed = true; return Err(ErrorKind::UnexpectedEof.into()); }
                        Ok(n) => if !self.input.push(&chunk[..n]) { return Err(protocol()); },
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == ErrorKind::ConnectionReset => {
                            self.failed = true;
                            return Err(e);
                        }
                        Err(e) => return Err(e),
                    }
                }
                Err(_) => { self.failed = true; return Err(protocol()); }
            }
        }
    }
}
