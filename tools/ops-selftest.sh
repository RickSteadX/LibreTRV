#!/usr/bin/env bash
# ops-selftest.sh: hermetic tests for tools/redirect.sh, tools/capture.sh,
# tools/launcher-log-summary.sh, tools/trovesaurus and tools/fandom-index (fixtures, no network), consistency checks
# of dns/ and deploy/, and the S1 rehearsal.
#
#   tools/ops-selftest.sh
#
# Everything runs in a private directory on the user tmpfs, with fake sudo, tcpdump, getent and
# trvcap first on PATH and a fake protocol profile for a fake install. The real sudo and tcpdump
# are never run, no DNS query is sent, /etc/hosts is never written (it is checksummed before and
# after), and nothing contacts any server. Optional checks (dnsmasq, nft in an unprivileged
# namespace, systemd-analyze, systemd-tmpfiles, PyYAML) are skipped when the tool is missing.
# Last comes tools/s1-rehearsal.sh, the runbook walked end to end with the real trvcap on a
# synthetic capture; it skips when trvcap is not built. Exit status: 0 when every check passed.
set -euo pipefail

HERE=$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")
REPO=$(dirname -- "$HERE")
PASS=0 FAIL=0 SKIP=0
T='' OUT='' RC=0
HOSTS_SUM=''
HOSTNAMES=()
# The S1 rehearsal runs with the caller's own PATH and trvcap, not with this suite's fakes.
ORIG_PATH=$PATH
ORIG_TRVCAP=${TRVCAP-}

ok() {
	PASS=$((PASS + 1))
	printf 'ok    %s\n' "$1"
}
bad() {
	FAIL=$((FAIL + 1))
	printf 'FAIL  %s\n' "$1"
	if [[ -n ${2-} ]]; then
		sed 's/^/      | /' <<<"$2"
	fi
}
skip() {
	SKIP=$((SKIP + 1))
	printf 'skip  %s\n' "$1"
}

# run CMD...: stdout and stderr into $OUT, exit status into $RC.
run() {
	RC=0
	OUT=$("$@" 2>&1) || RC=$?
}
expect_rc() {
	local want=$1 desc=$2
	shift 2
	run "$@"
	if ((RC == want)); then
		ok "$desc"
	else
		bad "$desc (exit $RC, expected $want)" "$OUT"
	fi
}
expect_out() {
	if grep -qE -- "$1" <<<"$OUT"; then
		ok "$2"
	else
		bad "$2 (output lacks /$1/)" "$OUT"
	fi
}
expect_not_out() {
	if grep -qE -- "$1" <<<"$OUT"; then
		bad "$2 (output has /$1/)" "$OUT"
	else
		ok "$2"
	fi
}
check() {
	local desc=$1
	shift
	if "$@"; then
		ok "$desc"
	else
		bad "$desc"
	fi
}
have() { command -v "$1" >/dev/null 2>&1; }

cleanup() {
	if [[ -n $T && -d $T ]]; then
		pkill -f -- "$T/" 2>/dev/null || true
		sleep 0.3
		pkill -KILL -f -- "$T/" 2>/dev/null || true
		rm -rf -- "$T"
	fi
}

# ---------------------------------------------------------------------------------------------
# Fixture: fakes, a fake install, a hosts file, fake DNS answers.

write_fakes() {
	local py
	py=$(command -v python3) || {
		echo "ops-selftest: python3 is needed for the fake tcpdump" >&2
		exit 2
	}
	mkdir -p "$T/bin"
	cat >"$T/bin/sudo" <<'EOF'
#!/bin/bash
# Fake sudo for ops-selftest.sh: logs the call and runs the command as the same user.
printf 'sudo %s\n' "$*" >>"${FAKE_LOG:?}"
args=("$@")
nonint=0
while ((${#args[@]} > 0)); do
	case ${args[0]} in
	-n) nonint=1; args=("${args[@]:1}") ;;
	-v) exit 0 ;;
	--) args=("${args[@]:1}"); break ;;
	-*) echo "fake sudo: unsupported option ${args[0]}" >&2; exit 97 ;;
	*) break ;;
	esac
