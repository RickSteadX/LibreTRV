# Potato runbook: trvd on a small machine behind café wifi

This runs trvd on a Raspberry Pi 4 (2 to 4 GB) or an old dual-core laptop, on metered café wifi behind NAT and a
captive portal. Players reach it through a WireGuard tunnel to a cheap VPS ($3 to $5 a month, at least 1 TB of
traffic, near the players). The files are in `deploy/potato/`. Nothing here changes how the game plays: the stream
radius, the mob caps and the frame rate stay at the official values.

The upload is the limit, not the CPU or the memory: a 2 Mbit/s uplink holds an evening of about 8 mixed players.

## 1. Build on the PC

Never build on the potato. The `potato` profile is the release build with fat LTO, one codegen unit and stripped
symbols; panics still unwind, because the store, the world threads and the ground pool catch a job's panic and go on.
trvd compiles `data/tuning.yaml` in: set the values of `deploy/potato/tuning.yaml` there first.

- **An x86-64 laptop:** `cargo build --profile potato -p libretrvd -p libretrvctl`. Add
  `RUSTFLAGS='-C target-cpu=x86-64-v2'` only for a Nehalem or newer CPU: a Core 2 lacks SSE4.2 and POPCNT.
- **A Raspberry Pi:** `deploy/potato/build-aarch64.sh SYSROOT [generic|pi4|pi5]`. It needs clang, lld and
  llvm-ar, `rustup target add aarch64-unknown-linux-gnu`, and an aarch64 sysroot for the bundled SQLite and the link.
  `generic` runs on any 64-bit ARM. `pi4` tunes for the Cortex-A72 with `-aes,-sha2`: plain `cortex-a72` turns on
  the AES and SHA-2 instructions, which the Pi 4's BCM2711 lacks, and the binary dies with SIGILL. `pi5` tunes for
  the Cortex-A76, which has them. The binaries land in `target/aarch64-unknown-linux-gnu/potato/`.

A sysroot for Raspberry Pi OS Bookworm (glibc 2.36) needs no root: five arm64 packages of Debian Bookworm, checked
against the archive's index and unpacked into a folder, whose absolute links are then made relative so that the
linker finds `libm.so` inside it.

```sh
mkdir -p ~/sysroot-arm64 /tmp/debs && cd /tmp/debs
curl -fsSO https://deb.debian.org/debian/dists/bookworm/main/binary-arm64/Packages.xz
for p in libc6 libc6-dev linux-libc-dev libgcc-s1 libgcc-12-dev; do
  xz -dc Packages.xz | awk -v p="$p" '$1=="Package:"{on=($2==p)} on&&$1=="Filename:"{f=$2} on&&$1=="SHA256:"{print f, $2; exit}' |
  while read -r f sum; do
    curl -fsSO "https://deb.debian.org/debian/$f" && echo "$sum  ${f##*/}" | sha256sum -c - &&
    ar x "${f##*/}" data.tar.xz && tar -xf data.tar.xz -C ~/sysroot-arm64 && rm data.tar.xz
  done
done
cd ~/sysroot-arm64 && find . -type l -lname '/*' | while read -r l; do
  ln -sfn "$(realpath -m --relative-to="$(dirname "$l")" ".$(readlink "$l")")" "$l"
done
```

## 2. The content pack

trvd reads a small part of the 1.6 GB install. `trvd content-pack` writes that part as a mini-install in the same
format, really deflated: about 64 MB for build 103-457. Each operator makes their own from their own install and
never shares it; a game patch needs a new one.

1. On the PC, take a trvd.yaml whose `install.path` is your install and that starts trvd (the protocol profiles, the
   hub entry), and run `trvd content-pack --config that.yaml --out ~/trv-pack`. It loads everything a start loads,
   noting each entry read, and writes those entries, every prefab, blueprint (an admin's `!stamp` reads them while
   trvd runs) and English language file, the names alone of the models, the ui and the particles, and the
   fingerprint's `manifest.txt` and `Trove_x64.exe`.
2. Check it: `trvd check-config` on a copy of that config with `install.path` set to the pack prints the same
   summary as on the install, apart from the path.
3. Copy it to the potato as `/opt/trv/pack`, owned by root and readable by trvd.

