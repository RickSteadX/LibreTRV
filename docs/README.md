# TRV docs

- [flows.md](flows.md): the login and the game messages as trvd and libretrv-client exchange them, step by step.
- [worldgen.md](worldgen.md): world generation behind the hub's plaza.
- [admin-gui.md](admin-gui.md): the local admin web page.
- [runbooks/](runbooks/): the [official capture](runbooks/S1-official-capture.md), the
  [real client against trvd](runbooks/S4-real-client.md), the [load benchmark](runbooks/benchmark.md) and the
  research indexes of [Trovesaurus](runbooks/trovesaurus-index.md) and the [Fandom wiki](runbooks/fandom-index.md)
  (offline search over their game data; the data stays outside the repo).
- [research/](research/): the evidence behind the code: capture and wire decodes, exe reads per feature, the
  ability census, and the [protocol map](research/protocol-map/README.md) read from the client's code.

Claims are marked FACT (read in the exe or verified on this machine), OBSERVED (seen in a capture), INFERRED or
UNKNOWN. Some research notes cite files that were removed earlier; `git log --all -- <path>` finds their last
version.

Never commit account identifiers, launcher logs, per-user `Trove.cfg`, captures, or anything cut from them.
