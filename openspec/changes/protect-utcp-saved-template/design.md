## Decisions
Apply the existing plain_template validator to the matching saved row in snapshot. Reuse its method, field and URL rules before prompting and under the commit lock. Do not copy saved headers into prompts or inspect unrelated templates.