done
((${#args[@]} > 0)) || { echo "fake sudo: no command" >&2; exit 97; }
if [[ -n ${FAKE_SUDO_DENY-} ]] && ((nonint)); then
	echo "sudo: a password is required" >&2
	exit 1
fi
exec "${args[@]}"
EOF
	cat >"$T/bin/tcpdump" <<EOF
#!$py -I
"""Fake tcpdump for ops-selftest.sh: a pcap header, then wait for SIGINT or SIGTERM."""
import os, signal, sys, time

args = sys.argv[1:]
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write("tcpdump " + " ".join(args) + "\n")
if "--version" in args:
    print("tcpdump version 0.0-fake\nlibpcap version 0.0-fake")
    sys.exit(0)
out = args[args.index("-w") + 1]
count = 0

def stop(signum, frame):
    sys.stderr.write(f"\n{count} packets captured\n{count} packets received by filter\n0 packets dropped by kernel\n")
    sys.stderr.flush()
    sys.exit(0)

# FAKE_TCPDUMP_STUBBORN: ignore SIGINT and SIGTERM, like a tcpdump that cannot be stopped.
handler = signal.SIG_IGN if os.environ.get("FAKE_TCPDUMP_STUBBORN") else stop
signal.signal(signal.SIGINT, handler)
signal.signal(signal.SIGTERM, handler)
with open(out, "wb") as f:
    f.write(bytes.fromhex("d4c3b2a1" "0200" "0400" "00000000" "00000000" "00000400" "14010000"))
sys.stderr.write("tcpdump: listening on any, link-type LINUX_SLL2 (Linux cooked v2), snapshot length 262144 bytes\n")
sys.stderr.flush()
while True:
    time.sleep(0.2)
    count += 3
EOF
	cat >"$T/bin/getent" <<'EOF'
#!/bin/bash
# Fake getent for ops-selftest.sh: answers "ahostsv4 NAME" from $FAKE_DNS ("NAME ADDR" lines).
printf 'getent %s\n' "$*" >>"${FAKE_LOG:?}"
if [[ $# == 2 && $1 == ahostsv4 ]]; then
	found=0
	while read -r name addr; do
		if [[ $name == "$2" ]]; then
			printf '%-15s STREAM %s\n%-15s DGRAM\n%-15s RAW\n' "$addr" "$2" "$addr" "$addr"
			found=1
		fi
	done <"${FAKE_DNS:?}"
	((found)) && exit 0
	exit 2
fi
echo "fake getent: unexpected arguments: $*" >&2
exit 97
EOF
	cat >"$T/bin/fake-trvcap" <<'EOF'
#!/bin/bash
# Fake trvcap for ops-selftest.sh: capture.sh only looks for it and prints its path.
printf 'trvcap %s\n' "$*" >>"${FAKE_LOG:?}"
EOF
	chmod 0755 "$T/bin/sudo" "$T/bin/tcpdump" "$T/bin/getent" "$T/bin/fake-trvcap"
	# Only put first on PATH by the tests that want a write to break off.
	mkdir -p "$T/badbin"
	cat >"$T/badbin/tee" <<'EOF'
#!/bin/bash
# Fake tee for ops-selftest.sh: writes only the first line, as if the disk filled up.
# FAKE_TEE_MODE=fail reports the error; FAKE_TEE_MODE=short claims success.
[[ ${1-} == -- ]] && shift
head -n 1 >"$1"
[[ ${FAKE_TEE_MODE-} == short ]] && exit 0
echo "tee: $1: No space left on device" >&2
exit 1
EOF
	chmod 0755 "$T/badbin/tee"
}

write_install() {
	INST=$T/steamapps/common/Trove/Games/Trove/Live
	mkdir -p "$INST/XIGNCODE/Client/1__live" "$T/steamapps/compatdata/304050" "$T/steamapps/common/Trove/Logs"
	printf 'version STABLE-TEST-1-A-1\r\nfile something\n' >"$INST/manifest.txt"
	printf 'fake x64 exe' >"$INST/Trove_x64.exe"
	printf 'fake x86 exe' >"$INST/Trove.exe"
	printf 'fake loader' >"$INST/xldr_Trove_GL_loader_x64.exe"
	head -c 1000 /dev/zero >"$INST/XIGNCODE/Client/1__live/xigncode.log"
	printf 'test-proton\n' >"$T/steamapps/compatdata/304050/version"
	# A protocol profile listing the fake exe, as capture.sh's preflight requires.
	mkdir -p "$T/protocol/profiles"
	printf 'build: STABLE-TEST-1-A-1\nmanifest_version: STABLE-TEST-1-A-1\nexecutables:\n  Trove_x64.exe: %s\n' \
		"$(sha256sum <"$INST/Trove_x64.exe" | cut -d' ' -f1)" >"$T/protocol/profiles/STABLE-TEST-1-A-1.yaml"
}

# session_file FILE redacted|unredacted: a minimal trvcap session file (meta and end records).
session_file() {
	local flag=false
	if [[ $2 == redacted ]]; then
		flag=true
	fi
	printf '{"type":"meta","format":"trv-session/1","redacted":%s,"tool":"test"}\n{"type":"end","connections":0}\n' "$flag" >"$1"
}

write_hosts_original() {
	cat >"$T/hosts.orig" <<'EOF'
# Standard host addresses
127.0.0.1  localhost
::1        localhost ip6-localhost ip6-loopback
# This host address
127.0.1.1  testhost
EOF
	cp "$T/hosts.orig" "$T/hosts"
}

set_dns() { # ADDR for every managed name
	local name
	: >"$T/dns.txt"
	for name in "${HOSTNAMES[@]}"; do
		printf '%s %s\n' "$name" "$1" >>"$T/dns.txt"
	done
}

load_hostnames() {
	local line
	HOSTNAMES=()
	while IFS= read -r line; do
		line=${line%%#*}
		line=${line//[[:space:]]/}
		if [[ -n $line ]]; then
			HOSTNAMES+=("$line")
		fi
	done <"$REPO/dns/hostnames.txt"
}

setup() {
	local rt
	rt=/run/user/$(id -u)
	if [[ ! -d $rt || $(stat -f -c %T "$rt") != tmpfs ]]; then
		echo "ops-selftest: needs the user runtime tmpfs $rt" >&2
		exit 2
	fi
	T=$(mktemp -d "$rt/trv-selftest.XXXXXX")
	trap cleanup EXIT
	HOSTS_SUM=$(sha256sum /etc/hosts)
	load_hostnames
	write_fakes
	write_install
	write_hosts_original
	set_dns 51.77.91.76
	export PATH="$T/bin:$PATH"
	export TRV_HOSTS_FILE=$T/hosts
	export TRV_INSTALL=$INST
	export TRVCAP_ROOT=$T/trvcap
	export TRVCAP=$T/bin/fake-trvcap
	export TRV_PROTOCOL_DIR=$T/protocol
	export FAKE_DNS=$T/dns.txt
	export FAKE_LOG=$T/fake.log
	export NO_COLOR=1
	# redirect.sh keeps its snapshots here; the suite checks that none are left behind.
	mkdir -p "$T/tmp"
	export TMPDIR=$T/tmp
	: >"$FAKE_LOG"
}

# ---------------------------------------------------------------------------------------------
# Static checks: scripts, dns/ templates, deploy/ files.

names_sorted() { printf '%s\n' "${HOSTNAMES[@]}" | LC_ALL=C sort; }

test_static() {
	local f rendered want
	printf '\n## static checks\n'
	for f in "$REPO"/tools/*.sh; do
		expect_rc 0 "bash -n ${f#"$REPO"/}" bash -n "$f"
	done
	check "dns/hostnames.txt lists 13 names" test "${#HOSTNAMES[@]}" -eq 13
	want=$(names_sorted)
	rendered=$(awk '/^# BEGIN trv-redirect$/ { on = 1 } on && $1 == "@ADDR@" { print $2 } /^# END trv-redirect$/ { on = 0 }' "$REPO/dns/hosts.block.template" | LC_ALL=C sort)
	check "hosts.block.template maps exactly dns/hostnames.txt" test "$rendered" == "$want"
	rendered=$(sed -nE 's#^address=/([^/]+)/@ADDR@$#\1#p' "$REPO/dns/dnsmasq-trv.conf.template" | LC_ALL=C sort)
	check "dnsmasq template: one address= line per name" test "$rendered" == "$want"
	rendered=$(sed -nE 's#^local=/([^/]+)/$#\1#p' "$REPO/dns/dnsmasq-trv.conf.template" | LC_ALL=C sort)
	check "dnsmasq template: one local= line per name" test "$rendered" == "$want"
	rendered=$(awk '/# BEGIN names/ { on = 1; next } /# END names/ { on = 0 } on { gsub(/[\r\047 ]/, ""); if ($0 != "") print }' "$REPO/tools/redirect.bat" | LC_ALL=C sort)
	check "redirect.bat lists exactly dns/hostnames.txt" test "$rendered" == "$want"
	check "redirect.bat has CRLF line ends" bash -c "! grep -q \$'[^\r]\$' '$REPO/tools/redirect.bat'"
	check "dnsmasq template: no whole-domain entries" bash -c "! grep -qE '^(address|local)=/\\.' '$REPO/dns/dnsmasq-trv.conf.template'"
	if have dnsmasq; then
		sed 's/@ADDR@/10.0.1.12/g' "$REPO/dns/dnsmasq-trv.conf.template" >"$T/dnsmasq.conf"
		expect_rc 0 "dnsmasq --test accepts the rendered template" dnsmasq --test --conf-file="$T/dnsmasq.conf"
	else
		skip "dnsmasq --test (dnsmasq not installed)"
	fi

	local unit=$REPO/deploy/trvd.service line
	for line in 'Type=notify' 'User=trvd' 'Group=trvd' 'StateDirectory=trvd' 'RuntimeDirectory=trvd' \
		'RuntimeDirectoryMode=0750' 'ExecStart=/usr/local/bin/trvd --config /etc/trvd/trvd.yaml' \
		'NoNewPrivileges=yes' 'PrivateTmp=yes' 'CapabilityBoundingSet=' 'RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6' \
		'SystemCallFilter=@system-service' 'ProtectSystem=strict' 'ProtectHome=tmpfs' 'BindReadOnlyPaths=@INSTALL@' \
		'IPAddressAllow=127.0.0.0/8 10.0.1.0/24' 'IPAddressDeny=any' 'SupplementaryGroups=trvd-admin'; do
		check "trvd.service has '$line'" grep -qxF -- "$line" "$unit"
	done
	check "trvd.service leaves ProtectProc/PrivateUsers unset (admin group check reads /proc)" \
		bash -c "! grep -qE '^(ProtectProc|PrivateUsers|PrivatePIDs)=' '$unit'"
	if have systemd-analyze; then
		sed -e "s|@INSTALL@|$INST|" -e 's|^ExecStart=.*|ExecStart=/usr/bin/true|' "$unit" >"$T/trvd.service"
		run systemd-analyze verify "$T/trvd.service"
		if ((RC == 0)) && [[ -z $OUT ]]; then ok "systemd-analyze verify (rendered unit)"; else bad "systemd-analyze verify (rendered unit)" "$OUT"; fi
	else
		skip "systemd-analyze verify (not installed)"
	fi
	if have systemd-sysusers; then
		expect_rc 0 "systemd-sysusers --dry-run accepts sysusers.d/trvd.conf" systemd-sysusers --dry-run "$REPO/deploy/sysusers.d/trvd.conf"
	else
		skip "systemd-sysusers --dry-run (not installed)"
	fi
	if have systemd-tmpfiles; then
		mkdir -p "$T/root/etc" "$T/root/var/lib"
		sed -E -e "s#/etc/trvd#$T/root/etc/trvd#; s#/var/lib/trvd#$T/root/var/lib/trvd#" \
			-e "s/[[:space:]](root|trvd|trvd-admin)[[:space:]]/ $(id -un) /g" \
			-e "s/[[:space:]](root|trvd|trvd-admin)[[:space:]]/ $(id -un) /g" \
			"$REPO/deploy/tmpfiles.d/trvd.conf" >"$T/tmpfiles.conf"
		run systemd-tmpfiles --create "$T/tmpfiles.conf"
		check "tmpfiles.d/trvd.conf creates golden/ as 2770" test "$(stat -c %a "$T/root/var/lib/trvd/golden" 2>/dev/null)" == 2770
		check "tmpfiles.d/trvd.conf creates /var/lib/trvd as 0751" test "$(stat -c %a "$T/root/var/lib/trvd" 2>/dev/null)" == 751
		test_user_tmpfiles
	else
		skip "systemd-tmpfiles checks (not installed)"
	fi
	if have nft && have unshare && unshare -rn true 2>/dev/null; then
		sed -e 's|@LAN_CIDR@|10.0.1.0/24|' -e 's|@FRIEND_ADDR@|10.66.0.2|' "$REPO/deploy/nftables/trvd.nft" >"$T/trvd.nft"
		sed -e 's|@LAN_CIDR@|10.0.1.0/24|' -e 's|@FRIEND_ADDR@|127.0.0.1|' "$REPO/deploy/nftables/trvd.nft" >"$T/trvd-nofriend.nft"
		expect_rc 0 "nft accepts and reloads the rendered table (throwaway user+net namespace)" \
			unshare -rn sh -c "nft -c -f '$T/trvd.nft' && nft -f '$T/trvd.nft' && nft -f '$T/trvd.nft' && nft -f '$T/trvd-nofriend.nft'"
		if have ip && have python3; then
			test_nft_behaviour
		else
			skip "nft behaviour (ip or python3 missing)"
		fi
	else
		skip "nft check (nft or unprivileged namespaces unavailable)"
	fi
	local reserved nft_ports
	reserved=$(sed -nE 's/^net\.ipv4\.ip_local_reserved_ports[[:space:]]*=[[:space:]]*([0-9,-]+)[[:space:]]*$/\1/p' "$REPO/deploy/sysctl.d/trvd.conf")
	nft_ports=$(sed -nE '/set trvd_ports/,/\}/ s/^[[:space:]]*elements = \{([^}]*)\}.*/\1/p' "$REPO/deploy/nftables/trvd.nft" | tr -d ' \t')
	check "sysctl.d reserves exactly the ports the nftables table guards ($nft_ports)" test "${reserved:-none}" == "$nft_ports"
	if have python3 && python3 -I -c 'import yaml' 2>/dev/null; then
		expect_rc 0 "trvd.example.yaml parses and has the documented defaults" python3 -I -c '
import sys, yaml
d = yaml.safe_load(open(sys.argv[1]))
assert d["relay"]["upstream_as"] == [], "relay.upstream_as must default to []"
assert d["world"]["port_base"] == 37001
assert d["store"]["db_path"] == "/var/lib/trvd/trvd.db"
assert d["golden"]["dir"] == "/var/lib/trvd/golden"
assert d["admin"]["socket"] == "/run/trvd/admin.sock" and d["admin"]["group"] == "trvd-admin"
assert "127.0.0.0/8" in d["access"]["allowed_cidrs"]
assert d["world"]["public_world_address"] and d["install"]["path"] and d["protocol"]["profiles_dir"]
assert d["logging"]["level"] == "info"
w = d["world"]
assert "port_count" not in w, "world.port_count is no longer used"
first = sys.argv[2].split(",")[1].split("-")[0]
assert int(first) == w["port_base"], "nftables/sysctl %s do not start at world.port_base %d" % (sys.argv[2], w["port_base"])
assert all(a.endswith(":6560") for a in d["listen"]["as"])
' "$REPO/deploy/trvd.example.yaml" "$nft_ports"
	else
		skip "trvd.example.yaml parse (PyYAML not available)"
	fi
}

# The user tmpfiles backstop, with its age shortened to 2 s: stale raw data goes, fresh data stays.
test_user_tmpfiles() {
	local d=$T/agetest/trvcap/20261018T000000Z_s1
	mkdir -p "$d"
	printf 'raw' >"$d/raw.pcap"
	printf 'meta' >"$d/meta.yaml"
	sed -e "s#%t/trvcap#$T/agetest/trvcap#" -e 's#bmBM:20h#bmBM:2s#' "$REPO/deploy/user-tmpfiles.d/trvcap.conf" >"$T/user-tmpfiles.conf"
	sleep 3
	printf 'more' >>"$d/meta.yaml"
	run systemd-tmpfiles --clean "$T/user-tmpfiles.conf"
	check "user-tmpfiles rule deletes stale raw data" test ! -e "$d/raw.pcap"
	check "user-tmpfiles rule keeps recently modified files" test -e "$d/meta.yaml"
}

# What the rendered nftables table lets through, tested over loopback in a throwaway user+net
# namespace. The lo exemption and 127.0.0.0/8 are taken out of the table, so 127.0.0.1 stands in
# for a stranger; 10.0.1.12 (the LAN) and 10.66.0.2 (the friend) are added to lo as allowed sources.
test_nft_behaviour() {
	local rendered=$T/trvd-behaviour.nft spec want
	sed -e 's|@LAN_CIDR@|10.0.1.0/24|' -e 's|@FRIEND_ADDR@|10.66.0.2|' -e 's|127\.0\.0\.0/8, ||' -e '/iif "lo" accept/d' \
		"$REPO/deploy/nftables/trvd.nft" >"$rendered"
	if grep -qE 'iif "lo"|127\.0\.0\.0/8' "$rendered"; then
		bad "nft behaviour: the loopback exemption could not be taken out of the template"
		return
	fi
	cat >"$T/nftprobe.py" <<'EOF'
"""Connect SRC>DST pairs (IP:PORT>IP:PORT) and print whether each connection opened."""
import socket, sys

def addr(text):
    host, port = text.rsplit(":", 1)
    return host, int(port)

for spec in sys.argv[1:]:
    src, dst = (addr(part) for part in spec.split(">"))
    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(dst)
    srv.listen(1)
    cli = socket.socket()
    cli.bind(src)
    cli.settimeout(1.5)
    try:
        cli.connect(dst)
        result = "open"
    except OSError:
        result = "dropped"
    finally:
        cli.close()
        srv.close()
    print(spec, result)
EOF
	local -A cases=(
		['127.0.0.1:37050>127.0.0.1:40100']=open  # reply to this host's own connection from a world-range port
		['127.0.0.1:40101>127.0.0.1:37051']=dropped
		['127.0.0.1:40102>127.0.0.1:6560']=dropped
		['10.0.1.12:40103>10.0.1.12:37052']=open
		['10.66.0.2:40104>10.0.1.12:6560']=open
		['127.0.0.1:40105>127.0.0.1:40106']=open # other ports are not touched
	)
	# shellcheck disable=SC2016 # expanded by the inner sh
	run unshare -rn sh -c 'ip link set lo up && ip addr add 10.0.1.12/24 dev lo && ip addr add 10.66.0.2/32 dev lo &&
		nft -f "$1" && shift && exec python3 -I "$@"' nftprobe "$rendered" "$T/nftprobe.py" "${!cases[@]}"
	if ((RC != 0)); then
		bad "nft behaviour probe ran (exit $RC)" "$OUT"
		return
	fi
	for spec in "${!cases[@]}"; do
		want=${cases[$spec]}
		if grep -qxF -- "$spec $want" <<<"$OUT"; then
			ok "nft: $spec is $want"
		else
			bad "nft: $spec should be $want" "$OUT"
		fi
	done
}

# ---------------------------------------------------------------------------------------------
# redirect.sh

block_lines_with() { grep -cE "^$1 [a-z0-9.-]+$" "$T/hosts" || true; }

test_redirect() {
	local r=$REPO/tools/redirect.sh sum addr variant
	printf '\n## redirect.sh\n'
	expect_rc 0 "status on a clean file" "$r" status --offline
	expect_out 'redirect: +OFF' "status reports OFF"
	expect_rc 2 "no command is a usage error" "$r"

	expect_rc 0 "on --dry-run" "$r" on --dry-run
	expect_out '^\+# BEGIN trv-redirect' "dry run shows the block being added"
	check "dry run wrote nothing" cmp -s "$T/hosts" "$T/hosts.orig"
	check "dry run made no backup" test ! -e "$T/hosts.trv.bak"

	expect_rc 0 "on (default 127.0.0.1)" "$r" on
	check "13 names now map to 127.0.0.1" test "$(block_lines_with '127\.0\.0\.1')" -eq 13
	check "backup holds the original" cmp -s "$T/hosts.trv.bak" "$T/hosts.orig"
	sum=$(sha256sum <"$T/hosts")
	expect_rc 0 "on again is idempotent" "$r" on
	expect_out 'already' "second on reports no change"
	check "second on left the file byte-identical" test "$(sha256sum <"$T/hosts")" == "$sum"

	expect_rc 0 "on 10.0.1.12 replaces the address" "$r" on 10.0.1.12
	check "13 names now map to 10.0.1.12" test "$(block_lines_with '10\.0\.1\.12')" -eq 13
	check "still exactly one BEGIN marker" test "$(grep -c '^# BEGIN trv-redirect$' "$T/hosts")" -eq 1
	check "backup still holds the original" cmp -s "$T/hosts.trv.bak" "$T/hosts.orig"

	expect_rc 0 "status shows ON" "$r" status
	expect_out 'redirect: +ON' "status reports ON"
	expect_out 'ams-c12-b01\.ams\.triongames\.com +10\.0\.1\.12 +51\.77\.91\.76' "status shows hosts-file and resolver answers"
	expect_out 'Proton sees all 13' "status verdict: all names redirected"

	expect_rc 0 "off --dry-run" "$r" off --dry-run
	expect_out '^-# BEGIN trv-redirect' "dry run shows the block being removed"
	check "off --dry-run wrote nothing" test "$(block_lines_with '10\.0\.1\.12')" -eq 13
	expect_rc 0 "off" "$r" off
	check "off restores the original byte for byte" cmp -s "$T/hosts" "$T/hosts.orig"
	expect_rc 0 "off again" "$r" off
	expect_out 'already off' "second off reports no change"

	for addr in 256.1.1.1 01.2.3.4 0.0.0.0 224.0.0.1 1.2.3 abc 10.0.0.1/24; do
		expect_rc 2 "on rejects $addr" "$r" on "$addr"
	done
	check "rejected addresses wrote nothing" cmp -s "$T/hosts" "$T/hosts.orig"

	# Malformed markers: on, off and status refuse with status 3 and write nothing.
	for variant in duplicate-begin end-before-begin begin-only end-only foreign-line marker-like; do
		cp "$T/hosts.orig" "$T/hosts"
		case $variant in
		duplicate-begin) printf '# BEGIN trv-redirect\n# BEGIN trv-redirect\n127.0.0.1 ams-c12-b01.ams.triongames.com\n# END trv-redirect\n' >>"$T/hosts" ;;
		end-before-begin) printf '# END trv-redirect\n# BEGIN trv-redirect\n' >>"$T/hosts" ;;
		begin-only) printf '# BEGIN trv-redirect\n127.0.0.1 ams-c12-b01.ams.triongames.com\n' >>"$T/hosts" ;;
		end-only) printf '# END trv-redirect\n' >>"$T/hosts" ;;
		foreign-line) printf '# BEGIN trv-redirect\n127.0.0.1 example.org\n# END trv-redirect\n' >>"$T/hosts" ;;
		marker-like) printf ' # BEGIN trv-redirect\n' >>"$T/hosts" ;;
		esac
		cp "$T/hosts" "$T/hosts.malformed"
		expect_rc 3 "on refuses ($variant)" "$r" on
		expect_rc 3 "off refuses ($variant)" "$r" off
		expect_rc 3 "status flags ($variant)" "$r" status --offline
		check "nothing written ($variant)" cmp -s "$T/hosts" "$T/hosts.malformed"
	done

	# A managed name mapped outside the block.
	cp "$T/hosts.orig" "$T/hosts"
	printf '1.2.3.4 ams-c12-b01.ams.triongames.com\n' >>"$T/hosts"
	expect_rc 0 "status with a stray entry" "$r" status --offline
	expect_out 'PARTIAL' "status reports a partial redirection"
	expect_rc 4 "off exits 4 while a name is still mapped" "$r" off

	# No trailing newline: the block still starts on a line of its own.
	printf '127.0.0.1 localhost' >"$T/hosts"
	expect_rc 0 "on with a file lacking a final newline" "$r" on
	check "BEGIN marker is on line 2" test "$(sed -n 2p "$T/hosts")" == '# BEGIN trv-redirect'
	expect_rc 0 "off again" "$r" off
	check "only the original line is left" test "$(cat "$T/hosts")" == '127.0.0.1 localhost'

	# An older block that lacks names is refreshed by on.
	cp "$T/hosts.orig" "$T/hosts"
	printf '# BEGIN trv-redirect\n127.0.0.1 ams-c12-b01.ams.triongames.com\n# END trv-redirect\n' >>"$T/hosts"
	expect_rc 0 "status on an incomplete block" "$r" status --offline
	expect_out 'does not map' "status lists the missing names"
	expect_rc 0 "on refreshes an incomplete block" "$r" on
	check "refreshed block maps all 13 names" test "$(block_lines_with '127\.0\.0\.1')" -eq 13
	expect_rc 0 "off" "$r" off

	# A write that breaks off (disk full): the exact previous content is kept for a restore.
	local mode snap
	for mode in fail short; do
		cp "$T/hosts.orig" "$T/hosts"
		expect_rc 1 "on reports a broken write ($mode)" env PATH="$T/badbin:$PATH" FAKE_TEE_MODE=$mode "$r" on
		expect_out 'previous content is in .*restore it with' "a broken write points at the kept snapshot ($mode)"
		snap=$(grep -oE '[^ ]+/orig' <<<"$OUT" | head -n 1) || snap=''
		check "the kept snapshot holds the previous content ($mode)" cmp -s -- "${snap:-/nonexistent}" "$T/hosts.orig"
		if [[ -n $snap && -f $snap ]]; then
			rm -rf -- "$(dirname -- "$snap")"
		fi
	done
	cp "$T/hosts.orig" "$T/hosts"
	expect_rc 0 "on after a broken write" "$r" on
	expect_rc 0 "off after a broken write" "$r" off
	check "redirect.sh leaves no snapshot behind after normal runs" test -z "$(ls -A "$T/tmp")"
	check "redirect.sh never called sudo for a test file" bash -c "! grep -q '^sudo' '$FAKE_LOG'"
	cp "$T/hosts.orig" "$T/hosts"
}

