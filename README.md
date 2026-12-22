<img src="docs/logo.svg" width="84" height="84" alt="Two WebSocket directions and a check">

# tungstenite-rattle

**Private research checkpoint.** This implementation handles WebSocket frames and messages after the opening
handshake. It is unaudited and unsuitable for production. The HTTP upgrade, TLS and a secure client mask
provider still need integration.

The [tungstenite 0.30.0](https://docs.rs/tungstenite/0.30.0/tungstenite/) comparison uses client and server
byte streams in memory. The Rattle code handles the protocol. A [Rust test adapter](tests/tungstenite_test/src/websocket.rs)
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
after joining text fragments, including sequences split across frames.

The adapter's `write` queues a complete message and `flush` drains it. A stalled flush retains the unsent suffix.
`send` combines them. On WouldBlock, `SendError::Rejected` means the message was never queued.
Retry it after making space or restoring the mask provider. For `SendError::Queued`, resume with `flush`
to avoid duplication. A received Ping or Close queues an automatic reply when permitted. Call `flush`
after receiving Close. The adapter reports closure only after the underlying stream flush succeeds.
The caller owns stream shutdown and must stop processing on protocol errors.

## Tested behavior

The pinned oracle produced 2,562 streams and 4,586 message reads, including 260 expected protocol or UTF-8
errors. The harness also compared 196,608 short byte strings with Rust's UTF-8 validator. These checks count
reads and input strings, not distinct protocol states. Extra assertions cover the RFC Hello example, truncated
frames, invalid lengths, short writes, a stalled flush, control replies and buffer limits.

## Missing coverage

There is no HTTP opening handshake, live peer test, TLS transport, extension negotiation, configurable message
limit or complete upstream error mapping. The I/O adapter is test code. The fixed test keys are unsuitable
for real clients. No proof establishes full RFC equivalence or the correctness of the external providers.
No performance figures are available.

[Security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [Skill](skills/tungstenite-rattle/SKILL.md) ·
[Third-party notices](THIRD_PARTY.md) · [GPL-3.0-only](LICENSE)
