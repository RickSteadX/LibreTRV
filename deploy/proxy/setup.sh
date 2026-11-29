#!/usr/bin/env bash
# setup.sh: makes this machine the LibreTRV proxy, the server that holds the players' public
# address. `./libretrv proxy ADDRESS` on the trvd machine wrote this folder; copy it here and run,
# from inside it:
#
#   sudo ./setup.sh
#
# It installs wireguard-tools, nftables and caddy (Debian, Ubuntu), then places and starts:
#   - the WireGuard tunnel to the trvd machine, trv0 (trv0.conf, /etc/wireguard/trv0.conf);
#   - IPv4 forwarding (sysctl.conf);
#   - the forward of TCP 6560 and 37001-37999 through the tunnel, destination NAT without
#     masquerade so trvd sees each player's own address (forward.nft, loaded by
#     trvd-forward.service; deploy/potato/vps/forward.nft);
#   - HTTPS for the game's login window, passed through the tunnel to trvd (Caddyfile).
# Safe to run again. The public interface is the default route's; `sudo PUBLIC_IF=ens3 ./setup.sh`
# names another. A file it replaces that it did not write is kept as NAME.before-libretrv.
set -euo pipefail
cd -- "$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")"
# Tests only: place the files under this folder and print the system commands instead of running them.
ROOT=${LIBRETRV_SETUP_ROOT-}

say() { printf 'setup: %s\n' "$*"; }
die() {
	printf 'setup: %s\n' "$*" >&2
	exit 1
}
sys() {
	if [[ -n $ROOT ]]; then printf 'would run: %s\n' "$*"; else "$@"; fi
}

for f in trv0.conf sysctl.conf forward.nft trvd-forward.service Caddyfile; do
	[[ -f $f ]] || die "$f is missing: copy the whole folder ./libretrv proxy wrote"
done
[[ -n $ROOT || $EUID -eq 0 ]] || die "run it as root: sudo ./setup.sh"

install_packages() {
	if [[ -n $ROOT ]]; then
		sys apt-get install -y wireguard-tools nftables caddy
		return
	fi
	if command -v apt-get >/dev/null; then
		export DEBIAN_FRONTEND=noninteractive
		apt-get update -q
		apt-get install -y -q wireguard-tools nftables
		if ! command -v caddy >/dev/null && ! apt-get install -y -q caddy; then
			say "caddy is not in this release's archive: adding Caddy's own apt repository (caddyserver.com/docs/install)"
			apt-get install -y -q debian-keyring debian-archive-keyring apt-transport-https curl gnupg
			curl -1sLf https://dl.cloudsmith.io/public/caddy/stable/gpg.key |
				gpg --dearmor --yes -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
			curl -1sLf https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt >/etc/apt/sources.list.d/caddy-stable.list
			chmod o+r /usr/share/keyrings/caddy-stable-archive-keyring.gpg /etc/apt/sources.list.d/caddy-stable.list
			apt-get update -q
			apt-get install -y -q caddy
		fi
	fi
	local tool
	for tool in wg-quick nft caddy; do
		command -v "$tool" >/dev/null || die "$tool is missing: install wireguard-tools, nftables and caddy, then run this again"
	done
}

# put MODE SOURCE DEST: installs a file, keeping one it did not write as DEST.before-libretrv.
put() {
	local mode=$1 src=$2 dest=$ROOT$3
	mkdir -p -- "$(dirname -- "$dest")"
	if [[ -f $dest ]] && ! cmp -s -- "$src" "$dest" && ! grep -q libretrv -- "$dest"; then
		cp -p -- "$dest" "$dest.before-libretrv"
		say "kept the old $3 as $3.before-libretrv"
	fi
	install -m "$mode" -- "$src" "$dest"
}

install_packages

pub_if=${PUBLIC_IF-}
if [[ -z $pub_if ]]; then
	read -r pub_if < <(ip -4 route show default 2>/dev/null | awk '{ for (i = 1; i < NF; i++) if ($i == "dev") print $(i + 1) }') || true
fi
[[ -n $pub_if ]] || die "no default route to take the public interface from: sudo PUBLIC_IF=<interface> ./setup.sh"
port=$(sed -n 's/^ListenPort = \([0-9]*\)$/\1/p' trv0.conf)
peer=$(sed -n 's/^AllowedIPs = \([0-9.]*\)\/32$/\1/p' trv0.conf)
[[ -n $port && -n $peer ]] || die "trv0.conf lacks its ListenPort or the peer's AllowedIPs"
say "public interface $pub_if, tunnel on UDP $port to trvd at $peer"

put 0600 trv0.conf /etc/wireguard/trv0.conf
put 0644 sysctl.conf /etc/sysctl.d/90-trvd-forward.conf
sys sysctl -q -p /etc/sysctl.d/90-trvd-forward.conf

sed "s|@PUBLIC_IF@|$pub_if|g" forward.nft >forward.rendered.nft
nft -c -f forward.rendered.nft || die "nft refuses the forward table (forward.rendered.nft)"
put 0644 forward.rendered.nft /etc/nftables.d/trvd-forward.nft
rm -f forward.rendered.nft
put 0644 trvd-forward.service /etc/systemd/system/trvd-forward.service

put 0644 Caddyfile /etc/caddy/Caddyfile
if command -v caddy >/dev/null; then
	caddy validate --adapter caddyfile --config "$ROOT/etc/caddy/Caddyfile" >/dev/null || die "caddy refuses /etc/caddy/Caddyfile"
fi

# ufw's forward policy drops what it does not allow, the forwarded players included.
if [[ -n $ROOT ]] || { command -v ufw >/dev/null && [[ $(ufw status 2>/dev/null) == *"Status: active"* ]]; }; then
	sys ufw allow "$port/udp"
	sys ufw allow 80/tcp
	sys ufw allow 443/tcp
	sys ufw route allow in on "$pub_if" out on trv0 to "$peer" port 6560 proto tcp
	sys ufw route allow in on "$pub_if" out on trv0 to "$peer" port 37001:37999 proto tcp
fi

sys systemctl daemon-reload
sys systemctl enable wg-quick@trv0 trvd-forward.service caddy
sys systemctl restart wg-quick@trv0 trvd-forward.service
sys systemctl reload-or-restart caddy

say "done. Open UDP $port and TCP 80, 443, 6560 and 37001-37999 in the provider's firewall too."
say "once the trvd machine's tunnel is up, 'wg show trv0' shows its handshake; from anywhere,"
say "'nc -vz <this server's address> 6560' reaches trvd."
