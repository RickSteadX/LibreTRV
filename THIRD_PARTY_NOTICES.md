# Third-party notices

This repository ports code and format knowledge from the MIT-licensed (and one Boost-licensed) projects below, with
attribution. Each ported file names its source in a
header comment. Projects used for knowledge only (no code copied) are listed at the end.

## NepoOwen/trove-network-client (P1)

Source: https://github.com/NepoOwen/trove-network-client at commit `aa286acc11c8436e4ac7015558404b04848be644`.
Used for: frame layer (AES-128-CFB framing, per-connection DEFLATE; `crates/libretrv-frame`), message envelope and type
table (`crates/libretrv-codec`, `protocol/`). The same knowledge, through `protocol/`, also
shapes the login conversation of `crates/libretrv-client` and `crates/libretrvd` and the provisional wire values of
`crates/libretrv-world`. Key material is never copied into this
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
Used for: `.tfi/.tfa` archive, kiwib blueprint and binfab readers (`crates/libretrv-content`). P4's `.tmod` reader was not ported (no sample in the install to verify against).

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

## eiz/pybg3 (BitKnit 2)

Source: https://github.com/eiz/pybg3 at commit `3b02e59bb4484c27e49e51ee9d83e8a9d09df4ed`, `src/rans.h`.
Used for: the BitKnit 2 decoder of Granny sections (`crates/libretrv-content/src/granny/bitknit.rs`), checked against
the 103-457 exe.

```
Copyright (C) 2024 Mackenzie Straight.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Arbos/nwn2mdk (Oodle 1)

Source: https://github.com/Arbos/nwn2mdk at commit `2e11e0d2a765d0e60f974f31846efdd220fd48ef`,
`nwn2mdk-lib/gr2_decompress.cpp`. The file states it is distributed under the Boost Software License 1.0 and derived
from Beren Minor's Granny decoder for xoreos-tools (`wip/granny-decoder`, `src/decompress.cpp`); the repository as a
whole is Apache-2.0. xoreos-tools itself is GPL-3.0; if the decoder came to nwn2mdk under that licence, it combines
with this AGPL-3.0 code under GPL-3.0 section 13. Used for: the Oodle 1 decoder of Granny sections
(`crates/libretrv-content/src/granny/oodle1.rs`), checked against the 103-457 exe.

```
Boost Software License - Version 1.0 - August 17th, 2003

Permission is hereby granted, free of charge, to any person or organization
obtaining a copy of the software and accompanying documentation covered by
this license (the "Software") to use, reproduce, display, distribute,
execute, and transmit the Software, and to prepare derivative works of the
Software, and to permit third-parties to whom the Software is furnished to
do so, all subject to the following:

The copyright notices in the Software and this entire statement, including
the above license grant, this restriction and the following disclaimer,
must be included in all copies of the Software, in whole or in part, and
all derivative works of the Software, unless such copies or derivative
works are solely in the form of machine-executable object code generated by
a source language processor.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE, TITLE AND NON-INFRINGEMENT. IN NO EVENT
SHALL THE COPYRIGHT HOLDERS OR ANYONE DISTRIBUTING THE SOFTWARE BE LIABLE
FOR ANY DAMAGES OR OTHER LIABILITY, WHETHER IN CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## Knowledge only (no code copied)

- NepoOwen/rose-launcher (P2, MIT), commit `569c98d6db08f8aa3d247ae2759e885766f68796`: launcher hand-off.
- Zheneq/EvoS (P5, AGPL-3.0), commit `72ba65d972efc59ecf6ba3aa651b1d62f5ffe518`: Glyph ticket XML structure.
- The PS4 private-server stub (MIT-0): the key exchange's order,
  `KEY_EXCHANGE_DATA`, both directions re-keyed, `KEY_EXCHANGE` (`crates/libretrvd/src/kx.rs`).
- eiz/libbg3 (MIT), commit `23c701a943a189a789163af40b0398e290d2681a`: `docs/bitknit2.txt` (the BitKnit 2 sketch) and
  the Granny reader in `libbg3.h` (section headers, compressed fixup tables).
- The Trove Fandom wiki (https://trove.fandom.com, CC BY-SA 3.0): game facts such as recipes, prices and drop
  rates, cited by page in `data/`. No wiki text is copied beyond short quotes.
- Norbyte/lslib (MIT), commit `6f5f6987d10d8485876b8368431c948e4dea4f83`: the Granny curve formats
  (`LSLib/Granny/Model/CurveData`), restated in `crates/libretrv-content/src/granny/curve.rs`.
