# worldsim-server

A multiplayer simulation server in Rust, for people who make MMO-type games. Written from scratch.

1. Follow `docs/rules.md`. No exceptions. If a rule blocks you, stop and ask.
2. Read `docs/architecture.md` before you touch a design. Its five critical requirements settle any choice between two designs.
3. Not in poteto mode yet? Start it before anything else, whatever the task: `/pstack:poteto-mode`. It picks the playbook and runs it.

| Before you | Use |
|---|---|
| settle an interface or a message | `/pstack:architect` |
| change handovers, ghosts, snapshots, crash recovery or map switches | `zone-protocols` |
| rely on shared state, or on code that must hold for every input | `/pstack:create-formal-verification-skill` |
| open a PR | `/pstack:interrogate` |

Principles that settle an argument here: `pstack:principle-prove-it-works`, `pstack:principle-foundational-thinking`, `pstack:principle-boundary-discipline`, `pstack:principle-type-system-discipline`, `pstack:principle-separate-before-serializing-shared-state`, `pstack:principle-encode-lessons-in-structure`, `pstack:principle-laziness-protocol`.

Check everything: `mise run check`. Fix formatting: `mise run fix`.

Check the protocols: `proofs/check.sh`