# ---------------------------------------------------------------------------------------------
# tp_mask (tools/trv-common.sh): what launcher summaries and capture marks may keep.

test_mask() {
	printf '\n## masking\n'
	# shellcheck disable=SC2016 # expanded by the inner bash
	run bash -c 'set -euo pipefail; source "$1"; tp_mask' mask "$REPO/tools/trv-common.sh" <<'EOF'
id 0123456789abcdefGHIJKLMNOPQRSTUVWXYZ end
login username=player.two%40example.org&x=1
plain player.three%40EXAMPLE.org here
accountId=4242 user = someone
odd: account: banned message
Address = ams-c12-b01.ams.triongames.com:6560|ams-c12-b02.ams.triongames.com:6560
at 2026-10-18T14:34:47Z from 51.77.91.76:6560 hex 0123456789abcdef0123 build 103-455
EOF
	if ((RC != 0)); then
		bad "tp_mask ran (exit $RC)" "$OUT"
		return
	fi
	expect_not_out 'GHIJ|WXYZ' "a token that starts with 16 hex digits is masked whole"
	expect_not_out 'player\.(two|three)|%40' "URL-encoded emails are masked"
	expect_not_out '4242|someone' "account and user values are masked"
	expect_out '^odd: account: banned message$' "prose in a mark keeps its words"
	expect_out '^Address = ams-c12-b01\.ams\.triongames\.com:6560\|ams-c12-b02\.ams\.triongames\.com:6560$' "AuthServer addresses keep their shape"
	expect_out '^at 2026-10-18T14:34:47Z from 51\.77\.91\.76:6560 hex <hex> build 103-455$' "timestamps, IPs and ports keep their shape"
}

