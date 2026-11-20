# TrovePS docs

[PLAN.md](../PLAN.md) holds the goal, the rules and the order of the work. Start there, then read status.md.

## Living docs

Kept current as the work lands.

- [status.md](status.md): what is built, what tested it, and what the real client has shown.
- [flows.md](flows.md): the login and the game messages as troved and trove-client speak them, step by step.
- [backlog.md](backlog.md): everything that waits, on the owner, on evidence or on other work, with its reason.
- [abilities-plan.md](abilities-plan.md): the class abilities engine and how each class was built on it.
- [gear-plan.md](gear-plan.md): inventory, gear, styles, gems, collections, chests and loot.
- [worldgen.md](worldgen.md): world generation behind the hub's plaza.
- [worlds-plan.md](worlds-plan.md): adventure worlds, world changes, the atlas, dungeons and bosses.
- [parity.md](parity.md): troved against the official server, area by area.
- [admin-gui.md](admin-gui.md): the local admin web page and what it can do.
- [showcase.md](showcase.md): the showcase plan, the owner's decisions behind it and its shot list.
- [runbooks/](runbooks/): step-by-step procedures: the [S1 official capture](runbooks/S1-official-capture.md), the
  [real client against troved](runbooks/S4-real-client.md) and the [load benchmark](runbooks/benchmark.md).
- [research/](research/): the evidence behind the code. Spike results, capture and wire decodes, exe reads per
  feature, the ability census, and the [protocol map](research/protocol-map/README.md) read from the client's code.

Claims in these files are marked FACT (read in the exe or verified on this machine), OBSERVED (seen in a capture),
INFERRED or UNKNOWN.

## History

Kept as they were written. Code and other docs cite them by name and section, so they stay where they are.

The plan of 2026-10-18, written before any code (the brief is `git show 68052cb:PLAN.md`; §N refers to its sections):

- [00-overview.md](00-overview.md): the plan's summary and context (§0).
- [01-evidence.md](01-evidence.md): local facts and prior art (§1a, §1b).
- [02-feasibility-matrix.md](02-feasibility-matrix.md): what is feasible and how (§1c).
- [03-investigation-answers.md](03-investigation-answers.md): answers to the brief's nine questions (§2).
- [04-architecture-options.md](04-architecture-options.md): architectures A, B and C compared (§3).
- [05-recommended-architecture.md](05-recommended-architecture.md): the architecture chosen (§4).
- [06-protocol-versioning.md](06-protocol-versioning.md): how a client patch maps to a protocol profile (§5). Its
  migration steps still run after every patch.
- [07-test-client.md](07-test-client.md): the test client plan (§6).
- [08-spikes.md](08-spikes.md): the spike list and the go/no-go (§7).
- [09-milestones.md](09-milestones.md): milestones to the MVP and their exits (§8).
- [10-risk-register.md](10-risk-register.md): the risk register (§9).
- [11-constraints-and-decisions.md](11-constraints-and-decisions.md): the constraint check and the decisions taken
  (§10, §11).
- [12-research-sources.md](12-research-sources.md): the web research, with sources (§12).

Later:

- [refactor.md](refactor.md): the October 2026 refactor from replicated bytes to a built protocol, with its phases,
  findings and the owner's decisions. Complete.
- [handoff/reversing-engineer-protocol-map.md](handoff/reversing-engineer-protocol-map.md): the 2026-10-21 brief
  for mapping the client's protocol.

Never commit account identifiers, launcher logs, per-user `Trove.cfg`, captures, or anything cut from them.
