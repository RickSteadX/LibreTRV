#!/usr/bin/env bash
# bench.sh: trvd's load benchmark: rising numbers of made-up players walking in rising numbers
# of worlds of a trvd of its own, on 127.0.0.2 (design: crates/libretrv-bench).
#
#   tools/bench.sh [smoke|standard|large|worlds64|world1|fight|potato] [trv-bench run flags]
#   tools/bench.sh report [RUN] | compare RUN_A RUN_B [--force] | stop [RUN] | check [flags]
#
# standard by default, about 40 minutes; smoke about 7; large up to 3 hours and only with --yes;
# worlds64, 1 to 8 worlds of up to 64 players each, about 25 minutes, and world1, one world up from
# 64 players until a step fails, each with --split 12+4 (the whole machine); fight, one world with
# 8 fighting puppets; potato, on a small machine itself (--split 3+1 by default, or 1+1), with
# TRV_BENCH_BIN naming a folder of cross-built trvd and trv-bench (docs/runbooks/potato.md).
# At absolute nice 19 and with room for 65,536 open files it builds trvd and trv-bench into
# target/agents/bench, runs `trv-bench check`, which starts nothing, and runs the sweep in a scope of its own in
# trv_bench.slice at idle CPU weight, on the players' CPUs of the split with 3 GiB at most.
# trvd runs in a unit of its own on the others. A flag takes its value as the next word, and
# --trvd is bench.sh's own.
set -euo pipefail
cd -- "$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")/.."
# Each command takes nice 19 for itself: a priority daemon (CachyOS's ananicy-cpp) sets any bash back
# to its own value (-4) within seconds, so a renice of this shell does not hold. nice adds 39 and stops at 19.
low=(nice -n 39)
export CARGO_TARGET_DIR=$PWD/target/agents/bench

# A run's report written again, two runs compared, a run's units stopped by the names its run.json
# records, or the check: only trv-bench is built, and nothing starts.
# TRV_BENCH_BIN: binaries built elsewhere (a potato never builds), used as they are.
bin=${TRV_BENCH_BIN:-$CARGO_TARGET_DIR/release}
build() { [[ -n ${TRV_BENCH_BIN-} ]] || "${low[@]}" cargo build --quiet --release -j 6 "$@"; }
case ${1-} in
report | compare | stop | check)
	build -p libretrv-bench
	exec "${low[@]}" "$bin/trv-bench" "$@"
	;;
esac

profile=standard
case ${1-} in
smoke | standard | large | worlds64 | world1 | fight | potato)
	profile=$1
	shift
	;;
esac
# The smoke runs 4+2 and the potato 3+1 unless told otherwise; check and run resolve auto for the
# others alike.
split=()
[[ $profile == smoke ]] && split=(--split 4+2)
[[ $profile == potato ]] && split=(--split 3+1)
check=() run=()
while (($# > 0)); do
	case $1 in
	--*=* | --trvd)
		echo "bench.sh: $1: give a flag's value as the next word; --trvd is bench.sh's own" >&2
		exit 1
		;;
	--split)
		split=("$1" "${2-}")
		shift
		;;
	--out | --install | --protocol | --as-port | --port-base)
		check+=("$1" "${2-}")
		run+=("$1" "${2-}")
		shift
		;;
	--refuse-if-busy)
		check+=("$1")
		run+=("$1")
		;;
	*) run+=("$1") ;;
	esac
	shift
done

if ! ulimit -Sn 65536; then
	echo "bench.sh: the open-file limit cannot be raised to 65536" >&2
	exit 1
fi
build -p libretrvd -p libretrv-bench
bench=$bin/trv-bench

if ! words=$("${low[@]}" "$bench" check --print-split "${split[@]}" "${check[@]}"); then
	printf '%s\n' "$words"
	exit 1
fi
printf '%s\n' "$words"
# split=4+2 trvd_cpus=6,7,14,15 trvd_workers=3 bench_cpus=5,13 bench_workers=2 bench_memory_high=2G bench_memory_max=3G
read -r _ _ _ cpus workers high max <<<"$(grep '^split=' <<<"$words")"
cpus=${cpus#bench_cpus=} workers=${workers#bench_workers=}
high=${high#bench_memory_high=} max=${max#bench_memory_max=}

stamp=$(date -u +%Y%m%dT%H%M%SZ)
exec systemd-run --user --scope --quiet --slice trv_bench.slice \
	--unit "trv-bench-$stamp-driver" -p "AllowedCPUs=$cpus" -p "CPUQuota=$((100 * workers))%" \
	-p CPUWeight=idle -p "MemoryHigh=$high" -p "MemoryMax=$max" -p MemorySwapMax=0 \
	-- "${low[@]}" "$bench" run "$profile" "${split[@]}" --trvd "$bin/trvd" "${run[@]}"
