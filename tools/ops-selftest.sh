#!/usr/bin/env bash
# ops-selftest.sh: hermetic tests for tools/redirect.sh, tools/crash-sink.py,
# tools/libre-launch.sh, ./libretrv and deploy/proxy/setup.sh, and consistency checks of dns/ and
# deploy/.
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
	for f in "$REPO"/tools/*.sh "$REPO"/deploy/potato/*.sh "$REPO"/deploy/proxy/*.sh "$REPO"/libretrv; do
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
	# Below 37001, where a trvd on the same host takes its world ports.
	port=$((20000 + RANDOM % 17000))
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

# ---------------------------------------------------------------------------------------------
# ./libretrv

# A made-up content file: its trvcap meta line, then a world-data message naming WORLD.
fake_content() { # FILE FORMAT CREATED SESSION CONN-KEY CONN [WORLD]
	printf '{"type":"meta","format":"%s","created_utc":"%s","source":{"session":"%s","%s":%s}}\n' "$2" "$3" "$4" "$5" "$6" >"$1"
	if [[ -n ${7-} ]]; then
		printf '{"type":"message","seq":0,"type_id":"0x019F2382","bytes":"%s"}\n' "$(printf '\001$%s\002' "$7" | base64 -w0)" >>"$1"
	fi
}

# ./libretrv import on made-up sources: each kind is told by what it holds, the newest capture of a
# kind wins and the map columns of its world connection follow it, the game install is linked and
# the rest copied private, a zip is unpacked without leftovers, and a second run changes nothing.
test_libretrv_import() {
	local src=$T/lsrc srv=$T/lsrv game c state1
	printf '\n## libretrv import\n'
	game=$src/steam/Trove/Games/Trove/Live
	c=$src/content
	mkdir -p "$game" "$c/hub-nov" "$c/geode" "$src/dungeons/kit1" "$src/lairs" "$src/props" \
		"$src/zipme/arch-main/v2.06/blueprints/poi/lair/candy" "$src/zipme/arch-main/v2.06/blueprints/poi/shrine" \
		"$src/zipme/arch-main/v1.00/blueprints/poi/lair" "$src/zipme/arch-main/v1.00/blueprints/poi/shrine"
	printf 'version STABLE-103-473-A-340151\nTrove.cfg:00:1\n' >"$game/manifest.txt"
	: >"$game/Trove_x64.exe"
	: >"$src/dungeons/kit1/kit1.dungeon"
	: >"$src/lairs/candy_1_A.blueprint"
	: >"$src/props/peaceful_sunflower_1.blueprint"
	printf '{"name":"peaceful_sunflower_1","family":"peaceful_sunflower"}\n' >"$src/props/props.jsonl"
	: >"$src/zipme/arch-main/v2.06/blueprints/poi/lair/candy/cookie.blueprint"
	: >"$src/zipme/arch-main/v1.00/blueprints/poi/lair/old.blueprint"
	fake_content "$c/old-hub.world-shared.jsonl" troveps-world-entry/2 2026-10-22T00:00:00Z S1 world_conn 18 Hub
	fake_content "$c/old-hub.map-columns.jsonl" troveps-map-columns/1 2026-11-01T00:00:00Z S1 conn 18
	fake_content "$c/hub-nov/new.world-shared.jsonl" trv-world-entry/2 2026-11-28T00:00:00Z S2 world_conn 8 Hub
	fake_content "$c/hub-nov/new.map-columns.jsonl" trv-map-columns/1 2026-11-28T00:00:01Z S2 conn 8
	fake_content "$c/geode/g.world-shared.jsonl" trv-world-entry/2 2026-11-28T00:00:02Z S2 world_conn 19 Geode_Hub
	fake_content "$c/geode/g.map-columns.jsonl" trv-map-columns/1 2026-11-28T00:00:03Z S2 conn 19
	fake_content "$c/stray.map-columns.jsonl" trv-map-columns/1 2026-11-29T00:00:00Z S9 conn 1
	fake_content "$c/hub.base-stats.jsonl" troveps-base-stats/1 2026-10-26T00:00:00Z S3 conn 1
	fake_content "$c/own-hut.cornerstone.jsonl" trv-cornerstone/1 2026-11-29T00:00:00Z S1 conn 18
	fake_content "$c/starter-hut.cornerstone.jsonl" trv-cornerstone/1 2026-11-28T00:00:00Z S2 conn 2
	fake_content "$c/s1.profile-template.jsonl" troveps-profile-template/1 2026-10-21T00:00:00Z S1 conn 1
	printf 'not a capture\n' >"$c/notes.jsonl"
	if have python3; then
		(cd "$src/zipme" && python3 -I -m zipfile -c "$src/archive.zip" arch-main)
	elif have bsdtar; then
		bsdtar -a -cf "$src/archive.zip" -C "$src/zipme" arch-main
	else
		skip "libretrv import (neither python3 nor bsdtar to make a zip)"
		return
	fi
	lstate() { sed -n "s/^$1=//p" "$srv/libretrv.state"; }
	expect_rc 0 "libretrv import takes the made-up sources" \
		"$REPO/libretrv" --data "$srv" import "$src/steam/Trove" "$c" "$src/dungeons" "$src/lairs" "$src/props" "$src/archive.zip"
	check "the game install is found below the Trove folder and linked" test "$(readlink -f "$srv/content/install")" == "$(readlink -f "$game")"
	check "the newest hub entry wins" test "$(lstate entry)" == content/entry/new.world-shared.jsonl
	check "the hub's map columns are those of its world connection" test "$(lstate map_columns)" == content/map_columns/new.map-columns.jsonl
	check "the geode hub's entry and columns are told from the hub's" \
		test "$(lstate geode_entry):$(lstate geode_map_columns)" == content/geode_entry/g.world-shared.jsonl:content/geode_map_columns/g.map-columns.jsonl
	check "a file named starter is the starter hut" test "$(lstate starter_cornerstone)" == content/starter_cornerstone/starter-hut.cornerstone.jsonl
	check "the archive's newest version comes out of the zip" test -f "$srv/content/dungeon_archive/lair/candy/cookie.blueprint"
	check "dungeons, lairs, props and base stats are recorded" \
		test "$(lstate dungeons) $(lstate lairs) $(lstate props) $(lstate base_stats)" == "content/dungeons content/lairs content/props content/base_stats/hub.base-stats.jsonl"
	expect_out 'skipped .*s1.profile-template.jsonl: trvd no longer reads' "a removed format is skipped with its reason"
	expect_out 'skipped .*stray.map-columns.jsonl: map columns of a capture whose hub entry is not imported' "map columns without their entry are left out"
	expect_out 'also found, not used: .*old-hub.world-shared.jsonl' "the entry not chosen is named"
	check "copied content is private (0600 files, 0700 folders)" \
		test "$(stat -c %a "$srv/content/entry" "$srv/content/entry/new.world-shared.jsonl" "$srv")" == $'700\n600\n700'
	check "nothing of the unpacked zip is left behind" test -z "$(find "$srv" -maxdepth 1 -name '.import.*')"
	state1=$(cat "$srv/libretrv.state")
	expect_rc 0 "libretrv import runs again" \
		"$REPO/libretrv" --data "$srv" import "$src/steam/Trove" "$c" "$src/dungeons" "$src/lairs" "$src/props" "$src/archive.zip"
	check "a second import records the same" test "$(cat "$srv/libretrv.state")" == "$state1"
	expect_rc 1 "libretrv import refuses a missing path" "$REPO/libretrv" --data "$srv" import "$src/nothing-here"
	if have git && git -C "$REPO" rev-parse --git-dir >/dev/null 2>&1; then
		check "git ignores the default server folder" git -C "$REPO" check-ignore -q server/trvd.yaml
	else
		skip "git ignores the default server folder (not a git checkout)"
	fi
}

# ./libretrv on the import test's server folder, with the stand-ins of write_libretrv_fakes.
lrun() { run env PATH="$T/lbin:$PATH" CARGO_TARGET_DIR="$T/ltarget" "$REPO/libretrv" --data "$T/lsrv" "$@"; }

# Stand-ins for cargo, rustc, trvd, trvctl, systemctl and loginctl: each writes its arguments to
# $FAKE_LOG. trvd answers check-config, auth init and auth kit as the real one does, in files.
write_libretrv_fakes() {
	local fb=$1 rel=$2
	mkdir -p "$fb" "$rel"
	printf '#!/bin/sh\nprintf "cargo %%s\\n" "$*" >>"$FAKE_LOG"\n' >"$fb/cargo"
	printf '#!/bin/sh\necho "rustc 1.99.0 (fake)"\n' >"$fb/rustc"
	printf '#!/bin/sh\nprintf "systemctl %%s\\n" "$*" >>"$FAKE_LOG"\n' >"$fb/systemctl"
	printf '#!/bin/sh\nprintf "loginctl %%s\\n" "$*" >>"$FAKE_LOG"\n[ "$1" = show-user ] && echo yes\nexit 0\n' >"$fb/loginctl"
	printf '#!/bin/sh\nprintf "trvctl %%s\\n" "$*" >>"$FAKE_LOG"\nexit 3\n' >"$rel/trvctl"
	cat >"$rel/trvd" <<'EOF'
#!/bin/bash
printf 'trvd %s\n' "$*" >>"${FAKE_LOG:?}"
[[ $1 == --config ]] || exit 2
cfg=$2
shift 2
case ${1-} in
check-config) printf 'config %s: ok\nwarning: a fake warning\nresult: ok\n' "$cfg" ;;
auth)
	case $2 in
	init) mkdir -p "${cfg%/*}/auth" && : >"${cfg%/*}/auth/ticket.key" ;;
	kit) mkdir -p "$4" && sed -n 's/^  public_url: /AUTH_URL=/p' "$cfg" >"$4/libre-server.cfg" && : >"$4/libre-launch.sh" ;;
	esac
	;;
'') echo "fake trvd serving $cfg" ;;
esac
EOF
	chmod 0755 "$fb"/* "$rel"/*
}

# ./libretrv run with stand-in binaries, on the import test's server folder: no cargo is a clear
# message; the first run builds, writes trvd.yaml with the public-server defaults, makes the keys
# once, checks, writes the kit and its zip, names the first invite and ends in trvd; --public
# rewrites an unedited trvd.yaml, while an edited one stays and gets trvd.yaml.new; ctl and service
# reach trvctl and systemd.
test_libretrv_run() {
	local srv=$T/lsrv fb=$T/lbin rel=$T/ltarget/release nocargo=$T/nocargo dir before i
	local -a dirs=()
	printf '\n## libretrv run\n'
	if [[ ! -f $srv/libretrv.state ]]; then
		skip "libretrv run (the import test made no server folder)"
		return
	fi
	write_libretrv_fakes "$fb" "$rel"
	# This PATH without cargo, rustc and rustup, for the missing-cargo case.
	mkdir -p "$nocargo"
	IFS=: read -ra dirs <<<"$PATH"
	for ((i = ${#dirs[@]} - 1; i >= 0; i--)); do
		dir=${dirs[i]}
		[[ -d $dir && $dir != */.cargo/bin ]] || continue
		find "$dir" -maxdepth 1 \( -type f -o -type l \) ! -name cargo ! -name rustc ! -name rustup -print0 |
			xargs -0 -r ln -sf -t "$nocargo"
	done
	run env PATH="$nocargo" CARGO_TARGET_DIR="$T/nothing-built" "$REPO/libretrv" --data "$srv" run
	if ((RC == 1)) && grep -q "cargo, Rust's build tool, is not installed. Install Rust from https://rustup.rs" <<<"$OUT"; then
		ok "without cargo or a build, run says how to get Rust"
	else
		bad "without cargo or a build, run says how to get Rust (exit $RC)" "$OUT"
	fi

	lrun run --listen 10.0.1.12
	check "the first run ends in trvd on the written configuration (exit $RC)" test "$(tail -n 1 <<<"$OUT")" == "fake trvd serving $srv/trvd.yaml"
	check "the first run builds trvd and trvctl in release" grep -qxF 'cargo build --release --locked --quiet -p libretrvd -p libretrvctl' "$FAKE_LOG"
	expect_out "ctl invite create --uses 1 --days 7" "the first run names the first invite"
	expect_out "The first account to sign up becomes account 1" "the first run says the first sign-up is account 1"
	check "the kit is written with the login address" grep -qxF 'AUTH_URL=http://10.0.1.12:8791' "$srv/kit/libre-server.cfg"
	if have zip || have python3 || have bsdtar; then
		check "the kit is zipped" test -s "$srv/libretrv-kit.zip"
	fi
	if have python3 && python3 -I -c 'import yaml' 2>/dev/null; then
		expect_rc 0 "trvd.yaml has the public-server defaults and the imports" python3 -I -c '
