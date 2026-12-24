---
extends: feature, opening-a-pr
when: Any work that pushes to a pull request in this repository.
---

# Architecture check

- **After** "Open PRs ready, through the run's PR tool": spawn one fresh `pstack:poteto-agent` that did not write the change. Its task is to follow `.claude/skills/architecture-check/SKILL.md` on this PR. Do the same after each later push to the PR.
- **After** "Run **Opening a PR**": wait for the architecture check. Put each of its findings in your reply, or say that it found none. When a finding breaks a rule of `docs/rules.md`, stop and ask. Never edit a document only to make a finding go away.

Without a PR, run the check on the branch after the push, and put the findings in your reply only.