# ---------------------------------------------------------------------------------------------
# launcher-log-summary.sh

test_summary() {
	local s=$REPO/tools/launcher-log-summary.sh log=$T/steamapps/common/Trove/Logs/GlyphClient.0.log
	printf '\n## launcher-log-summary.sh\n'
	{
		printf '[2026-10-18T14:34:40Z] Starting the launcher\n'
		printf '[2026-10-18T14:34:46Z] Host trove-update.dyn.triongames.com resolves to 2.21.33.123\r\n'
		printf '[2026-10-18T14:34:47Z] Getting auth token\n'
		printf '[2026-10-18T14:34:47Z] Auth token received with result Success, expiration Tue Oct 20 14:34:47 2026 GMT\n'
		printf '[2026-10-18T14:34:47Z] Account player.one@example.com id 123456789 logged in\n'
		printf '[2026-10-18T14:35:07Z] Executable: S:\\steamapps\\common\\TRV\\Games\\TRV\\Live\\xldr_Trove_GL_loader_x64.exe\n'
		printf '[2026-10-18T14:35:07Z] Arguments: trove_x64.exe -k 00000000000004d8:00000000000004dc:7342 -C "[AuthServer] Address = ams-c12-b01.ams.triongames.com:6560|ams-c12-b02.ams.triongames.com:6560"\n'
		printf '[2026-10-18T14:35:08Z] Downloading https://cdn.example.net/file?token=abcdef0123456789abcdef&x=1\n'
		printf '[2026-10-18T14:36:00Z] Host auth.trionworlds.com resolves to 23.38.108.134\n'
		printf '[2026-10-18T14:36:01Z] Arguments: trove_x64.exe -k {credentials}:{glyphpid} ticket=QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo1234 user=player.one@example.com id=987654321 session: s3cr3tvalue\n'
	} >"$log"
	expect_rc 0 "summary of a synthetic launcher log" "$s" "$log"
	check "7 lines kept" test "$(grep -c . <<<"$OUT")" -eq 8 # 7 lines + the count on stderr
	expect_not_out '@' "no email survives"
	expect_not_out '123456789|987654321' "no account-id-like numbers survive"
	expect_not_out '04d8|04dc|7342' "the -k value is gone"
	expect_not_out 'QUJDREVG|s3cr3t|abcdef0123' "tickets, session values and query tokens are gone"
	expect_not_out 'Starting the launcher|Downloading' "unrelated lines are dropped"
	expect_out '-k <masked> -C "\[AuthServer\] Address = ams-c12-b01\.ams\.triongames\.com:6560\|' "AuthServer list kept, -k masked"
	expect_out 'expiration Tue Oct 20 14:34:47 2026 GMT' "token expiry kept"
	expect_out 'xldr_Trove_GL_loader_x64\.exe' "executable path kept"
	expect_out 'resolves to 2\.21\.33\.123$' "resolution lines kept, CR stripped"
	expect_rc 0 "--since keeps the window only" "$s" --since 2026-10-18T14:35:00Z "$log"
	check "--since: 4 lines" test "$(grep -c '^\[' <<<"$OUT")" -eq 4
	expect_rc 0 "--until with fractional seconds" "$s" --until 2026-10-18T14:34:59.500Z "$log"
	check "--until: 3 lines" test "$(grep -c '^\[' <<<"$OUT")" -eq 3
	expect_rc 2 "--since rejects a non-UTC time" "$s" --since 2026-10-18 "$log"
	expect_rc 1 "a missing log is an error" "$s" "$T/nope.log"
}

