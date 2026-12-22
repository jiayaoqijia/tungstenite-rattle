<img src="docs/logo.svg" width="84" height="84" alt="Two WebSocket directions and a check">

# tungstenite-rattle

**Private research checkpoint.** This implementation handles WebSocket frames and messages after the opening
handshake. It is unaudited and unsuitable for production. The HTTP upgrade, TLS and a secure client mask
provider still need integration.

The [tungstenite 0.30.0](https://docs.rs/tungstenite/0.30.0/tungstenite/) comparison uses client and server
byte streams in memory. The Rattle code handles the protocol. A [stream adapter](ws_stream/src/lib.rs)
drives partial reads and writes, queues replies and calls the provided mask source. It begins with an upgraded
stream, as upstream's `from_raw_socket` does.

## Quickstart

On x86-64 Linux, place [Rattle at 3237c1496](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56)
in the adjacent directory named `rattle`. Use Bazel 9.4.0 and a recent Rust toolchain. From this directory, run

```sh
./tests/run.sh
```

The script builds the pinned Rust reference, generates and checks the comparison file, builds all Rattle
targets and runs the comparison. Cargo may download the locked dependencies on its first run.

## Formal verification

| Component | What is proved about the Rattle code |
|---|---|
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

The adapter's `write` queues a complete message and `flush` drains it. A stalled flush retains the unsent suffix.
`send` combines them. On WouldBlock, `SendError::Rejected` means the message was never queued.
Retry it after making space or restoring the mask provider. For `SendError::Queued`, resume with `flush`
to avoid duplication. A received Ping or Close queues an automatic reply when permitted. Call `flush`
after receiving Close. The adapter keeps one unsent response until serialization succeeds. A blocked
writer or key provider can still leave incoming messages readable. A manual Pong replaces a pending
automatic Pong. A Close supersedes a pending Pong. Serialized bytes retain their order.

Use `try_close` for explicit rejection versus queued progress. `close` may be repeated safely with
the same payload. `exchanged` reports the two protocol flags. `closed` additionally requires a successful
underlying flush. Clients must continue reading until EOF, with late frames rejected. After clean closure
`read` returns NotConnected. Servers can drop the stream after completing their reply.
The caller owns stream shutdown and must stop processing on protocol errors.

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
Unlike upstream, `write` only buffers. Use `send` or `flush` for immediate progress. Automatic replies
are serialized at flush or on the next read. This adapter reserves a slot for a pending reply and
prioritizes a local Close over any as-yet unserialized Pong.

## Missing coverage

There is no HTTP opening handshake, live peer test, TLS transport, extension negotiation, configurable message
limit or complete upstream error mapping. The I/O adapter is tested without a functional proof. The fixed test keys are unsuitable
for real clients. No proof establishes full RFC equivalence or the correctness of the external providers.
No performance figures are available.

[Security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [Skill](skills/tungstenite-rattle/SKILL.md) ·
[Third-party notices](THIRD_PARTY.md) · [GPL-3.0-only](LICENSE)
