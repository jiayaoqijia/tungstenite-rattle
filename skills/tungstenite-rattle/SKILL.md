---
name: tungstenite-rattle
description: Work on the private Rattle WebSocket client and server, HTTP upgrade, message context, buffered stream and comparison harness.
license: GPL-3.0-only
---

# tungstenite-rattle

Use the local checkout. Read README.md, SOUNDNESS.md and SECURITY.md before changing the wire profile.
Use x86-64 Linux with the pinned Rattle checkout adjacent to the library. Run `./tests/run.sh`.
A successful Bazel build is the proof verdict. The final comparison count belongs to the Rust harness.

Keep one WebSocketContext per established connection. Pass the receiving role to ws_frame::decode.
Retain input on NeedMore and advance by exactly the successful prefix length. Feed accepted frames to
WebSocketContext::accept. Control messages can arrive inside a fragmented message. Terminate on errors.
A client needs fresh unpredictable masks on every outbound frame. Never use a fixture key for actual traffic.

Use ws_handshake::client or ws_handshake::accept on a connected blocking stream. Preserve the 8 KiB
and 32-field limits, caller authorization, external challenge provider and the client’s post-response tail. Reject bytes already read past a server request.
The reusable ws_stream adapter is tested. After Queued, retry flush. After Rejected, retry the message
only when the error is transient. Clients await EOF after both Close frames. Exercise the pinned live
peer in both roles. Do not claim full upstream compatibility, TLS support or a proof of the I/O loop.