# ---------------------------------------------------------------------------------------------
# capture.sh

# A key of a session's state file (empty when missing, so a failed start is reported, not fatal).
state_of() { awk -F= -v k="$2" '$1 == k { sub(/^[^=]*=/, ""); print }' "$1/state" 2>/dev/null || true; }
session_dirs() { find "$T/trvcap" -mindepth 1 -maxdepth 1 -type d -name "*_$1" 2>/dev/null; }
# need_session PURPOSE: set the caller's dir and session to the session started for PURPOSE, or
# report that there is none, so the caller skips its remaining checks instead of aborting the suite.
need_session() {
	dir=$(session_dirs "$1")
	session=${dir##*/}
	if [[ -z $dir || ! -d $dir || $dir == *$'\n'* ]]; then
		bad "exactly one session directory for '$1' (later checks of it skipped)"
		return 1
	fi
}

meta_check() { # META PY-ASSERTIONS
	if have python3 && python3 -I -c 'import yaml' 2>/dev/null; then
		expect_rc 0 "$3" python3 -I -c "
import sys, yaml
d = yaml.safe_load(open(sys.argv[1]))
$2
" "$1"
	else
		skip "$3 (PyYAML not available)"
	fi
}

test_capture() {
	local c=$REPO/tools/capture.sh dir session exe sums tpid i
	printf '\n## capture.sh\n'
	expect_rc 2 "start without a purpose" "$c" start
	expect_rc 2 "start with an invalid purpose" "$c" start 'S1!'
	expect_rc 1 "mark without an active session" "$c" mark "hello"
	expect_rc 1 "stop without an active session" "$c" stop
	expect_rc 0 "status without sessions" "$c" status
	expect_out 'captures: +none' "status reports no captures"

	: >"$FAKE_LOG"
	expect_rc 0 "start --dry-run" "$c" start s1 --dry-run
	expect_out 'dry run: nothing created' "dry run says so"
	expect_out 'manifest_version: "STABLE-TEST-1-A-1"' "dry run shows the build from manifest.txt"
	check "dry run created nothing" test ! -e "$T/trvcap"
	check "dry run ran neither sudo nor tcpdump (not even --version)" bash -c "! grep -qE '^sudo|^tcpdump' '$FAKE_LOG'"
	check "dry run sent no resolver lookups" bash -c "! grep -q '^getent' '$FAKE_LOG'"

	"$REPO/tools/redirect.sh" on >/dev/null
	expect_rc 1 "start --dry-run refuses while redirection is on" "$c" start s1 --dry-run
	expect_out 'redirect block is active' "refusal names the redirect block"
	expect_rc 0 "start --dry-run --allow-redirect" "$c" start s1 --dry-run --allow-redirect
	expect_out 'redirect_at_start: "on \(127\.0\.0\.1\), allowed by --allow-redirect"' "meta preview records the allowed redirect"
	"$REPO/tools/redirect.sh" off >/dev/null

	set_dns 127.0.0.1
	expect_rc 1 "start refuses when DNS answers a local address" "$c" start t0
	expect_out 'resolves to 127\.0\.0\.1' "refusal names the local answer"
	check "refused start left no session" test -z "$(session_dirs t0)"
	set_dns 198.18.0.7
	expect_rc 1 "start refuses a proxy's fake-ip answer" "$c" start t0
	expect_out 'resolves to 198\.18\.0\.7' "refusal names the fake-ip answer"
	set_dns 51.77.91.76

	expect_rc 1 "start fails cleanly when sudo needs a password" env FAKE_SUDO_DENY=1 "$c" start t0
	expect_out 'a password is required' "the sudo message is shown"
	check "failed start removed its session directory" test -z "$(session_dirs t0)"
	check "failed start left no active pointer" test ! -e "$T/trvcap/active"

	# A full session with the fakes.
	expect_rc 0 "start t1" "$c" start t1
	need_session t1 || return 0
	check "session directory is 0700" test "$(stat -c %a "$dir")" == 700
	check "raw.pcap exists" test -s "$dir/raw.pcap"
	check "state says running" test "$(state_of "$dir" status)" == running
	check "active pointer names the session" test "$(cat "$T/trvcap/active")" == "$session"
	check "markers.tsv starts with 'capture started'" grep -qP '^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z\tcapture started \(t1\)$' "$dir/markers.tsv"
	sums=''
	for exe in Trove_x64.exe Trove.exe xldr_Trove_GL_loader_x64.exe; do
		sums+="assert d['install']['sha256']['$exe'] == '$(sha256sum <"$INST/$exe" | cut -d' ' -f1)'"$'\n'
	done
	meta_check "$dir/meta.yaml" "assert d['purpose'] == 't1' and d['session'] == '$session'
assert d['install']['manifest_version'] == 'STABLE-TEST-1-A-1'
assert d['xigncode_log']['bytes_at_start'] == 1000
assert d['redirect_at_start'] == 'off' and d['tools']['proton_prefix'] == 'test-proton'
assert 'stop' not in d
$sums" "meta.yaml after start"
	expect_rc 1 "a second start is refused while one is active" "$c" start t9
	expect_out 'still active' "refusal names the active session"

	expect_rc 0 "mark" "$c" mark "login screen"
	check "mark appended <UTC>\\t<text>" grep -qP '^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z\tlogin screen$' "$dir/markers.tsv"
	expect_rc 0 "mark with personal data" "$c" mark "user player.one@example.com id 123456789"
	expect_out 'masked' "mark warns that it masked the text"
	check "markers.tsv holds no email or id" bash -c "! grep -qE '@|123456789' '$dir/markers.tsv'"
	expect_rc 0 "mark with tabs and newlines" "$c" mark $'two\tparts\nline'
	check "control characters became spaces" grep -qP '\ttwo parts line$' "$dir/markers.tsv"

	# S1's hold: 30 minutes in the hub from the hub mark, shown by status, before any portal.
	expect_rc 0 "status before the hub mark" "$c" status
	expect_not_out 'since hub|hold end' "status shows no hold before the hub mark"
	expect_rc 0 "mark hub again (no hub mark yet)" "$c" mark "hub again"
	expect_rc 0 "status after a hub again mark alone" "$c" status
	expect_not_out 'since hub' "hub again alone is not taken for the hub mark"
	expect_rc 0 "mark hub with a detail" "$c" mark "hub: loading"
	expect_rc 0 "mark hub" "$c" mark "hub"
	expect_not_out 'warning' "the hub mark does not warn"
	expect_rc 0 "status after the hub mark" "$c" status
	expect_out '^  since hub 00:00:0[0-9]: stay in the hub, take no portal, until 00:30:00 \(then mark "hold end"\)$' "status shows the time since the hub mark"
	expect_rc 0 "mark hold end too early" "$c" mark "hold end"
	expect_out 'warning: only 00:00:0[0-9] since the hub mark: S1 needs 00:30:00 in the hub; stay in the hub, take no portal, and mark "hold end" again once tools/capture.sh status shows 00:30:00 or more' "an early hold end warns"
	expect_rc 0 "status after an early hold end" "$c" status
	expect_out '^  since hub 00:00:0[0-9]: stay in the hub' "status still counts the hold after an early hold end"
	# The same session 31 minutes on: the marks moved back in time, the early hold end 2 minutes
	# after the hub mark.
	python3 -I - "$dir/markers.tsv" <<'EOF'
import datetime, sys
path = sys.argv[1]
now = datetime.datetime.now(datetime.timezone.utc)
at = lambda minutes: (now - datetime.timedelta(minutes=minutes)).strftime("%Y-%m-%dT%H:%M:%S.000Z")
moved = {"hub": at(31), "hold end": at(29)}
out = []
for line in open(path).read().splitlines():
    ts, _, label = line.partition("\t")
    out.append(f"{moved[label]}\t{label}" if label in moved else line)
open(path, "w").write("\n".join(out) + "\n")
EOF
	expect_rc 0 "status 31 minutes after the hub mark" "$c" status
	expect_out '^  since hub 00:31:[0-9][0-9]: 00:30:00 in the hub reached; mark "hold end" before any portal$' "status says the 30 minutes are reached"
	expect_rc 0 "mark hold end after 31 minutes" "$c" mark "hold end"
	expect_not_out 'warning' "a hold end after 30 minutes does not warn"
	expect_rc 0 "status after the hold end" "$c" status
	expect_out '^  hold end 00:31:[0-9][0-9] after the hub mark$' "status shows how long the hold was"
	expect_not_out 'since hub' "status stops counting after the hold end"
	expect_rc 0 "mark hub again" "$c" mark "hub again"
	expect_rc 0 "status after the hub again mark" "$c" status
	expect_out '^  hold end 00:31:[0-9][0-9] after the hub mark$' "hub again is not taken for the hub mark"

	head -c 500 /dev/zero >>"$INST/XIGNCODE/Client/1__live/xigncode.log"
	sleep 2.5
	check "ss.log exists" test -e "$dir/ss.log"
	expect_rc 0 "status during the capture" "$c" status
	expect_out "active: +$session" "status shows the active session"
	expect_out 'tcpdump +running' "status sees tcpdump running"
	expect_out 'sampler +running' "status sees the sampler running"

	tpid=$(state_of "$dir" tcpdump_pid)
	expect_rc 0 "stop" "$c" stop
	expect_out 'endpoints --pcap raw\.pcap --ss-log ss\.log --out endpoints\.md' "stop prints the endpoints command"
	expect_out 'extract --pcap raw\.pcap --meta meta\.yaml --markers markers\.tsv --out session\.jsonl' "stop prints the extract command"
	expect_out "redact session\\.jsonl --out $session\\.redacted\\.session\\.jsonl" "stop prints the redact command"
	expect_out "decode $session\\.redacted\\.session\\.jsonl --type AUTH_LOGIN --type WORLD_HANDSHAKE --type WORLD_LOGIN\$" "stop prints the decode of the login messages (redacted file)"
	expect_out "^  $T/bin/fake-trvcap endpoints " "stop prints the trvcap it found (TRVCAP)"
	expect_out 'extract ends with "=> FAIL" \(exit status 4\)' "stop explains extract's exit status 4"
	expect_out 'redact says "post-scan failed" \(exit status 3\)' "stop explains redact's exit status 3"
	expect_out '^Then check the redaction, note the S1 results' "stop prints the purge after the processing, as the runbook orders it"
	expect_out 'tmpfs +[0-9.]+ ?[KMGT]?i?B free for processing' "stop reports the space left for processing"
	expect_out '48 h' "stop prints the 48 h reminder"
	check "tcpdump is gone" test ! -e "/proc/$tpid"
	check "sampler is gone" test ! -e "/proc/$(state_of "$dir" sampler_pid)"
	check "state says stopped" test "$(state_of "$dir" status)" == stopped
	check "active pointer removed" test ! -e "$T/trvcap/active"
	check "markers.tsv ends with 'capture stopped'" bash -c "tail -n 1 '$dir/markers.tsv' | grep -qP '\tcapture stopped$'"
	meta_check "$dir/meta.yaml" "s = d['stop']
assert s['stopped_by'] == 'stop' and s['linktype'] == 'LINUX_SLL2'
assert isinstance(s['packets_captured'], int) and s['packets_captured'] > 0
assert s['packets_dropped_by_kernel'] == 0
assert s['xigncode_log']['bytes_at_end'] == 1500 and s['xigncode_log']['bytes_delta'] == 500
assert s['pcap_bytes'] >= 24 and s['markers'] >= 5" "meta.yaml after stop"

	expect_rc 1 "purge refuses without a redacted output" "$c" purge
	expect_out 'no redacted output' "refusal explains why"
	check "raw.pcap survived the refused purge" test -e "$dir/raw.pcap"
	session_file "$dir/session.jsonl" unredacted
	session_file "$dir/$session.redacted.session.jsonl" redacted
	printf '# endpoints\n' >"$dir/endpoints.md"
	expect_rc 0 "purge" "$c" purge
	check "raw.pcap, ss.log and session.jsonl are gone" bash -c "! ls '$dir/raw.pcap' '$dir/ss.log' '$dir/session.jsonl' 2>/dev/null"
	check "meta.yaml, markers.tsv, endpoints.md and the redacted session are kept" \
		test -s "$dir/meta.yaml" -a -s "$dir/markers.tsv" -a -s "$dir/endpoints.md" -a -s "$dir/$session.redacted.session.jsonl"
	meta_check "$dir/meta.yaml" "p = d['purges']
assert len(p) == 1 and p[0]['forced'] is False
assert sorted(p[0]['files']) == ['raw.pcap', 'session.jsonl', 'ss.log']" "meta.yaml records the purge"
	expect_rc 0 "purge again" "$c" purge
	expect_out 'no raw data left' "nothing left to purge"

	# tcpdump dies mid-session: the sampler notices, status and stop report it, purge --force works.
	expect_rc 0 "start t2" "$c" start t2
	need_session t2 || return 0
	kill -KILL "$(state_of "$dir" tcpdump_pid)" 2>/dev/null || true
	for ((i = 0; i < 40; i++)); do
		[[ -s $dir/watchdog ]] && break
		sleep 0.5
	done
	check "the sampler noticed that tcpdump died" test -s "$dir/watchdog"
	expect_rc 0 "status after tcpdump died" "$c" status
	expect_out 'tcpdump +NOT RUNNING' "status reports tcpdump not running"
	expect_out "raw data: +$session" "status lists the raw data"
	expect_rc 0 "stop after tcpdump died" "$c" stop
	meta_check "$dir/meta.yaml" "assert 'no longer running' in d['stop']['stopped_by']" "meta.yaml records why the capture ended"
	expect_rc 1 "purge of an unknown session" "$c" purge 20990101T000000Z_nope
	expect_rc 0 "purge --force without a redacted output" "$c" purge --force "$session"
	meta_check "$dir/meta.yaml" "assert d['purges'][0]['forced'] is True" "meta.yaml records the forced purge"
	expect_rc 0 "purge --all with nothing left" "$c" purge --all
	expect_rc 0 "status at the end" "$c" status
	expect_out 'raw data: +none' "no raw data left anywhere"
}

# fake_session NAME AGE_HOURS: a stopped session holding raw data, started AGE_HOURS ago.
fake_session() {
	local d=$T/trvcap/$1
	mkdir -m 0700 -- "$d"
	printf 'schema: "trv-capture-meta/1"\nsession: "%s"\n' "$1" >"$d/meta.yaml"
	printf 'raw' >"$d/raw.pcap"
	printf 'ss' >"$d/ss.log"
	printf '%s\tcapture started (x)\n' "$(date -u +%Y-%m-%dT%H:%M:%S.000Z)" >"$d/markers.tsv"
	printf 'session=%s\nstarted_epoch=%s\nstatus=stopped\n' "$1" "$(($(date +%s) - $2 * 3600))" >"$d/state"
	printf '%s\n' "$d"
}

test_capture_edges() {
	local c=$REPO/tools/capture.sh d1 d2 dir session tpid hours
	printf '\n## capture.sh edge cases\n'

	# The watchdog limit stays far below the 48 h rule.
	for hours in 0 21 99 abc; do
		expect_rc 2 "start refuses TRVCAP_MAX_HOURS=$hours" env TRVCAP_MAX_HOURS=$hours "$c" start t0 --dry-run
	done
	expect_rc 0 "start accepts TRVCAP_MAX_HOURS=20" env TRVCAP_MAX_HOURS=20 "$c" start t0 --dry-run
	expect_out 'watchdog_max_hours: 20' "the limit is recorded in meta.yaml"

	# Unsafe capture roots are refused before anything is created.
	if [[ $(stat -f -c %T "$REPO/tools") != tmpfs ]]; then
		expect_rc 1 "start refuses a capture root that is not on a tmpfs" env TRVCAP_ROOT="$REPO/tools/.selftest-trvcap" "$c" start t0 --dry-run
		expect_out 'not tmpfs' "the refusal names the filesystem"
		check "nothing was created outside the tmpfs" test ! -e "$REPO/tools/.selftest-trvcap"
	else
		skip "non-tmpfs capture root (the repository itself is on a tmpfs)"
	fi
	mkdir -p "$T/looseroot/trvcap"
	chmod 0755 "$T/looseroot/trvcap"
	expect_rc 1 "status refuses a capture root with mode 0755" env TRVCAP_ROOT="$T/looseroot/trvcap" "$c" status
	expect_out 'mode 0700' "the refusal names the mode"

	# The 24 h warning and the 48 h error.
	d1=$(fake_session 20261001T000000Z_aged49 49)
	d2=$(fake_session 20261002T000000Z_aged25 25)
	expect_rc 0 "status with aged raw data" "$c" status
	expect_out '20261001T000000Z_aged49 age [0-9:]+ .*OLDER THAN 48 h' "status flags raw data older than 48 h"
	expect_out '20261002T000000Z_aged25 age [0-9:]+ .*older than 24 h' "status warns about raw data older than 24 h"

	# purge deletes a file shred cannot open, and never reports a file it could not delete as purged.
	session_file "$d1/x.redacted.session.jsonl" redacted
	chmod 000 "$d1/raw.pcap"
	expect_rc 0 "purge deletes a raw file that shred cannot open" "$c" purge 20261001T000000Z_aged49
	check "the unreadable raw.pcap is gone" test ! -e "$d1/raw.pcap"
	meta_check "$d1/meta.yaml" "assert sorted(d['purges'][0]['files']) == ['raw.pcap', 'ss.log']" "meta.yaml records both deleted files"
	session_file "$d2/x.redacted.session.jsonl" redacted
	chmod 0500 "$d2"
	expect_rc 1 "purge fails when raw files cannot be deleted" "$c" purge 20261002T000000Z_aged25
	chmod 0700 "$d2"
	expect_out 'could NOT delete raw\.pcap ss\.log' "purge names the files it could not delete"
	expect_not_out 'purged' "purge does not claim success"
	check "the raw file is still listed, not silently dropped" test -e "$d2/raw.pcap"
	meta_check "$d2/meta.yaml" "assert 'purges' not in d" "meta.yaml records no purge that did not happen"
	expect_rc 0 "purge succeeds once the files can be deleted" "$c" purge 20261002T000000Z_aged25
	check "raw data of the aged sessions is gone" test ! -e "$d2/raw.pcap" -a ! -e "$d2/ss.log"

	# A tcpdump that ignores SIGINT and SIGTERM: stop must not report a stopped capture.
	expect_rc 0 "start t5 (tcpdump ignores signals)" env FAKE_TCPDUMP_STUBBORN=1 "$c" start t5
	need_session t5 || return 0
	tpid=$(state_of "$dir" tcpdump_pid)
	expect_rc 1 "stop fails while tcpdump keeps running" "$c" stop
	expect_out 'still running' "stop says tcpdump is still running"
	check "the session stays active" test "$(cat "$T/trvcap/active" 2>/dev/null)" == "$session"
	check "its state still says running" test "$(state_of "$dir" status)" == running
	kill -KILL "$tpid" 2>/dev/null || true
	expect_rc 0 "stop succeeds once tcpdump is gone" "$c" stop
	check "state says stopped after the second stop" test "$(state_of "$dir" status)" == stopped
	expect_rc 0 "purge --force t5" "$c" purge --force "$session"

	# A suspended tcpdump: status says so, and stop resumes it so SIGINT can end it cleanly.
	expect_rc 0 "start t6" "$c" start t6
	need_session t6 || return 0
	tpid=$(state_of "$dir" tcpdump_pid)
	kill -STOP "$tpid" 2>/dev/null || true
	expect_rc 0 "status with a suspended tcpdump" "$c" status
	expect_out 'tcpdump +SUSPENDED' "status reports the suspension"
	expect_rc 0 "stop ends a suspended tcpdump" "$c" stop
	check "the suspended tcpdump is gone" bash -c "! kill -0 $tpid 2>/dev/null || grep -q '^State:.*Z' /proc/$tpid/status"
	meta_check "$dir/meta.yaml" "assert d['stop']['stopped_by'] == 'stop' and d['stop']['linktype'] == 'LINUX_SLL2'" "meta.yaml of the resumed capture is complete"
	expect_rc 0 "purge --force t6" "$c" purge --force "$session"

	expect_rc 0 "status after the edge cases" "$c" status
	expect_out 'raw data: +none' "no raw data left after the edge cases"
	check "only fake sudo calls were made" bash -c "! grep '^sudo' '$FAKE_LOG' | grep -vE '^sudo (-n -v|-v|-n -- $T/bin/tcpdump -i any -s0 -U -Z [^ ]+ -w $T/trvcap/[^ ]+/raw\\.pcap)$'"
	check "no capture process is left" bash -c "! pgrep -f -- '$T/(bin|trvcap)' >/dev/null"
}

# The glue between capture.sh, trvcap and the runbook: what start requires before a capture,
# and which files purge and status treat as raw data.
test_capture_glue() {
	local c=$REPO/tools/capture.sh copy d holder writer pid i
	local -a nofind=(env -u TRVCAP -u CARGO_TARGET_DIR PATH="$T/bin:/usr/bin:/bin")
	printf '\n## capture.sh, trvcap and the protocol profiles\n'

	expect_rc 0 "start --dry-run with trvcap and a profile" "$c" start t0 --dry-run
	expect_out 'protocol profile: +STABLE-TEST-1-A-1 ' "the dry run names the protocol profile of the client"
	expect_out "trvcap: +$T/bin/fake-trvcap \\(from TRVCAP\\)" "the dry run names the trvcap stop will print"

	# A patched client: no profile lists its Trove_x64.exe, so trvcap could not decrypt it.
	mkdir -p "$T/noprofile/profiles"
	expect_rc 1 "start refuses a client no protocol profile lists" env TRV_PROTOCOL_DIR="$T/noprofile" "$c" start t0 --dry-run
	expect_out 'no protocol profile in .* lists this Trove_x64\.exe' "the refusal says why"
	mkdir -p "$T/otherprofile/profiles"
	sed 's/^manifest_version: .*/manifest_version: STABLE-OTHER-9-A-9/' "$T/protocol/profiles/STABLE-TEST-1-A-1.yaml" >"$T/otherprofile/profiles/STABLE-OTHER-9-A-9.yaml"
	expect_rc 0 "start accepts a profile that lists the exe under another manifest version" env TRV_PROTOCOL_DIR="$T/otherprofile" "$c" start t0 --dry-run
	expect_out 'manifest\.txt names STABLE-TEST-1-A-1, but the profile' "with a warning"

	# Where trvcap is found. A copy of the tools stands for a checkout without target/.
	copy=$T/repo
	mkdir -p "$copy"
	cp -a "$REPO/tools" "$REPO/dns" "$copy/"
	expect_rc 1 "start refuses when trvcap is not built" "${nofind[@]}" "$copy/tools/capture.sh" start t0 --dry-run
	expect_out "trvcap is not built: run 'cargo build --release -p libretrv-tools'" "the refusal says how to build it"
	check "the refused start created nothing" test -z "$(session_dirs t0)"
	expect_rc 1 "start refuses a TRVCAP that is not an executable file" env TRVCAP="$T/nope" "$c" start t0 --dry-run
	expect_out 'TRVCAP=.*/nope is not an executable file' "the refusal names TRVCAP"
	mkdir -p "$copy/target/debug" "$copy/target/release" "$T/ctd/release"
	cp "$T/bin/fake-trvcap" "$copy/target/debug/trvcap"
	expect_rc 0 "start accepts a debug build" "${nofind[@]}" "$copy/tools/capture.sh" start t0 --dry-run
	expect_out 'only a debug build of trvcap was found' "with a warning that it is slow"
	expect_out "trvcap: +$copy/target/debug/trvcap \\(debug build" "the dry run names the debug build"
	cp "$T/bin/fake-trvcap" "$copy/target/release/trvcap"
	printf '%s: %s\n' "$copy/target/release/trvcap" "$copy/tools/capture.sh" >"$copy/target/release/trvcap.d"
	touch -d '1 hour ago' "$copy/target/release/trvcap"
	# cp -a kept the source's own time, which may be older than that.
	touch "$copy/tools/capture.sh"
	expect_rc 0 "start accepts a stale release build" "${nofind[@]}" "$copy/tools/capture.sh" start t0 --dry-run
	expect_out "trvcap: +$copy/target/release/trvcap \\(release build\\)" "the release build comes before the debug one"
	expect_out 'is older than tools/capture\.sh: rebuild it \(cargo build --release -p libretrv-tools\)' "with a warning naming the newer source"
	touch "$copy/target/release/trvcap"
	expect_rc 0 "start --dry-run with an up-to-date release build" "${nofind[@]}" "$copy/tools/capture.sh" start t0 --dry-run
	expect_not_out 'is older than' "no staleness warning for an up-to-date build"
	cp "$T/bin/fake-trvcap" "$T/ctd/release/trvcap"
	expect_rc 0 "start --dry-run with CARGO_TARGET_DIR" env -u TRVCAP CARGO_TARGET_DIR="$T/ctd" PATH="$T/bin:/usr/bin:/bin" "$copy/tools/capture.sh" start t0 --dry-run
	expect_out "trvcap: +$T/ctd/release/trvcap \\(release build\\)" "CARGO_TARGET_DIR's release build comes first"

	# The "Glyph or TRV is running" warning names what matched (whole command lines are searched).
	(exec -a fake-Trove_x64.exe sleep 20) &
	pid=$!
	sleep 0.3
	expect_rc 0 "start --dry-run while a process names Trove_x64.exe" "$c" start t0 --dry-run
	# The warning names three at most, so a real Glyph or TRV on this host can crowd ours out.
	if (($(pgrep -ifc -- 'GlyphClient|Trove_x64\.exe|xldr_TRV') <= 3)); then
		expect_out "Glyph or TRV seems to be running \\(.*pid $pid sleep" "the warning names the process by id and name only"
	else
		skip "the warning names the process by id and name only (Glyph or TRV runs on this host)"
	fi
	kill "$pid" 2>/dev/null || true
	wait "$pid" 2>/dev/null || true

	# Raw data goes by content, not by name: trvcap can write an unredacted session under any name.
	d=$(fake_session 20261003T000000Z_named 1)
	session_file "$d/s1.session.jsonl" unredacted
	printf 'not a session\n' >"$d/notes.redacted.txt"
	printf 'partial' >"$d/.trvcap-4242-17.tmp"
	expect_rc 0 "status with raw data under other names" "$c" status
	expect_out '20261003T000000Z_named age [0-9:]+ \[raw\.pcap ss\.log s1\.session\.jsonl \.trvcap-4242-17\.tmp\]' "status lists every raw file, an unredacted session under another name and trvcap's temporary file included"
	expect_rc 1 "purge refuses: neither an unredacted *.session.jsonl nor *.redacted.txt is a redacted output" "$c" purge 20261003T000000Z_named
	expect_out 'no redacted output yet' "the refusal says why"
	session_file "$d/20261003T000000Z_named.redacted.session.jsonl" redacted
	expect_rc 0 "purge once a redacted output exists" "$c" purge 20261003T000000Z_named
	check "purge deleted the unredacted session under another name and the temporary file" test ! -e "$d/s1.session.jsonl" -a ! -e "$d/.trvcap-4242-17.tmp"
	check "purge kept the redacted output and the other files" test -s "$d/20261003T000000Z_named.redacted.session.jsonl" -a -e "$d/notes.redacted.txt"
	meta_check "$d/meta.yaml" "assert sorted(d['purges'][0]['files']) == ['.trvcap-4242-17.tmp', 'raw.pcap', 's1.session.jsonl', 'ss.log']" "meta.yaml records every purged file"

	# A process that still holds raw data open blocks purge: a reader of raw.pcap, and a writer of
	# an unnamed O_TMPFILE, which is what a running trvcap extract looks like.
	d=$(fake_session 20261004T000000Z_held 1)
	session_file "$d/20261004T000000Z_held.redacted.session.jsonl" redacted
	sleep 20 <"$d/raw.pcap" &
	holder=$!
	python3 -I -c 'import os, sys, time; os.open(sys.argv[1], os.O_TMPFILE | os.O_WRONLY, 0o600); time.sleep(20)' "$d" &
	writer=$!
	for ((i = 0; i < 20; i++)); do
		find "/proc/$writer/fd" -lname '*(deleted)' 2>/dev/null | grep -q . && break
		sleep 0.1
	done
	expect_rc 0 "status while raw data is held open" "$c" status
	expect_out "in use: +20261004T000000Z_held: pid $holder \\(sleep\\) has raw\\.pcap open" "status names the process holding raw.pcap"
	expect_out "in use: +20261004T000000Z_held: pid $writer \\(python3\\) is still writing an output that has no name yet" "status names the process writing an unnamed output"
	expect_rc 1 "purge refuses while raw data is held open" "$c" purge 20261004T000000Z_held
	expect_out "pid $holder \\(sleep\\) has raw\\.pcap open" "the refusal names the process"
	check "raw.pcap survived the refused purge" test -e "$d/raw.pcap"
	kill "$holder" "$writer" 2>/dev/null || true
	wait "$holder" "$writer" 2>/dev/null || true
	expect_rc 0 "purge once nothing holds it" "$c" purge 20261004T000000Z_held
	expect_rc 0 "status after the glue checks" "$c" status
	expect_out 'raw data: +none on the tmpfs' "no raw data left"
	expect_not_out 'in use:' "nothing in use"
}

# tools/s1-rehearsal.sh, with the caller's PATH and trvcap: its ok/FAIL/skip lines count here.
test_rehearsal() {
	local -a cmd=(env -u TRV_HOSTS_FILE -u TRV_INSTALL -u TRVCAP_ROOT -u FAKE_DNS -u FAKE_LOG
		-u TRV_PROTOCOL_DIR -u TRVCAP -u TMPDIR -u NO_COLOR PATH="$ORIG_PATH")
	local line
	printf '\n## S1 rehearsal (tools/s1-rehearsal.sh)\n'
	if [[ -n $ORIG_TRVCAP ]]; then
		cmd+=(TRVCAP="$ORIG_TRVCAP")
	fi
	RC=0
	OUT=$("${cmd[@]}" "$REPO/tools/s1-rehearsal.sh" 2>&1) || RC=$?
	while IFS= read -r line; do
		case $line in
		'ok    '*) PASS=$((PASS + 1)) ;;
		'FAIL  '*) FAIL=$((FAIL + 1)) ;;
		'skip  '*) SKIP=$((SKIP + 1)) ;;
		's1-rehearsal: '*' passed, '*) continue ;;
		esac
		printf '%s\n' "$line"
	done <<<"$OUT"
	if ((RC != 0)) && ! grep -q '^FAIL  ' <<<"$OUT"; then
		bad "tools/s1-rehearsal.sh ran (exit $RC)"
	fi
}

