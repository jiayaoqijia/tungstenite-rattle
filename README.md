<img src="docs/logo.svg" width="84" height="84" alt="Two WebSocket directions and a check">

# tungstenite-rattle

**Research preview.** This port opens a WebSocket as a client or server over a connected
blocking HTTP/1.1 stream, then reads and writes messages with partial I/O support. It has no TLS or
extensions. It limits frames and messages to 16 MiB. The opening handshake and I/O adapters have
tests but no end-to-end proof. The port is unaudited and unsuitable for production.

The [tungstenite 0.30.0](https://docs.rs/tungstenite/0.30.0/tungstenite/) comparison uses both in-memory
byte streams and loopback TCP. The interface here is specific to this port.

## Quickstart

On x86-64 Linux, place [Rattle at 3237c1496](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56)
in the adjacent directory named `rattle`. Use Bazel 9.4.0 and a recent Rust toolchain. From this directory, run

```bash
bazel build //...
./tests/run.sh
```

The script builds the pinned Rust reference, checks the two generated files against fixed digests,
builds all Rattle targets and runs the comparisons. It needs GNU timeout, access to loopback TCP and
the Linux random device. Cargo may download the locked dependencies on its first run.

## Open a connection

Use [ws_handshake](ws_handshake/src/lib.rs) with [ws_stream](ws_stream/src/lib.rs). See
[the Linux peer](tests/loopback/src/main.rs) for runnable client and server examples.
The caller opens the stream, enforces timeouts and supplies a trusted provider for the
Sec-WebSocket-Accept value. The handshake owns its stream and drops it on failure.

| Entry point | Caller responsibilities |
|---|---|
| `ws_handshake::client(socket, authority, path, protocol, nonce, digest, fresh)` | Supply an ASCII hostname with optional port, an origin-form target, a canonical Base64 nonce from 16 fresh random bytes and fresh four-byte masks. |
| `ws_handshake::accept(socket, protocol, digest, authorize)` | Check the authority, target, origin and other header policy in the authorization callback. An explicit protocol must be among the client's offers. |
| `WebSocket::from_raw_socket(socket, server, fresh)` | Supply a stream whose opening handshake has already succeeded. Use `from_partially_read` to retain buffered bytes following the HTTP header. |

A nonempty client protocol names the one protocol it requires. Use an empty byte slice to omit it.
The server may select one offered token or decline all offers. Header size is bounded to 8,192 bytes
including the final CRLF pair. At most 32 fields are allowed. Upgrade, Connection, Host, Version,
Key, Accept and Protocol have role-specific cardinality checks. Transfer-Encoding, Content-Length and
extension offers are rejected. The client preserves bytes read past the 101 response.
The server rejects bytes it has already read beyond a request before sending the 101. A read that
ends exactly at the request boundary cannot tell when the peer sent later bytes.
This narrow HTTP profile omits IPv6 literals, request bodies and general HTTP response handling.
Use blocking I/O for the upgrade. Afterward, the message adapter handles WouldBlock.


## Formal verification

| Component | What is proved about the Rattle code |
|---|---|
| [ws_upgrade](ws_upgrade/specs/Lib.antt) | Exact CRLF delimiter scan and consumed-byte bounds, token alphabet, canonical key shape and field cardinality on classified header tags. |
| [ws_mask](ws_mask/specs/Lib.antt) | Cyclic XOR with a four-byte key. Applying the same mask twice recovers the original bytes. |
| [ws_frame](ws_frame/specs/Lib.antt) | Exact decode and encode results under the framing profile. Success consumes at least two bytes and stays inside the input. |
| [ws_text](ws_text/specs/Lib.antt) | Agreement with a finite UTF-8 scanner, including second-byte restrictions. Close payloads follow the stated status-code policy. |
| [ws_buffer](ws_buffer/specs/Lib.antt) | Exact pending suffix, capacity and effects of appending and consuming bytes. Refused operations leave state unchanged. |
| [ws_control](ws_control/specs/Lib.antt) | A pending Close survives later replies. A pending Pong is replaceable. Ordinary writes reserve 131 bytes. Terminal closure is irreversible and a client must see EOF. |
| [tungstenite](tungstenite/specs/Lib.antt) | Exact fragment assembly and message transitions. Ping and Pong preserve fragments. Rejected transitions are atomic. Writes cease after sending Close. |

See [proof boundaries](SOUNDNESS.md) for assumptions. The model follows [RFC 6455](https://www.rfc-editor.org/rfc/rfc6455)
without extensions. Both a frame and a reassembled data message have a 16 MiB ceiling. Nonminimal lengths,
reserved bits and unexpected masking are rejected. A client must mask each outgoing frame using a fresh,
unpredictable key. A server must send unmasked frames.

## Message flow

```mermaid
flowchart LR
    R[Byte stream] --> I[Input buffer]
    I --> D[Decode one frame]
    D --> C[WebSocketContext]
    C --> M[Complete message]
    C --> F[Waiting for continuation]
    F --> D
    M --> A[Application or control reply]
    A --> E[Encode frame]
    E --> O[Output buffer]
    O --> W[Partial writes]
```

Use `ws_frame::decode(input, server)` to obtain the opcode, FIN flag, unmasked payload and consumed length.
On `NeedMore`, retain the prefix and read again. Pass successful frames to `WebSocketContext::accept`.
A nonfinal data fragment yields `Ok(None)`. Complete text, binary, close, ping and pong messages use
opcodes 1, 2, 8, 9 and 10. A close payload includes the status code when present. The context checks UTF-8
as fragments arrive. An unfinished scalar can span frames. An impossible prefix fails before the next
control message, and FIN requires a complete scalar.

The optional `with_write_limit` constructor takes a limit on encoded application bytes, capped at
16 MiB plus the maximum frame header. A permanently oversized frame returns InvalidInput.
Ordinary writes reserve space for an additional masked Close.

The adapter's `write` queues a complete message and `flush` drains it. A stalled flush retains the unsent suffix.
`send` combines them. On WouldBlock, `SendError::Rejected` means the message was never queued.
Retry it after making space or restoring the mask provider. For `SendError::Queued`, resume with `flush`
to avoid duplication. A received Ping or Close queues an automatic reply when permitted. Call `flush`
after receiving Close. The adapter keeps one unsent response until serialization succeeds. A blocked
writer or key provider can still leave incoming messages readable. The adapter retries a blocked
Pong between fragments. A blocked Close reply returns WouldBlock before any further transport read. A manual Pong replaces a pending
automatic Pong. A Close supersedes a pending Pong. Serialized bytes retain their order.

Use `try_close` for explicit rejection versus queued progress. `close` may be repeated safely with
the same payload. `exchanged` reports the two protocol flags. `closed` additionally requires a successful
underlying flush. Clients must continue reading until EOF, with late frames rejected. After clean closure
`read` returns NotConnected. Servers can drop the stream after completing their reply.
The caller owns stream shutdown and must stop processing on protocol errors. A ConnectionReset
aborts the adapter, even after a peer Close. The first operation reports the reset and later reads or
flushes report BrokenPipe. Upstream may treat a reset after Close as a clean end. This client requires EOF.

## Tested behavior

The pinned oracle produced 2,562 streams and 4,586 message reads, including 260 expected protocol or UTF-8
errors. The harness also compared 196,608 short byte strings with Rust's UTF-8 validator. These checks count
reads and input strings, not distinct protocol states. Extra assertions cover the RFC Hello example, truncated
frames, invalid lengths, short writes, interrupted I/O, key-source recovery, a stalled flush and buffer limits.

The [duplex oracle](tests/oracle/src/duplex.rs) runs another 444 cases with writes of at most two bytes,
three input chunk sizes, both roles, and send and reply ordering. For client output it replaces the
random masks with per-frame test keys and adjusts the payload accordingly. The comparison includes
54 invalid-code cases where this profile refuses the Close while upstream substitutes 1002, and six
cases where this profile accepts 1014 while upstream substitutes 1002. These intentional differences
are asserted separately. The message ceiling is 16 MiB versus the upstream default of 64 MiB.
This adapter’s `write` only buffers. Use `send` or `flush` for immediate progress. Automatic replies
are serialized at flush or on the next read. This adapter reserves a slot for a pending reply and
prioritizes a local Close over any as-yet unserialized Pong.

The [opening tests](tests/upgrade_test/src/main.rs) exercise both HTTP directions at varied chunk sizes,
all proper truncations of the example headers, bad keys, duplicate fields, unsupported selections,
the header limits, prohibited early request bytes and bytes read past a successful response. The [loopback fixture](tests/oracle/src/bin/interop.rs)
runs four exchanges with a real upstream peer. Each sends a Unicode scalar split across frames with an
interleaved Ping, verifies automatic Pong, text and binary content, and closes in both directions.
Both roles run with and without subprotocol selection. The peer initiating Close varies across runs.

## Mutation checks

Eight independent changes to implementation values left open proof goals. They reversed Close
priority, reduced the reply reserve, required both server role and EOF, advanced the delimiter on
the wrong state, checked the wrong Base64 symbol, accepted duplicate Protocol headers, treated
a legal unfinished scalar as a UTF-8 error and forgot prior state on the final text fragment.
All original contracts were retained. The restored build succeeded.

## Missing coverage

There is no built-in TLS, resumable opening handshake, extension negotiation, configurable message
limit or complete upstream error mapping. Application writes send complete messages. The lower-level
frame API can encode fragments. The fixed fixture keys are unsuitable for real clients. No proof establishes full RFC equivalence or the correctness of the external providers.
No performance figures are available.

[Security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [Skill](skills/tungstenite-rattle/SKILL.md) ·
[Third-party notices](THIRD_PARTY.md) · [GPL-3.0-only](LICENSE)
