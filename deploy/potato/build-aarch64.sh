#!/usr/bin/env bash
# build-aarch64.sh: cross-builds trvd and trvctl for a 64-bit ARM potato (Raspberry Pi 4 or 5)
# with the potato profile, from an x86-64 Linux PC with clang and lld. Never build on the Pi.
#
#   deploy/potato/build-aarch64.sh SYSROOT [generic|pi4|pi5 [CARGO FLAGS]]
#
# SYSROOT: an aarch64 sysroot of the potato's distribution, for the bundled SQLite's C code and
# the link: docs/runbooks/potato.md, "Build", makes one from five Debian packages without root.
# generic (the default) runs on any 64-bit ARM; pi4 tunes for the Cortex-A72 without the AES and
# SHA-2 instructions its BCM2711 lacks (plain cortex-a72 enables them, and the binary would die
# with SIGILL); pi5 tunes for the Cortex-A76, which has them.
#
# CARGO FLAGS go to cargo build as they are: `-p libretrv-bench` adds trv-bench for a benchmark
# on the potato. The binaries land in $CARGO_TARGET_DIR (default target/)/aarch64-unknown-linux-gnu/
# potato/.
set -euo pipefail

if (($# < 1)); then
	echo "usage: deploy/potato/build-aarch64.sh SYSROOT [generic|pi4|pi5 [CARGO FLAGS]]" >&2
	exit 2
fi
# From where the script is run, before it moves to the repository.
sysroot=$(readlink -f -- "$1")
cd -- "$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")/../.."
case ${2:-generic} in
generic) cpu=() ;;
pi4) cpu=(-C target-cpu=cortex-a72 -C target-feature=-aes,-sha2) ;;
pi5) cpu=(-C target-cpu=cortex-a76) ;;
*)
	echo "unknown machine ${2}: generic, pi4 or pi5" >&2
	exit 2
	;;
esac
target=aarch64-unknown-linux-gnu
for tool in clang ld.lld llvm-ar; do
	command -v "$tool" >/dev/null || {
		echo "$tool is missing: install clang, lld and llvm" >&2
		exit 1
	}
done
if ! rustup target list --installed | grep -qx "$target"; then
	echo "the Rust target is missing: rustup target add $target" >&2
	exit 1
fi
if [[ ! -e $sysroot/usr/include/stdio.h || ! -e $sysroot/usr/lib/$target/crt1.o && ! -e $sysroot/usr/lib/aarch64-linux-gnu/crt1.o ]]; then
	echo "$sysroot does not look like an aarch64 sysroot (usr/include/stdio.h, crt1.o)" >&2
	exit 1
fi

clang_target=aarch64-linux-gnu
export CC_aarch64_unknown_linux_gnu=clang
export AR_aarch64_unknown_linux_gnu=llvm-ar
export CFLAGS_aarch64_unknown_linux_gnu="--target=$clang_target --sysroot=$sysroot"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=clang
link=(-C "link-arg=--target=$clang_target" -C "link-arg=--sysroot=$sysroot" -C link-arg=-fuse-ld=lld)
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS="${link[*]} ${cpu[*]}"
# The fat LTO link runs on one core for minutes: keep the PC usable.
nice -n 39 cargo build --profile potato --target "$target" -p libretrvd -p libretrvctl --bins "${@:3}"
out=${CARGO_TARGET_DIR:-target}/$target/potato
ls -l "$out/trvd" "$out/trvctl"
