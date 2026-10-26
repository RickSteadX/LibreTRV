# Trove private server: planning deliverables

Feasibility assessment and phased plan for a 2-player private Trove server used with an unmodified Steam/Glyph
client, DNS-only redirection, one-time profile import, and a patch-resilient design.
The plan was written before any code, as the answer to the brief of 2026-10-18 (`git show 68052cb:PLAN.md`). [PLAN.md](../PLAN.md) now holds the goal and the order of the remaining work; [status.md](status.md) says what has been built and verified.
Section numbers (§N) referenced inside the files map to the list below.

| File | Section | Deliverable in the 2026-10-18 brief |
|---|---|---|
| [00-overview.md](00-overview.md) | status, §0 context | — |
| [01-evidence.md](01-evidence.md) | §1a local facts, §1b prior art | evidence base |
| [02-feasibility-matrix.md](02-feasibility-matrix.md) | §1c | 1. feasibility matrix |
| [03-investigation-answers.md](03-investigation-answers.md) | §2.1–§2.9 | investigation items 1–9 |
| [04-architecture-options.md](04-architecture-options.md) | §3 | architecture comparison A/B/C |
| [05-recommended-architecture.md](05-recommended-architecture.md) | §4 | 2. recommended architecture |
| [06-protocol-versioning.md](06-protocol-versioning.md) | §5 | 3. protocol-versioning strategy |
| [07-test-client.md](07-test-client.md) | §6 | 4. test-client plan |
| [08-spikes.md](08-spikes.md) | §7 | 5. spike list |
| [09-milestones.md](09-milestones.md) | §8 | 6. milestones to MVP |
| [10-risk-register.md](10-risk-register.md) | §9 | 7. risk register |
| [11-constraints-and-decisions.md](11-constraints-and-decisions.md) | §10, §11 | constraint check, decisions taken |
| [12-research-sources.md](12-research-sources.md) | §12 | web research digest with sources |

Written after the plan: [status.md](status.md) (what is built, what is verified, next steps),
[flows.md](flows.md) (the login conversation as troved and trove-client implement it),
[parity.md](parity.md) (troved against the official server, feature by feature), [backlog.md](backlog.md) (features waiting to be built, and why), and
[showcase.md](showcase.md) (the plan for the showcase, with the shot list of its capture), and [worlds-plan.md](worlds-plan.md) (the plan for adventure worlds, world changes and the atlas, with the shot list of its capture). The research notes are in
[research/](research/), the S1 capture procedure is [runbooks/S1-official-capture.md](runbooks/S1-official-capture.md), and the S4 procedure (the real client against troved) is [runbooks/S4-real-client.md](runbooks/S4-real-client.md).

Reading order for a newcomer: PLAN.md for the rules and the plan, status.md for where things stand, then 00 → 02 → 05 → 08 → 10. Everything marked FACT
was verified on this machine; PRIOR ART is public work re-verified by the named spike; H# items are hypotheses tied to
spikes S#.

Never commit account identifiers, launcher logs, per-user `Trove.cfg`, captures, or anything cut from them.
