# TrovePS docs

[PLAN.md](../PLAN.md) holds the goal, the rules and the order of the work. Start there, then read status.md.

## Living docs

Kept current as the work lands.

- [status.md](status.md): what is built, what tested it, and what the real client has shown.
- [flows.md](flows.md): the login and the game messages as troved and trove-client speak them, step by step.
- [backlog.md](backlog.md): everything that waits, on the owner, on evidence or on other work, with its reason.
- [decisions.md](decisions.md): the owner's decisions that still hold from the finished gear, worlds, showcase and
  refactor plans.
- [abilities-plan.md](abilities-plan.md): the class abilities engine and how each class was built on it.
- [worldgen.md](worldgen.md): world generation behind the hub's plaza.
- [parity.md](parity.md): troved against the official server, area by area.
- [admin-gui.md](admin-gui.md): the local admin web page and what it can do.
- [runbooks/](runbooks/): step-by-step procedures: the [S1 official capture](runbooks/S1-official-capture.md), the
  [real client against troved](runbooks/S4-real-client.md) and the [load benchmark](runbooks/benchmark.md).
- [research/](research/): the evidence behind the code. Spike results, capture and wire decodes, exe reads per
  feature, the ability census, and the [protocol map](research/protocol-map/README.md) read from the client's code.

Claims in these files are marked FACT (read in the exe or verified on this machine), OBSERVED (seen in a capture),
INFERRED or UNKNOWN.

## The plan of 2026-10-18

Two files of the plan written before any code stay, because PLAN.md links them:
[04-architecture-options.md](04-architecture-options.md) (architectures A, B and C) and
[06-protocol-versioning.md](06-protocol-versioning.md) (how a client patch maps to a protocol profile). The brief is
`git show 68052cb:PLAN.md`. [refactor.md](refactor.md) is a stub: the October 2026 refactor is complete.

## Removed docs

Code and docs cite these files by name and section. Each is whole in `git show 7d24e254:<path>`.

Removed:

- `docs/00-overview.md` to `docs/12-research-sources.md`, all but 04 and 06 (the plan of 2026-10-18, cited as
  "docs/NN §N")
- `docs/gear-plan.md`, `docs/worlds-plan.md` and `docs/showcase.md` (the step logs of the gear, worlds and showcase
  work, cited by step: gear step N, worlds W1 to W14, showcase W1 to W7 and P1 to P7). Their decisions are in
  [decisions.md](decisions.md), their capture requests in [backlog.md](backlog.md), and the golden facts only they
  held in research/gear-inventory.md section 9 and research/w3-world-data-and-content.md section 11
- `docs/handoff/reversing-engineer-protocol-map.md` (the 2026-10-21 brief for the protocol map)
- `docs/research/wire-decode-connection-world.md`, `docs/research/wire-decode-gameplay-systems.md`
- `docs/research/showcase-step0.md`
- `docs/research/protocol-map/codec-proposal.md`, `docs/research/protocol-map/schema-proposal.diff`

Cut, with the full text at 7d24e254:

- `docs/flows.md` (sections 6 and 8, the S4 and S7 checklists)
- `docs/refactor.md` (now a stub; cited by step, finding and decision number)
- `docs/research/showcase-profile-template.md` (all but sections 5.3, 7 and 9)
- `docs/worldgen.md` (the design, cost and test notes)
- `docs/research/protocol-map/net-events.md` (the mockups)
- `docs/research/protocol-map/messages.md` (305 unused types and every mockup)

Code files the condensing removed or cut that docs still cite:

- removed: `crates/trove-tools/src/fieldstats.rs`, `crates/trove-tools/src/mapstudy.rs`,
  `crates/trove-tools/tests/private_{abilities,columns,golden,permission,stats,world_data,zones}.rs`,
  `crates/trove-content/tests/private_entity.rs`, `crates/trove-codec/tests/protomap_mockups.rs`,
  `crates/trove-codec/tests/examples.rs`, `crates/trove-codec/tests/typed_roundtrip.rs`, `crates/troved/tests/building.rs`,
  `crates/troved/tests/other_players.rs`, `protocol/seeds/exe-103-457/messages.json`,
  `protocol/seeds/exe-103-457/netevents.json`, `spikes/content_census.py`
- cut: `crates/trove-tools/src/storestudy.rs`, `crates/trove-content/src/binfab/delta.rs`

Never commit account identifiers, launcher logs, per-user `Trove.cfg`, captures, or anything cut from them.
