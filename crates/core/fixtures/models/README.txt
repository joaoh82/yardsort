What each agent prints when asked for its models, recorded 2026-12-12, for crates/core/src/models.rs.

claude    --print --input-format stream-json --output-format stream-json --verbose ..., given an
          `initialize` control request. Cut to `models`: the rest is the account and the commands.
codex     debug models. Cut to the fields that say what to list; its prompts are dropped.
grok      models (signed out: that line is part of what it prints).
opencode  models --standalone.
omp       models --json, the first three.
pi        --list-models, the first five.
cursor    models. NOT a recorded run: it needs a signed-in account. Written from the code that
          prints it (src/commands/models.ts in the installed 2026.11.05-86047df), model names made up.
