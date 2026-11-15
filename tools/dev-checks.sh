#!/usr/bin/env bash
# dev-checks.sh: every check a change must pass before it counts as done.
#
#   tools/dev-checks.sh [--quick]
#
# Runs, in order: cargo fmt --check, clippy and rustdoc with warnings as errors, the generated-code
# check (cargo xtask gen-proto --check), the whole test suite, a release build of the binaries and
# tools/ops-selftest.sh (which uses that release trovecap). --quick stops after the tests.
# CARGO_TARGET_DIR moves the builds out of target/: build agents use target/agents/<label>, never
# /tmp (a RAM tmpfs). Stops at the first failing step and exits non-zero.
set -euo pipefail
cd -- "$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")/.."

quick=0
case ${1-} in
'') ;;
--quick) quick=1 ;;
*)
	echo "usage: tools/dev-checks.sh [--quick]" >&2
	exit 2
	;;
esac

step() { printf '==> %s\n' "$*"; }
# Each cargo takes nice 19 for itself: a priority daemon (CachyOS's ananicy-cpp) sets any bash back
# to its own value (-4) within seconds, so a renice of this shell does not hold. nice adds 39 and stops at 19.
low=(nice -n 39)

step fmt
"${low[@]}" cargo fmt --all -- --check
step clippy
"${low[@]}" cargo clippy --quiet --workspace --all-targets -- -D warnings
step doc
RUSTDOCFLAGS='-D warnings' "${low[@]}" cargo doc --quiet --workspace --no-deps
step gen-proto
"${low[@]}" cargo xtask gen-proto --check
step test
"${low[@]}" cargo test --quiet --workspace
if ((quick)); then
	step 'quick checks passed'
	exit 0
fi
step release
"${low[@]}" cargo build --quiet --release -p trove-tools -p troved -p trovectl -p trove-hc -p trove-admin-gui
step ops-selftest
tools/ops-selftest.sh
step 'all checks passed'
