# Security

This research preview has no security audit. Use synthetic traffic and disposable environments only.
Do not attach real credentials, HTTP authorization headers, cookies, private keys or packet captures to reports.
[Report vulnerabilities privately](https://github.com/jiayaoqijia/tungstenite-rattle/security/advisories/new).
Include a redacted minimal byte sequence, revision, observed result and expected result.

Fresh unpredictable challenges and masks, authorization, endpoint authentication, TLS policy, read deadlines,
rate limits and process resource budgets are host responsibilities. Fixed masks appear only in fixtures.
A WebSocket mask provides no confidentiality. Never use a deterministic test generator in a real client.

The adapter accumulates fragments up to a configured-in-code limit and may allocate temporary copies of
payloads. A peer can keep sending empty fragments or stop making progress. A cap on bytes does not bound CPU
time or the duration of a connection. Stop a session after a protocol failure. Retry partial writes with
flush instead of enqueuing a second copy.

[RUSTSEC-2023-0065](https://rustsec.org/advisories/RUSTSEC-2023-0065.html) concerns denial of service in
upstream tungstenite. The checked contracts make no claim to prevent that advisory or denial of service generally.

The opening API is blocking. Configure deadlines before passing in a socket. Check the requested
authority, target and Origin against an explicit policy. A Sec-WebSocket-Accept value is a protocol
check and does not authenticate either endpoint. The test peer is restricted to loopback and uses
a trusted parent process as its challenge provider. Do not expose the test driver as a service.
