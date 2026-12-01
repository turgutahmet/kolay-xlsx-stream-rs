# Security Policy

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x (including pre-releases) | :white_check_mark: |

While the crates are at `0.x`, only the latest release gets fixes.

## Reporting a vulnerability

**Do not open a public issue.** Report it privately through GitHub's
[private vulnerability reporting](https://github.com/turgutahmet/kolay-xlsx-stream-rs/security/advisories/new)
on the repository's **Security** tab.

Please include:

- a description of the issue and its impact
- steps to reproduce it, or a proof of concept (for example a crafted `.xlsx` or sidecar)
- the affected crate(s) and version(s)

You can expect an acknowledgement within 72 hours and an initial assessment
within 7 days. If the issue is confirmed, we will agree on a coordinated
disclosure timeline with you.

## Scope

In scope:

- The XML and ZIP construction in the writer, for example escaping of
  user-supplied text and sheet names.
- The KXSI decoder and `archive` module. Both treat their input as untrusted:
  they guard allocations, check bounds on every read, require monotonic sync
  points, and cross-check offsets against the live central directory
  (SPEC.md §6–§7).
- The Laravel integration layer.

Out of scope:

- Vulnerabilities in dependencies (`flate2`, zlib, `laravel-rust`, the AWS
  SDK). Please report those upstream.
- Exhausting resources with legitimately huge exports. The writer is built
  for millions of rows. If memory grows unexpectedly, that is a bug: please
  open a normal issue.
- `payload_crc32` is a corruption check, not a signature (SPEC.md §7). Being
  able to forge it is expected.
