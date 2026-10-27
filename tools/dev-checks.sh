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

step fmt
cargo fmt --all -- --check
step clippy
cargo clippy --quiet --workspace --all-targets -- -D warnings
step doc
RUSTDOCFLAGS='-D warnings' cargo doc --quiet --workspace --no-deps
step gen-proto
cargo xtask gen-proto --check
step test
cargo test --quiet --workspace
if ((quick)); then
	step 'quick checks passed'
	exit 0
fi
step release
cargo build --quiet --release -p trove-tools -p troved -p trovectl -p trove-hc -p trove-admin-gui
step ops-selftest
tools/ops-selftest.sh
step 'all checks passed'
