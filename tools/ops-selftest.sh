#!/usr/bin/env bash
# ops-selftest.sh: hermetic tests for tools/redirect.sh, tools/crash-sink.py and
# tools/libre-launch.sh, and consistency checks of dns/ and deploy/.
#
#   tools/ops-selftest.sh
#
# Everything runs in a private directory on the user tmpfs, with fake sudo and getent first on
# PATH. The real sudo is never run, no DNS query is sent, /etc/hosts is never written (it is
# checksummed before and after), and nothing contacts any server. Optional checks (dnsmasq, nft
# in an unprivileged namespace, systemd-analyze, systemd-tmpfiles, PyYAML, python3, curl) are
# skipped when the tool is missing. Exit status: 0 when every check passed.
set -euo pipefail

HERE=$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")
REPO=$(dirname -- "$HERE")
PASS=0 FAIL=0 SKIP=0
T='' OUT='' RC=0
HOSTS_SUM=''
HOSTNAMES=()
INST=''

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
# Fixture: fakes, a hosts file, fake DNS answers.

write_fakes() {
	mkdir -p "$T/bin"
	cat >"$T/bin/sudo" <<'EOF'
#!/bin/bash
# Fake sudo for ops-selftest.sh: logs the call and runs the command as the same user.
printf 'sudo %s\n' "$*" >>"${FAKE_LOG:?}"
args=("$@")
while ((${#args[@]} > 0)); do
	case ${args[0]} in
	-v) exit 0 ;;
	--) args=("${args[@]:1}"); break ;;
	-*) echo "fake sudo: unsupported option ${args[0]}" >&2; exit 97 ;;
	*) break ;;
	esac
