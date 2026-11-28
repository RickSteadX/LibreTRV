# LibreTRV docs

- [flows.md](flows.md): the login and the game messages as trvd and libretrv-client exchange them, step by step.
- [worldgen.md](worldgen.md): world generation behind the hub's plaza.
- [admin-gui.md](admin-gui.md): the local admin web page.
- [runbooks/](runbooks/): the [real client against trvd](runbooks/S4-real-client.md), the
  [load benchmark](runbooks/benchmark.md), and [trvd on a small machine](runbooks/potato.md) behind café wifi.
- [research/](research/): the evidence behind the code: capture and wire decodes, exe reads per feature, the
  ability census, and the [protocol map](research/protocol-map/README.md) read from the client's code.

Claims are marked FACT (read in the exe or verified on this machine), OBSERVED (seen in a capture), INFERRED or
UNKNOWN. Some research notes cite files that were removed earlier; `git log --all -- <path>` finds their last
version. The capture tooling, the Ghidra pipeline behind the protocol map and the wiki indexers that some notes
mention are not part of this repository.

Never commit account identifiers, launcher logs, per-user `Trove.cfg`, captures, or anything cut from them.
