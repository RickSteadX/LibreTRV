# Potato runbook: trvd on a small machine behind café wifi

This runs trvd on a Raspberry Pi 4 (2 to 4 GB) or an old dual-core laptop, on metered café wifi behind NAT and a
captive portal. Players reach it through a WireGuard tunnel to a cheap VPS ($3 to $5 a month, at least 1 TB of
traffic, near the players). The files are in `deploy/potato/`. Nothing here changes how the game plays: the stream
radius, the mob caps and the frame rate stay at the official values.

The upload runs out before the CPU or the memory does: a 2 Mbit/s uplink holds an evening of about 8 mixed players.

## 1. Build on the PC

Never build on the potato. The `potato` profile is the release build with fat LTO, one codegen unit and stripped
symbols; panics still unwind, because the store, the world threads and the ground pool catch a job's panic and go on.
trvd compiles `data/tuning.yaml` in: set the values of `deploy/potato/tuning.yaml` there first.

For an x86-64 laptop, run `cargo build --profile potato -p libretrvd -p libretrvctl`. Add
`RUSTFLAGS='-C target-cpu=x86-64-v2'` only for a Nehalem or newer CPU: a Core 2 lacks SSE4.2 and POPCNT.

For a Raspberry Pi, run `deploy/potato/build-aarch64.sh SYSROOT [generic|pi4|pi5]`. It needs clang, lld and
llvm-ar, `rustup target add aarch64-unknown-linux-gnu`, and an aarch64 sysroot for the bundled SQLite and the link.
`generic` runs on any 64-bit ARM. `pi4` tunes for the Cortex-A72 with `-aes,-sha2`, because plain `cortex-a72` turns
on the AES and SHA-2 instructions. The Pi 4's BCM2711 lacks them, and the binary dies with SIGILL. `pi5` tunes for
the Cortex-A76, which has them. The binaries land in `target/aarch64-unknown-linux-gnu/potato/`.

Building a sysroot for Raspberry Pi OS Bookworm (glibc 2.36) needs no root. The script below fetches five arm64
packages of Debian Bookworm, checks them against the archive's index and unpacks them into a folder. It then makes
the folder's absolute links relative, so that the linker finds `libm.so` inside it.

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
format with its entries deflated: about 64 MB for build 103-457. Each operator builds a pack from their install and
never shares it. A game patch needs a new pack.

1. On the PC, bring in the potato's content and start trvd once with `./libretrv` (`deploy/INSTALL.md`), then run
   `target/release/trvd content-pack --config server/trvd.yaml --out ~/trv-pack`. It loads everything a start loads
   and notes each entry it reads. It then writes those entries, every prefab, every blueprint (an admin's `!stamp`
   reads them while trvd runs) and every English language file. Of the models, the ui and the particles it writes
   only the names. It also writes `manifest.txt` and `Trove_x64.exe`, which the fingerprint needs.
2. Check it: `target/release/trvd check-config` on a copy of that config with `install.path` set to the pack prints
   the same summary as on the install, apart from the path.
3. Copy it to the potato as `/opt/trv/pack`, owned by root and readable by trvd.