import sys, yaml
srv = sys.argv[1]
d = yaml.safe_load(open(srv + "/trvd.yaml"))
w, a, adm = d["world"], d["auth"], d["admin"]
assert w["tutorial"] is True and w["map_stream"] is True
assert w["public_world_address"] == "10.0.1.12"
assert w["entry_content"] == srv + "/content/entry/new.world-shared.jsonl"
assert w["map_columns"].endswith("/new.map-columns.jsonl")
assert w["starter_cornerstone"].endswith("/starter-hut.cornerstone.jsonl")
assert w["geode_hub"]["map_columns"].endswith("/g.map-columns.jsonl")
assert w["dungeon_archive"] == srv + "/content/dungeon_archive"
assert (a["mode"], a["signup"], a["key_exchange"]) == ("libre", "invite", "require")
assert a["public_url"] == "http://10.0.1.12:8791" and a["trusted_proxies"] == []
assert adm["socket"] == srv + "/admin.sock" and adm["group"] is None and adm["chat_accounts"] == [1]
assert d["listen"]["auth"] == ["127.0.0.1:8791", "10.0.1.12:8791"]
assert d["store"]["db_path"] == srv + "/trvd.db"
assert "0.0.0.0/0" not in d["access"]["allowed_cidrs"]
' "$srv"
	else
		skip "trvd.yaml contents (PyYAML not available)"
	fi
	before=$(cat "$srv/trvd.yaml")
	lrun run --no-build
	check "a second run keeps trvd.yaml and the keys (exit $RC)" \
		test "$(cat "$srv/trvd.yaml"):$(grep -c 'auth init' "$FAKE_LOG")" == "$before:1"
	lrun run --no-build --public trv.example.org
	check "--public rewrites an unedited trvd.yaml for HTTPS and every source" \
		bash -c "grep -qx '  public_url: https://trv.example.org' '$srv/trvd.yaml' && grep -qx '    - 0.0.0.0/0' '$srv/trvd.yaml' && grep -qx '  public_world_address: trv.example.org' '$srv/trvd.yaml'"
	sed -i 's/^  level: info$/  level: debug/' "$srv/trvd.yaml"
	lrun run --no-build --public off
	check "an edited trvd.yaml stays as the owner left it" \
		bash -c "grep -qx '  level: debug' '$srv/trvd.yaml' && grep -qx '  public_url: https://trv.example.org' '$srv/trvd.yaml'"
	check "and what would be written goes to trvd.yaml.new" grep -qx '  public_url: http://10.0.1.12:8791' "$srv/trvd.yaml.new"
	expect_out "has your edits, so it stays as it is" "run says why it left trvd.yaml alone"
	lrun ctl account list
	check "ctl runs trvctl on the server's admin socket" grep -qxF "trvctl --socket $srv/admin.sock account list" "$FAKE_LOG"
	run env PATH="$fb:$PATH" CARGO_TARGET_DIR="$T/ltarget" XDG_CONFIG_HOME="$T/xdg" "$REPO/libretrv" --data "$srv" service
	check "service writes a user unit that runs the server without building (exit $RC)" \
		grep -qxF "ExecStart=\"$REPO/libretrv\" --data \"$srv\" run --no-build" "$T/xdg/systemd/user/libretrv.service"
	check "service enables and starts it" grep -qxF 'systemctl --user enable --now libretrv.service' "$FAKE_LOG"
}

