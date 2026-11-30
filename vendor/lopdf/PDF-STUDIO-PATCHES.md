# PDF Studio's lopdf patch

This directory contains the published `lopdf` 0.47.0 crate, under its original MIT
license. The upstream source and public metadata remain included.

The local patch replaces owned `Stream.content` vectors with `StreamData`, an
immutable shared byte slice with copy-on-write mutation. Document transactions
continue to clone the entire logical graph; unchanged image/font payloads share
their storage, and mutable access detaches only the affected stream. The explicit
`load_shared_with_options` entry point lets parsed streams retain validated
ranges of an owned source allocation. Encrypted loading also borrows its raw
object slices; decryption still creates independently owned plaintext. Existing
borrowed loading APIs remain.

`Stream::new` and `set_content` accept owned vectors and shared stream data. Code
assigning a `Vec<u8>` directly to the public `content` field uses `.into()`; code
requiring an independent vector uses `.to_vec()` or `.into_vec()`. Stream equality
short-circuits identical byte ranges before comparing content. This is required
for checkpoint comparison to remain independent of unchanged binary payload size.

The PDF and signing crates use explicit relative path dependencies, so Git/path
consumers resolve this source without depending on a workspace-only Cargo patch.
Their dependency intentionally has no crates.io fallback version: publishing
those crates requires first publishing the fork under an owned package name or
landing these APIs upstream. This prevents an accidentally published package
from silently resolving an incompatible unmodified registry release.
