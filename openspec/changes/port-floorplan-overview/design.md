## Context

The public Floorplan tool and the Floorplan question route share the Rust query service. The service passes an already opened project graph to Node on standard input.

## Decisions

Use the existing project-relative regular file open. Read at most 2 MiB plus one byte on the blocking worker for a plain overview. Accept the generated graph's string fields and ordered arrays, plus a single UTF-8 byte order mark. Keep the existing one-space JSON indentation and bound the output before returning it.

Reuse and rewind the open descriptor if decoding, shape checks or output limits prevent a native result. Preserve the existing query program for legacy arguments, inputs and commands. The native path has no process to keep alive after cancellation.

## Risks

The shared JavaScript command tolerates unusual values and has existing error messages for invalid graphs. Match the regular generated shape and let that program handle other cases.
