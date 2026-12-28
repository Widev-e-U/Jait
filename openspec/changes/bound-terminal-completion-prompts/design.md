## Design

Apply the existing terminal output formatter at the chat notification boundary. Keep output from both ends of a long result where possible, including the final status lines. Limit the displayed command separately. The active steering and idle continuation paths use the same formatter. The terminal execution and its receipt retain their existing data and ownership.