done
((${#args[@]} > 0)) || { echo "fake sudo: no command" >&2; exit 97; }
exec "${args[@]}"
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
	chmod 0755 "$T/bin/sudo" "$T/bin/getent"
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
	write_hosts_original
	set_dns 51.77.91.76
	# Stands in for the game install in the rendered systemd unit.
	INST=$T/install
	mkdir -p "$INST"
	export PATH="$T/bin:$PATH"
	export TRV_HOSTS_FILE=$T/hosts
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
	for f in "$REPO"/tools/*.sh "$REPO"/deploy/potato/*.sh; do
		expect_rc 0 "bash -n ${f#"$REPO"/}" bash -n "$f"
	done
	test_build_aarch64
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
	# No PowerShell here to run it: that it reads the hosts file's bytes and writes them back
	# through the same byte-for-byte encoding, so no line outside its block changes.
	check "redirect.bat reads and writes the hosts file byte for byte (Latin-1)" bash -c \
		"grep -qF 'GetString([IO.File]::ReadAllBytes(\$Hosts))' '$REPO/tools/redirect.bat' &&
		grep -qF 'WriteAllLines(\$Hosts, [string[]]\$lines, \$Latin1)' '$REPO/tools/redirect.bat' &&
		grep -qF 'GetEncoding(28591)' '$REPO/tools/redirect.bat' &&
		! grep -qE 'ReadAllLines|UTF8Encoding' '$REPO/tools/redirect.bat'"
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
		'NoNewPrivileges=yes' 'PrivateTmp=yes' 'CapabilityBoundingSet=' 'RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK' \
		'SystemCallFilter=@system-service' 'ProtectSystem=strict' 'ProtectHome=tmpfs' 'BindReadOnlyPaths=@INSTALL@' \
		'IPAddressAllow=127.0.0.0/8 10.0.1.0/24' 'IPAddressDeny=any' 'SupplementaryGroups=trvd-admin' \
		'LimitNOFILE=65536'; do
		check "trvd.service has '$line'" grep -qxF -- "$line" "$unit"
	done
	check "trvd.service leaves ProtectProc/PrivateUsers unset (admin group check reads /proc)" \
		bash -c "! grep -qE '^(ProtectProc|PrivateUsers|PrivatePIDs)=' '$unit'"
	if have systemd-analyze; then
		sed -e "s|@INSTALL@|$INST|" -e 's|^ExecStart=.*|ExecStart=/usr/bin/true|' "$unit" >"$T/trvd.service"
		run systemd-analyze verify "$T/trvd.service"
		if ((RC == 0)) && [[ -z $OUT ]]; then ok "systemd-analyze verify (rendered unit)"; else bad "systemd-analyze verify (rendered unit)" "$OUT"; fi
		# The potato's drop-in on the same unit, with a stand-in for the tunnel's unit it binds to.
		mkdir -p "$T/potato/trvd.service.d"
		cp "$T/trvd.service" "$T/potato/trvd.service"
		cp "$REPO/deploy/potato/trvd.service.d/potato.conf" "$T/potato/trvd.service.d/"
		printf '[Service]\nType=oneshot\nExecStart=/usr/bin/true\n' >"$T/potato/wg-quick@.service"
		run systemd-analyze verify "$T/potato/trvd.service"
		if ((RC == 0)) && [[ -z $OUT ]]; then ok "systemd-analyze verify (unit with the potato drop-in)"; else bad "systemd-analyze verify (unit with the potato drop-in)" "$OUT"; fi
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
		sed -e 's|@WG_IF@|wg0|' -e 's|@WG_ADDR@|10.66.0.2|' -e 's|@VPS_ADDR@|203.0.113.7|' "$REPO/deploy/potato/potato.nft" >"$T/potato.nft"
		sed -e 's|@PUBLIC_IF@|eth0|' -e 's|@WG_IF@|wg0|' -e 's|@POTATO_ADDR@|10.66.0.2|' "$REPO/deploy/potato/vps/forward.nft" >"$T/forward.nft"
		expect_rc 0 "nft accepts and reloads the potato's and the VPS's tables" \
			unshare -rn sh -c "nft -c -f '$T/potato.nft' && nft -f '$T/potato.nft' && nft -f '$T/potato.nft' && nft -c -f '$T/forward.nft' && nft -f '$T/forward.nft' && nft -f '$T/forward.nft'"
		if have ip && have python3; then
			test_nft_behaviour
		else
			skip "nft behaviour (ip or python3 missing)"
		fi
		if have ip && have nsenter && python3 -I -c 'import os; os.setns' 2>/dev/null; then
			test_forward_behaviour
		else
			skip "VPS forward behaviour (ip, nsenter or Python 3.12's os.setns missing)"
		fi
	else
		skip "nft check (nft or unprivileged namespaces unavailable)"
	fi
	local reserved nft_ports
	reserved=$(sed -nE 's/^net\.ipv4\.ip_local_reserved_ports[[:space:]]*=[[:space:]]*([0-9,-]+)[[:space:]]*$/\1/p' "$REPO/deploy/sysctl.d/trvd.conf")
	nft_ports=$(sed -nE '/set trvd_ports/,/\}/ s/^[[:space:]]*elements = \{([^}]*)\}.*/\1/p' "$REPO/deploy/nftables/trvd.nft" | tr -d ' \t')
	check "sysctl.d reserves exactly the ports the nftables table guards ($nft_ports)" test "${reserved:-none}" == "$nft_ports"
	local potato_ports
	for f in potato/potato.nft potato/vps/forward.nft; do
		potato_ports=$(sed -nE '/set trvd_ports/,/\}/ s/^[[:space:]]*elements = \{([^}]*)\}.*/\1/p' "$REPO/deploy/$f" | tr -d ' \t')
		check "deploy/$f guards the same ports ($nft_ports)" test "${potato_ports:-none}" == "$nft_ports"
	done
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

# build-aarch64.sh takes a relative SYSROOT from where it is run, as the runbook's sysroot steps
# end inside the sysroot. A fake clang, lld, llvm-ar, rustup and cargo stand in for the toolchain;
# the fake cargo writes down the sysroot the C code would be built against.
test_build_aarch64() {
	local fake=$T/crossbin sys=$T/sysroot-arm64 out=$T/crosstarget/aarch64-unknown-linux-gnu/potato tool
	mkdir -p "$fake" "$sys/usr/include" "$sys/usr/lib/aarch64-linux-gnu" "$out"
	: >"$sys/usr/include/stdio.h"
	: >"$sys/usr/lib/aarch64-linux-gnu/crt1.o"
	: >"$out/trvd"
	: >"$out/trvctl"
	for tool in clang ld.lld llvm-ar; do
		printf '#!/bin/sh\nexit 0\n' >"$fake/$tool"
	done
	printf '#!/bin/sh\necho aarch64-unknown-linux-gnu\n' >"$fake/rustup"
	printf '#!/bin/sh\nprintf "%%s\\n" "$CFLAGS_aarch64_unknown_linux_gnu" >"%s/cross.log"\n' "$T" >"$fake/cargo"
	chmod 0755 "$fake"/*
	# shellcheck disable=SC2016 # expanded by the inner bash
	run bash -c 'cd "$1" && PATH="$2:$PATH" CARGO_TARGET_DIR="$3" "$4" . pi4' _ \
		"$sys" "$fake" "$T/crosstarget" "$REPO/deploy/potato/build-aarch64.sh"
	if ((RC == 0)) && grep -qxF -- "--target=aarch64-linux-gnu --sysroot=$(readlink -f -- "$sys")" "$T/cross.log" 2>/dev/null; then
		ok "build-aarch64.sh takes a relative SYSROOT from where it is run"
	else
		bad "build-aarch64.sh takes a relative SYSROOT from where it is run (exit $RC)" "$OUT"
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

# What the VPS's forward table lets through, in throwaway namespaces: the outer one is the VPS,
# A the internet on pub0, P the potato behind wg0 and D a container behind docker0. trvd's ports
# reach the potato and nothing else crosses the tunnel, while the VPS's other forwarding passes.
test_forward_behaviour() {
	local rendered=$T/forward-behaviour.nft spec want
	sed -e 's|@PUBLIC_IF@|pub0|' -e 's|@WG_IF@|wg0|' -e 's|@POTATO_ADDR@|10.66.0.2|' \
		"$REPO/deploy/potato/vps/forward.nft" >"$rendered"
	cat >"$T/fwdprobe.py" <<'EOF'
"""Each argument CLIENT>ADDR:PORT>SERVER: a listener on PORT in the netns SERVER, a connection to
ADDR:PORT from the netns CLIENT (NS_<name> holds each one's path); prints whether it opened."""
import os, socket, sys

def enter(name):
    fd = os.open(os.environ["NS_" + name], os.O_RDONLY)
    try:
        os.setns(fd, os.CLONE_NEWNET)
    finally:
        os.close(fd)

for spec in sys.argv[1:]:
    client, target, server = spec.split(">")
    host, port = target.rsplit(":", 1)
    enter(server)
    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("0.0.0.0", int(port)))
    srv.listen(1)
    enter(client)
    cli = socket.socket()
    cli.settimeout(1.5)
    try:
        cli.connect((host, int(port)))
        result = "open"
    except OSError:
        result = "dropped"
    finally:
        cli.close()
        srv.close()
    print(spec, result)
EOF
	cat >"$T/fwdrig.sh" <<'EOF'
set -e
table=$1 probe=$2
shift 2
own=$(readlink /proc/self/ns/net)
unshare -n sleep 30 & A=$!
unshare -n sleep 30 & P=$!
unshare -n sleep 30 & D=$!
trap 'kill "$A" "$P" "$D" 2>/dev/null' EXIT
for pid in "$A" "$P" "$D"; do
	while [ "$(readlink "/proc/$pid/ns/net")" = "$own" ]; do sleep 0.05; done
done
ip link set lo up
ip link add pub0 type veth peer name eth0 netns "$A"
ip link add wg0 type veth peer name eth0 netns "$P"
ip link add docker0 type veth peer name eth0 netns "$D"
ip addr add 203.0.113.1/24 dev pub0 && ip link set pub0 up
ip addr add 10.66.0.1/24 dev wg0 && ip link set wg0 up
ip addr add 172.17.0.1/16 dev docker0 && ip link set docker0 up
inside() { nsenter -t "$1" -n sh -c "ip link set lo up && ip addr add $2 dev eth0 && ip link set eth0 up && $3"; }
inside "$A" 203.0.113.2/24 'ip route add 172.17.0.0/16 via 203.0.113.1 && ip route add 10.66.0.0/24 via 203.0.113.1'
inside "$P" 10.66.0.2/24 'ip route add default via 10.66.0.1'
inside "$D" 172.17.0.2/16 'ip route add default via 172.17.0.1'
echo 1 >/proc/sys/net/ipv4/ip_forward
nft -f "$table"
NS_A=/proc/$A/ns/net NS_P=/proc/$P/ns/net NS_D=/proc/$D/ns/net python3 -I "$probe" "$@"
EOF
	local -A cases=(
		['A>203.0.113.1:6560>P']=open    # the AS, forwarded to the potato
		['A>203.0.113.1:37050>P']=open   # a world port
		['A>10.66.0.2:2222>P']=dropped   # anything else into the tunnel
		['P>203.0.113.2:8080>A']=dropped # anything new out of it
		['D>203.0.113.2:8080>A']=open    # the VPS's other forwarding, out ...
		['A>172.17.0.2:8081>D']=open     # ... and in
	)
	run unshare -rn bash "$T/fwdrig.sh" "$rendered" "$T/fwdprobe.py" "${!cases[@]}"
	if ((RC != 0)); then
		bad "VPS forward behaviour probe ran (exit $RC)" "$OUT"
		return
	fi
	for spec in "${!cases[@]}"; do
		want=${cases[$spec]}
		if grep -qxF -- "$spec $want" <<<"$OUT"; then
			ok "VPS forward: $spec is $want"
		else
			bad "VPS forward: $spec should be $want" "$OUT"
		fi
	done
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
# crash-sink.py

# tools/crash-sink.py on a high port as this user: uploads of both framings are answered 200 and
# kept byte for byte, private, and its output names neither the query nor the content.
test_crash_sink() {
	local port dir pid
	printf '\n## crash-sink.py\n'
	if ! have python3; then
		skip "crash-sink.py (no python3)"
		return
	fi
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

# tools/libre-launch.sh with a made-up install, Proton and kit: the exact command line it would run,
# the game's arguments with and without server.pem, and a kit without its libre-server.cfg refused.
test_libre_launch() {
	local kit=$T/kit game=$T/game/Games/Trove/Live proton=$T/proton/proton want
	printf '\n## libre-launch.sh\n'
	mkdir -p "$kit" "$game" "$T/proton" "$T/compat" "$T/launchhome"
	cp "$REPO/tools/libre-launch.sh" "$kit/"
	: >"$game/Trove_x64.exe"
	printf '#!/bin/sh\nexit 0\n' >"$proton"
	chmod +x "$proton"
	launch() {
		env -i PATH="$PATH" HOME="$T/launchhome" TROVE_DIR="$game" PROTON="$proton" \
			STEAM_COMPAT_DATA_PATH="$T/compat" STEAM_COMPAT_CLIENT_INSTALL_PATH="$T/steam" \
			"$kit/libre-launch.sh" "$@"
	}
	expect_rc 1 "libre-launch.sh refuses a kit without libre-server.cfg" launch --dry-run
	printf 'AUTH_URL=https://trv.example.org\nAS_ADDRESS=trv.example.org:6560\n' >"$kit/libre-server.cfg"
	run launch --dry-run
	want=$(printf 'cd %q\nSTEAM_COMPAT_DATA_PATH=%q STEAM_COMPAT_CLIENT_INSTALL_PATH=%q %q run %q -C %q -C %q -C %q' \
		"$game" "$T/compat" "$T/steam" "$proton" "$game/Trove_x64.exe" \
		'[Auth] ServerAddress = https://trv.example.org' '[Auth] ChannelId = 131' \
		'[AuthServer] Address = trv.example.org:6560')
	check "libre-launch.sh --dry-run prints the exact command line (no -T, no hosts edit)" test "$OUT" == "$want"
	: >"$kit/server.pem"
	run launch --print-args
	want=$(printf '%s\n' -C '[Auth] ServerAddress = https://trv.example.org' -C '[Auth] ChannelId = 131' \
		-C '[AuthServer] Address = trv.example.org:6560' \
		-C "[KeyExchange] PublicKeyFile = Z:$(tr / '\\' <<<"$kit/server.pem")")
	check "with server.pem the client runs the key exchange with it" test "$OUT" == "$want"
	check "libre-launch.bat has CRLF line ends" bash -c "! grep -q \$'[^\r]\$' '$REPO/tools/libre-launch.bat'"
}

main() {
	setup
	printf 'ops-selftest: working in %s\n' "$T"
	test_static
	test_redirect
	test_crash_sink
	test_libre_launch
	if [[ $(sha256sum /etc/hosts) == "$HOSTS_SUM" ]]; then
		ok "/etc/hosts unchanged"
	else
		bad "/etc/hosts CHANGED during the self-test"
	fi
	printf '\nops-selftest: %d passed, %d failed, %d skipped\n' "$PASS" "$FAIL" "$SKIP"
	((FAIL == 0))
}

main "$@"
