# Third-party notices

The independent protocol implementation follows [RFC 6455](https://www.rfc-editor.org/rfc/rfc6455) and
[RFC 3629](https://www.rfc-editor.org/rfc/rfc3629). The Hello fixture is the example from RFC 6455 §5.7.

[The tungstenite crate](https://crates.io/crates/tungstenite/0.30.0) supplies the comparison oracle.
It is dual licensed under MIT or Apache-2.0. Cargo downloads version 0.30.0 with default features disabled.
The archive digest is `e48ac77174b19c110a50ab2128b24215ac9cb40e0e12e093fb602d175c569d22`.
[The lockfile](tests/oracle/Cargo.lock) records dependency versions and checksums.
No upstream implementation or generated comparison file is bundled.

[Rattle](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56) is an external
build and proof dependency. The compiler source is not bundled.