# ./libretrv proxy on the run test's server folder: X25519 key pairs that a separate RFC 7748
# implementation agrees with, both ends naming each other's public key and one preshared key, the
# secrets 0600, the potato's forward with the tunnel address in, Caddy terminating HTTPS for an IP
# (its own CA) or a domain (ACME), the trvd change for proxy mode (into trvd.yaml.new, since the
# run test edited trvd.yaml), keys kept on a second run, setup.sh placing the files under a test
# root with nft accepting its table, run refusing while the tunnel is down, and --off.
test_libretrv_proxy() {
	local srv=$T/lsrv p=$T/lsrv/proxy key1
	printf '\n## libretrv proxy\n'
	if [[ ! -f $srv/trvd.yaml ]]; then
		skip "libretrv proxy (the run test made no configuration)"
		return
	fi
	if ! have openssl && ! have wg; then
		skip "libretrv proxy (neither openssl nor wg)"
		return
	fi
	lrun proxy 203.0.113.10
	check "proxy writes the bundle (exit $RC)" test "$RC" -eq 0 -a -f "$p/for-proxy/setup.sh" -a -f "$p/trv0.conf"
	expect_out "scp -r .*for-proxy <user>@203.0.113.10: && ssh -t <user>@203.0.113.10 'cd for-proxy && sudo ./setup.sh'" "proxy prints the proxy server's command"
	expect_out "sudo install -m 0600 .*trv0.conf /etc/wireguard/trv0.conf && sudo systemctl enable --now wg-quick@trv0" "proxy prints this machine's command"
	check "the secrets are 0600 in 0700 folders" test "$(stat -c %a "$p" "$p/keys" "$p/for-proxy" "$p/trv0.conf" "$p/for-proxy/trv0.conf" "$p"/keys/* | sort -u | tr '\n' ' ')" == "600 700 "
	if have python3; then
		expect_rc 0 "the WireGuard keys are X25519 pairs, both ends name each other, one preshared key" python3 -I - "$p" <<'EOF'
import base64, re, sys
P = 2**255 - 19
def x25519(k, u):  # RFC 7748, section 5
    k = bytearray(k); k[0] &= 248; k[31] = (k[31] & 127) | 64
    k = int.from_bytes(k, "little"); x1 = u; x2, z2, x3, z3, swap = 1, 0, u, 1, 0
    for t in reversed(range(255)):
        b = (k >> t) & 1; swap ^= b
        if swap: x2, x3, z2, z3 = x3, x2, z3, z2
        swap = b
        a, aa = x2 + z2, (x2 + z2) ** 2 % P; bb_, bb = x2 - z2, (x2 - z2) ** 2 % P
        e, c, d = aa - bb, x3 + z3, x3 - z3
        da, cb = d * a % P, c * bb_ % P
        x3, z3 = (da + cb) ** 2 % P, x1 * (da - cb) ** 2 % P
        x2, z2 = aa * bb % P, e * (aa + 121665 * e) % P
    if swap: x2, x3, z2, z3 = x3, x2, z3, z2
    return (x2 * pow(z2, P - 2, P) % P).to_bytes(32, "little")
p = sys.argv[1]
def conf(path):
    return dict(re.findall(r"^(\w+) = (.+)$", open(path).read(), re.M))
proxy, home = conf(p + "/for-proxy/trv0.conf"), conf(p + "/trv0.conf")
pub = lambda priv: base64.b64encode(x25519(base64.b64decode(priv), 9)).decode()
assert proxy["PublicKey"] == pub(home["PrivateKey"]), "the proxy names the wrong home key"
assert home["PublicKey"] == pub(proxy["PrivateKey"]), "home names the wrong proxy key"
assert proxy["PresharedKey"] == home["PresharedKey"] and len(base64.b64decode(home["PresharedKey"])) == 32
assert proxy["Address"] == "10.66.0.1/24" and proxy["AllowedIPs"] == "10.66.0.2/32" and proxy["ListenPort"] == "51820"
assert home["Address"] == "10.66.0.2/32" and home["Endpoint"] == "203.0.113.10:51820" and home["AllowedIPs"] == "0.0.0.0/0"
assert home["Table"] == "off" and "ip rule add from 10.66.0.2 lookup 200" in home["PostUp"]
EOF
	else
		skip "WireGuard key pairs (no python3)"
	fi
	check "the forward goes to the tunnel address, the public interface left to setup.sh" \
		bash -c "grep -qF 'iifname \"@PUBLIC_IF@\" tcp dport @trvd_ports dnat ip to 10.66.0.2' '$p/for-proxy/forward.nft' && grep -qF 'oifname \"trv0\" jump through_tunnel' '$p/for-proxy/forward.nft'"
	check "for an IP, Caddy signs its own certificate and answers clients without a server name" \
		bash -c "grep -qxF '	tls internal' '$p/for-proxy/Caddyfile' && grep -qxF '	default_sni 203.0.113.10' '$p/for-proxy/Caddyfile' && grep -qxF '	reverse_proxy 10.66.0.2:8791' '$p/for-proxy/Caddyfile'"
	check "the trvd change for proxy mode goes to trvd.yaml.new" \
		bash -c "grep -qx '    - 10.66.0.2:6560' '$srv/trvd.yaml.new' && grep -qx '    - 10.66.0.2:8791' '$srv/trvd.yaml.new' && grep -qx '  public_url: https://203.0.113.10' '$srv/trvd.yaml.new' && grep -qx '    - 10.66.0.1/32' '$srv/trvd.yaml.new' && grep -qx '    - 0.0.0.0/0' '$srv/trvd.yaml.new'"
	key1=$(cat "$p/keys/home.key")
	lrun proxy trv.example.org
	check "a second proxy run keeps the keys" test "$(cat "$p/keys/home.key")" == "$key1"
	check "for a domain, Caddy takes an ACME certificate" \
		bash -c "grep -qxF 'trv.example.org {' '$p/for-proxy/Caddyfile' && ! grep -q 'tls internal' '$p/for-proxy/Caddyfile'"
	if have nft && have unshare && unshare -rn true 2>/dev/null; then
		run unshare -rn env LIBRETRV_SETUP_ROOT="$T/proxyroot" PUBLIC_IF=eth0 bash "$p/for-proxy/setup.sh"
		check "setup.sh places the proxy's files, nft accepting the forward (exit $RC)" \
			test "$RC:$(stat -c %a "$T/proxyroot/etc/wireguard/trv0.conf" 2>/dev/null)" == 0:600
		check "setup.sh puts the public interface into the forward" \
			grep -qF 'iifname "eth0" tcp dport @trvd_ports dnat ip to 10.66.0.2' "$T/proxyroot/etc/nftables.d/trvd-forward.nft"
		check "setup.sh would start the tunnel, the forward and Caddy" \
			bash -c "grep -qxF 'would run: systemctl enable wg-quick@trv0 trvd-forward.service caddy' <<<\"\$1\" && test -f '$T/proxyroot/etc/systemd/system/trvd-forward.service' && test -f '$T/proxyroot/etc/caddy/Caddyfile'" _ "$OUT"
		expect_rc 0 "the placed forward table loads (throwaway user+net namespace)" unshare -rn nft -f "$T/proxyroot/etc/nftables.d/trvd-forward.nft"
	else
		skip "setup.sh (nft or unprivileged namespaces unavailable)"
	fi
	if have systemd-analyze; then
		run systemd-analyze verify "$p/for-proxy/trvd-forward.service"
		if ((RC == 0)) && [[ -z $OUT || $OUT != *trvd-forward* ]]; then ok "systemd-analyze verify trvd-forward.service"; else bad "systemd-analyze verify trvd-forward.service" "$OUT"; fi
	fi
	if have caddy; then
		expect_rc 0 "caddy validates the Caddyfile" caddy validate --adapter caddyfile --config "$p/for-proxy/Caddyfile"
	else
		skip "caddy validate (caddy not installed)"
	fi
	if ip -4 -o addr show 2>/dev/null | grep -qF ' 10.66.0.2/'; then
		skip "run refuses while the tunnel is down (this host has 10.66.0.2)"
	else
		cp "$srv/trvd.yaml.new" "$srv/trvd.yaml"
		lrun run --no-build
		check "run refuses to start while the tunnel's address is down (exit $RC)" \
			bash -c "test '$RC' -eq 1 && grep -qF 'which is not up. Bring the tunnel up first:' <<<\"\$1\"" _ "$OUT"
	fi
	lrun proxy --off
	check "proxy --off goes back to this machine's addresses" \
		bash -c "! grep -q '10.66.0.2' '$srv/trvd.yaml' && ! grep -qE '^(public|proxy)=' '$srv/libretrv.state'"
}

main() {
	setup
	printf 'ops-selftest: working in %s\n' "$T"
	test_static
	test_redirect
	test_crash_sink
	test_libre_launch
	test_libretrv_import
	test_libretrv_run
	test_libretrv_proxy
	if [[ $(sha256sum /etc/hosts) == "$HOSTS_SUM" ]]; then
		ok "/etc/hosts unchanged"
	else
		bad "/etc/hosts CHANGED during the self-test"
	fi
	printf '\nops-selftest: %d passed, %d failed, %d skipped\n' "$PASS" "$FAIL" "$SKIP"
	((FAIL == 0))
}

main "$@"
