The status route already opens each artifact beneath the normalized project
root. Consume a single leading UTF-8 marker from those same open descriptors
before passing the stream to the existing strict JSON parser. Preserve all
other bytes and do not read the file into a separate unbounded buffer. The
bundled Node reader in `scripts/lib/common.mjs` defines the expected behavior.