# tools/crash-sink.py on a high port as this user: uploads of both framings are answered 200 and
# kept byte for byte, private, and its output names neither the query nor the content.
test_crash_sink() {
	local port dir pid
	printf '\n## crash-sink.py\n'
	expect_rc 0 "crash-sink.py parses" python3 -I -c 'import ast, sys; ast.parse(open(sys.argv[1]).read())' "$REPO/tools/crash-sink.py"
	if ! have curl; then
		skip "crash-sink uploads (no curl)"
		return
	fi
	port=$((20000 + RANDOM % 20000))
	dir=$T/crashes
	python3 -I "$REPO/tools/crash-sink.py" --port "$port" --dir "$dir" >"$T/sink.log" 2>&1 &
	pid=$!
	for _ in $(seq 50); do
		grep -q listening "$T/sink.log" && break
		sleep 0.1
	done
	head -c 200000 /dev/urandom >"$T/report.bin"
	run curl -s -o /dev/null -w '%{http_code}' -H 'Expect: 100-continue' --data-binary @"$T/report.bin" "http://127.0.0.1:$port/upload?account=secretname"
	check "an upload with Expect: 100-continue is answered 200" test "$OUT" == 200
	run curl -s -o /dev/null -w '%{http_code}' -H 'Transfer-Encoding: chunked' --data-binary @"$T/report.bin" "http://127.0.0.1:$port/upload"
	check "a chunked upload is answered 200" test "$OUT" == 200
	check "both bodies are kept as they came" bash -c "for f in '$dir'/*.body; do cmp -s \"\$f\" '$T/report.bin' || exit 1; done; test \$(ls '$dir'/*.body | wc -l) -eq 2"
	check "the reports are 0600 in a 0700 directory" bash -c "test \$(stat -c %a '$dir') = 700 && ! stat -c %a '$dir'/* | grep -qv '^600\$'"
	check "the output names no query" bash -c "! grep -q secretname '$T/sink.log'"
	kill "$pid" 2>/dev/null || true
}

