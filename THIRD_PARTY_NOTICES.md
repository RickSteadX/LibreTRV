# Third-party notices

This repository ports code and format knowledge from the MIT-licensed projects below, with attribution
(approved in planning, docs/11-constraints-and-decisions.md, Q4). Each ported file names its source in a header
comment. Projects used for knowledge only (no code copied) are listed at the end.

## NepoOwen/trove-network-client (P1)

Source: https://github.com/NepoOwen/trove-network-client at commit `aa286acc11c8436e4ac7015558404b04848be644`.
Used for: frame layer (AES-128-CFB framing, per-connection DEFLATE; `crates/trove-frame`), message envelope and type
table (`crates/trove-codec`, `protocol/`). The same knowledge, through `docs/research/p1-*.md` and `protocol/`, also
shapes the login conversation of `crates/trove-client` and `crates/troved`, trovecap's protocol checks
(`crates/trove-tools`) and the provisional wire values of `crates/trove-world`. Key material is never copied into this
repository.

```
MIT License

Copyright (c) 2026 NepoOwen

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## AallynReed/BetterTroveTools (P4)

Source: https://github.com/AallynReed/BetterTroveTools at commit `2f9e1a853dc3392aca22ee8a6c75b05c16f340fb`.
Used for: `.tfi/.tfa` archive, kiwib blueprint and binfab readers (`crates/trove-content`). P4's `.tmod` reader was not ported (no sample in the install to verify against).

```
MIT License

Copyright (c) 2026-Present Aallyn Reed

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Knowledge only (no code copied)

- NepoOwen/rose-launcher (P2, MIT), commit `569c98d6db08f8aa3d247ae2759e885766f68796`: launcher hand-off.
- Zheneq/EvoS (P5, AGPL-3.0), commit `72ba65d972efc59ecf6ba3aa651b1d62f5ffe518`: Glyph ticket XML structure.
- NepoOwen/trove-xigncode-heartbeat (P3): read during planning for the anti-cheat channel model only. It contains
  an anti-cheat bypass; it is not cloned, not run, and nothing from it is used.
