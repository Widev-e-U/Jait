## Design

Use the existing bundled skill registry, worker selection function, and
persona fixture. Start with a persona that permits calendar and debugging.
Verify that email stays outside scope when pinned or matched by the message
and that an in-scope calendar match still works. Run the TypeScript worker
selector with the same fixture inputs in an offline sandbox.

Use separate threads in the isolated binary fixture and inspect requests
at its loopback model. Seed both bundled skills. Compare the same pins
for a restricted profile and an unrestricted control so missing files
cannot explain an absent instruction.