# tools/trovesaurus: its unit tests, on hand-written fixtures (no network).
test_trovesaurus_index() {
	printf '\n## trovesaurus-index\n'
	expect_rc 0 "trovesaurus-index unit tests pass" python3 -I -B -m unittest discover -s "$REPO/tools/trovesaurus/tests" -t "$REPO/tools/trovesaurus"
}

# tools/fandom-index: its unit tests, on hand-written fixtures and a fake API (no network).
test_fandom_index() {
	printf '\n## fandom-index\n'
	expect_rc 0 "fandom-index unit tests pass" python3 -I -B -m unittest discover -s "$REPO/tools/fandom-index/tests" -t "$REPO/tools/fandom-index/tests"
}

main() {
	setup
	printf 'ops-selftest: working in %s\n' "$T"
	test_static
	test_redirect
	test_summary
	test_mask
	test_capture
	test_capture_edges
	test_capture_glue
	test_rehearsal
	test_crash_sink
	test_trovesaurus_index
	test_fandom_index
	if [[ $(sha256sum /etc/hosts) == "$HOSTS_SUM" ]]; then
		ok "/etc/hosts unchanged"
	else
		bad "/etc/hosts CHANGED during the self-test"
	fi
	printf '\nops-selftest: %d passed, %d failed, %d skipped\n' "$PASS" "$FAIL" "$SKIP"
	((FAIL == 0))
}

main "$@"
