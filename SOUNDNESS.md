# Proof boundaries

Each library with a `.rt` root targets x86-64 Linux with total checking enabled. A successful Bazel build checks
the implementations against the AnTT definitions in each library's specs directory. The proof assumes
the Rattle and AnTT toolchain, its standard library contracts and the target's verified arithmetic model.
Machine code generation, allocation failures and resource exhaustion remain outside this argument.

## Framing

The frame model distinguishes an incomplete input from a malformed or oversized header. Decoding returns the
consumed prefix length without discarding the rest. A missing server-side client mask, an unexpected
client-side server mask or a reserved opcode fails immediately. The masking theorem concerns the reversible
byte transformation only. It proves nothing about key generation, secrecy or unpredictability. Encoding and
decoding are each checked against their definitions. There is no general frame round-trip theorem yet.

## Messages and buffering

WebSocketContext tracks the role, fragmented opcode, accumulated bytes and two close flags. Control messages
may interrupt fragments. Only a close reply can be written after receiving Close. The host must arrange
automatic responses, stop after protocol errors and distinguish queued data from data delivered to the peer.
The UTF-8 scanner implements a state machine based on [RFC 3629 §4](https://www.rfc-editor.org/rfc/rfc3629#section-4).
The scanner state after any split equals that of the concatenated bytes. State 8 cannot recover. An invariant ties the saved state to the complete buffered prefix. Its equivalence to all Unicode scalar sequences has not been proved. The close-code profile accepts 1000
through 1003, 1007 through 1014 and 3000 through 4999, with an optional UTF-8 reason.

The buffer's model contains capacity, backing bytes and the consumed prefix length. The unconsumed suffix is
the externally visible content. A failed push or consume has no effect. Buffer space measures logical bytes.
Allocator overhead and retained capacity can exceed it. The Rust harness and pinned oracle are tested code.
They are outside the Rattle proof boundary.

The control model handles the reply slot, space policy and terminal transition independently.
The [stream adapter](ws_stream/src/lib.rs) uses the Rattle Rust dialect. Its coordination of
I/O, providers, message state and control state has no functional proof. The server trusts the
underlying writer to implement flush and the client trusts a zero-byte read to mean EOF.

## Opening handshake

[ws_upgrade](ws_upgrade/specs/Lib.antt) checks the CRLFCRLF scanner against an explicit state machine.
The returned consumed count fits the supplied slice. Until a complete delimiter is seen, the scan consumes
the whole slice. Token and challenge checks use byte predicates, including the unused low bits of the final
Base64 symbol. The field-count theorem assumes the adapter's classification of each header into tags 0–8.
Checking this classification against HTTP, selecting a subprotocol, verifying the provider output and
distinguishing a forbidden request tail from an allowed response tail remain integration tests.

[ws_handshake](ws_handshake/src/lib.rs) is a separate Rust dialect adapter. The caller supplies the nonce
and the function that derives an accept value. No proof covers digest correctness, authentication,
entropy, operating system I/O or real-time scheduling. A successful handshake establishes protocol
agreement under these assumptions. It provides no identity or confidentiality guarantee.