Without a pack, copy the install and trim the copy: `deploy/potato/trim-install.sh DIR` lists what trvd never reads
(textures, audio, movies, fonts, the anti-cheat, the other languages, the client's programs) and `--apply` removes
it, 1.6 GB down to 0.9 GB. It refuses an install that Steam or Glyph keeps.

The dungeon archive (`world.dungeon_archive`) is a folder of its own, about 50 MB, and is copied as it is.

## 3. The potato

Start from Raspberry Pi OS Lite 64-bit or another small distribution, then follow `deploy/system-service.md` sections
2, 3 and 5 with these changes.

- **Configuration:** `deploy/potato/trvd.yaml`, with your tunnel and VPS addresses. It listens on the tunnel's
  address only, hands out the VPS's address, lets in every source (accounts stay allow-listed), keeps a player whose
  link drops for up to 3 minutes (`timeouts.dead_peer: 180`), and writes telemetry hourly into at most 20 MiB.
  check-config warns that the public address is not listened on: expected behind the VPS.
- **Unit:** `deploy/trvd.service` with `@INSTALL@` = `/opt/trv/pack`, plus the drop-in
  `deploy/potato/trvd.service.d/potato.conf`: it starts trvd with the tunnel, caps glibc's arenas and returns freed
  memory, sets `MemoryHigh` and `MemoryMax` for a 2 GB board (the comments give 1 GB and 4 GB), and lets the
  internet in. trvd asks systemd for more start time every 10 s while it loads, so a cold start of a minute or two
  on an SD card is not timed out.
- **Kernel and logs:**

  ```sh
  sudo install -m 0644 deploy/sysctl.d/trvd.conf /etc/sysctl.d/trvd.conf
  sudo install -m 0644 deploy/potato/sysctl.d/potato.conf /etc/sysctl.d/90-trvd-potato.conf
  sudo install -m 0644 deploy/potato/modules-load.d/bbr.conf /etc/modules-load.d/bbr.conf
  sudo install -m 0644 deploy/potato/tmpfiles.d/thp.conf /etc/tmpfiles.d/trvd-thp.conf
  sudo install -D -m 0644 deploy/potato/journald.conf.d/potato.conf /etc/systemd/journald.conf.d/potato.conf
  sudo install -m 0644 deploy/potato/zram-generator.conf /etc/systemd/zram-generator.conf
  sudo modprobe tcp_bbr && sudo sysctl --system && sudo systemd-tmpfiles --create /etc/tmpfiles.d/trvd-thp.conf
  ```

  The sysctl file sets BBR with fq pacing (it keeps its rate on random wifi loss), a 16 KiB unsent limit per socket
  (stale movement then waits in trvd's outbox, where it is coalesced, not in the kernel), linear retransmission
  timers capped at 10 s (play resumes soon after a drop), and no TCP timestamps (12 bytes less a segment). zram
  swaps to compressed RAM, never to the card; turn off a swap file on the card (`dphys-swapfile` on Raspberry Pi OS).
- **Wifi:** `nmcli connection modify <café> connection.metered yes`, and no automatic updates over it.
- **Firewall:** `deploy/potato/potato.nft` instead of `deploy/nftables/trvd.nft`: trvd's ports only through the
  tunnel. Its nat chain is for an owner who plays on the potato: their client is handed the VPS's address, and the
  rule keeps that traffic local instead of out over the café link and back.

## 4. The tunnel and the VPS

- **VPS:** `deploy/potato/vps/wg0.conf` (`sudo systemctl enable --now wg-quick@wg0`), `vps/sysctl.conf` for
  forwarding, and `vps/forward.nft`. It forwards TCP 6560 and 37001-37999 into the tunnel without masquerade, so trvd
  sees each player's own address, and clamps every new connection's segment size to the path's MTU, so the big
  entry frames never black-hole. It judges only what crosses the tunnel, so the VPS's other forwarding (Docker, a
  VPN) keeps its own rules. Open UDP 51820 in the provider's firewall; where hotspots block odd UDP ports, use
  443.
- **Potato:** `deploy/potato/wg0.conf`. MTU 1380, a keepalive every 25 s for the hotspot's NAT, and only trvd's
  replies use the tunnel (packets from 10.66.0.2 go to routing table 200). When the potato moves to another wifi,
  WireGuard follows it without dropping the players.
- **Players:** `redirect.bat on <VPS address>` (or `tools/redirect.sh on <VPS address>`). Nothing else.

Check it from outside with `nc -vz <VPS address> 6560`, and on the potato with `ss -tin 'sport = :6560'` (bbr, rtt).

## 5. Running it

- Accept the captive portal before starting; the tunnel needs the internet. A drop of up to 3 minutes keeps the
  players; a longer one ends their sessions, and they relaunch from Glyph.
- The meter: `vnstat` or `/sys/class/net/<wifi>/statistics/tx_bytes` count everything the potato sends.
- A benchmark on the potato itself: cross-build trv-bench too (`build-aarch64.sh SYSROOT pi4 -p libretrv-bench`),
  copy it and trvd into one folder, and run `TRV_BENCH_BIN=<folder> tools/bench.sh potato --install /opt/trv/pack
  --protocol /usr/local/share/trv/protocol` (`--split 1+1` on a dual-core). It wants 1 GiB of memory available and
  2 GiB of disk free. `docs/runbooks/benchmark.md` explains the rest.