Without a pack, copy the install and trim the copy. `deploy/potato/trim-install.sh DIR` lists what trvd never reads
(textures, audio, movies, fonts, the anti-cheat, the other languages, the client's programs), and `--apply` removes
it, taking 1.6 GB down to 0.9 GB. The script refuses an install that Steam or Glyph manages.

The dungeon archive (`world.dungeon_archive`, `world.dungeons`) is a separate folder of about 50 MB. Copy it as it is;
trvd builds the hub and the Shadow Tower from it.

## 3. The potato

Start from Raspberry Pi OS Lite 64-bit or another small distribution. Copy the binaries there and clone the
repository for its `deploy/` and `protocol/` files, bring the tunnel up (section 4), then follow
`deploy/system-service.md` sections 2, 3, 5 and 7 with these changes.

- Use `deploy/potato/trvd.yaml` as the configuration, with the VPS's address in place of 203.0.113.7. It listens on
  the tunnel's address only and hands out the VPS's address. It lets in every source (a sign-up needs an invite),
  keeps a player whose link drops for up to 3 minutes (`timeouts.dead_peer: 180`), and writes telemetry hourly into at
  most 20 MiB. check-config warns that trvd does not listen on the public address; behind the VPS that is expected.
- For the unit, take `deploy/trvd.service` with `@INSTALL@` = `/opt/trv/pack` and `@LAN_CIDR@` = `10.66.0.0/24`, plus
  the drop-in `deploy/potato/trvd.service.d/potato.conf`. The drop-in starts trvd with the tunnel, caps glibc's arenas
  and returns freed memory, sets `MemoryHigh` and `MemoryMax` for a 2 GB board (the comments give 1 GB and 4 GB), and
  lets the internet in. trvd asks systemd for more start time every 10 s while it loads, so a cold start of a minute
  or two on an SD card does not time out.
- Install the kernel and log settings:

  ```sh
  sudo install -m 0644 deploy/sysctl.d/trvd.conf /etc/sysctl.d/trvd.conf
  sudo install -m 0644 deploy/potato/sysctl.d/potato.conf /etc/sysctl.d/90-trvd-potato.conf
  sudo install -m 0644 deploy/potato/modules-load.d/bbr.conf /etc/modules-load.d/bbr.conf
  sudo install -m 0644 deploy/potato/tmpfiles.d/thp.conf /etc/tmpfiles.d/trvd-thp.conf
  sudo install -D -m 0644 deploy/potato/journald.conf.d/potato.conf /etc/systemd/journald.conf.d/potato.conf
  sudo install -m 0644 deploy/potato/zram-generator.conf /etc/systemd/zram-generator.conf
  sudo modprobe tcp_bbr && sudo sysctl --system && sudo systemd-tmpfiles --create /etc/tmpfiles.d/trvd-thp.conf
  ```

  The sysctl file sets:

  - BBR with fq pacing, which keeps its rate on random wifi loss;
  - a 16 KiB unsent limit per socket, so stale movement waits in trvd's outbox, where it is coalesced, and not in
    the kernel;
  - linear retransmission timers capped at 10 s, so play resumes soon after a drop;
  - no TCP timestamps, which saves 12 bytes a segment.

  zram swaps to compressed RAM, never to the card. Turn off any swap file on the card (`dphys-swapfile` on Raspberry
  Pi OS).
- Mark the café wifi as metered with `nmcli connection modify <café> connection.metered yes`, and turn off automatic
  updates over it.
- Use `deploy/potato/potato.nft` as the firewall instead of `deploy/nftables/trvd.nft`. It opens trvd's ports only
  through the tunnel. Its nat chain is for an operator who plays on the potato: their client gets the VPS's address,
  and the rule keeps that traffic local instead of sending it out over the café link and back.

## 4. The tunnel and the VPS

- On the PC, `./libretrv --data ~/trv-potato proxy <VPS address>` fills in the files of `deploy/potato/`, keys
  included, and writes them to `~/trv-potato/proxy`: `for-proxy/` for the VPS and `trv0.conf` for the potato.
- On the VPS (Debian or Ubuntu), copy `for-proxy` there and run `sudo ./setup.sh` in it. It starts the tunnel, the
  forward and Caddy, which serves the login over HTTPS and passes it to trvd through the tunnel. The nft rules
  forward TCP 6560 and 37001-37999 into the tunnel without masquerade, so trvd sees each player's real address. They
  clamp every new connection's segment size to the path's MTU, so the big entry frames never black-hole. They match
  only what crosses the tunnel, so the VPS's other forwarding (Docker, a VPN) keeps working under its existing rules.
  Open UDP 51820 and TCP 80, 443, 6560 and 37001-37999 in the provider's firewall. Where hotspots block odd UDP
  ports, use UDP 443: change `ListenPort` in `for-proxy/trv0.conf` and the port of `Endpoint` in `trv0.conf`.
- On the potato, install `trv0.conf` as `/etc/wireguard/wg0.conf` (mode 0600) and run
  `sudo systemctl enable --now wg-quick@wg0`. It sets MTU 1380 and a keepalive every 25 s for the hotspot's NAT, and
  routes only trvd's replies through the tunnel (packets from 10.66.0.2 go to routing table 200). When the potato
  moves to another wifi, WireGuard follows it without dropping the players.
- Players use the launch kit that `trvd auth kit` writes on the potato, which names the VPS's address.

Check it from outside with `nc -vz <VPS address> 6560` and by opening `https://<VPS address>` in a browser, and on
the potato with `ss -tin 'sport = :6560'` (bbr, rtt).

## 5. Running it

- Accept the captive portal before starting; the tunnel needs the internet. A drop of up to 3 minutes keeps the
  players; a longer one ends their sessions, and they start again from the kit.
- To watch the meter, read `vnstat` or `/sys/class/net/<wifi>/statistics/tx_bytes`; both count everything the
  potato sends.
