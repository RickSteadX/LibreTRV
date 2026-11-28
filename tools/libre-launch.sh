#!/usr/bin/env bash
# libre-launch.sh: starts TRV against a LibreTRV server, under Steam's Proton, with the game's own
# login window: no Glyph, no ticket file and no hosts edit (docs/runbooks/players.md).
#
#   libre-launch.sh [--dry-run | --print-args]
#
# It reads libre-server.cfg beside it (AUTH_URL, AS_ADDRESS; `trvd auth kit` writes it) and, when
# server.pem is there, has the client run the server's key exchange with it. It finds
# Trove_x64.exe in $TROVE_DIR, in the folder it remembered, or in Steam's libraries, and asks once
# when it finds none. --dry-run prints the command line and starts nothing; --print-args prints
# only the game's arguments, one a line. Overrides: TROVE_DIR, PROTON, STEAM_COMPAT_DATA_PATH,
# STEAM_COMPAT_CLIENT_INSTALL_PATH.
set -euo pipefail

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
mode=run
case ${1-} in
'') ;;
--dry-run) mode=dry ;;
--print-args) mode=args ;;
*)
	echo "usage: libre-launch.sh [--dry-run | --print-args]" >&2
	exit 2
	;;
esac

die() {
	echo "libre-launch: $*" >&2
	exit 1
}

# KEY=VALUE lines of libre-server.cfg; read, never sourced.
cfg_value() {
	sed -nE "s/^[[:space:]]*$1[[:space:]]*=[[:space:]]*([^[:space:]]+)[[:space:]]*$/\1/p" "$here/libre-server.cfg" | tail -n 1
}
[[ -r $here/libre-server.cfg ]] || die "libre-server.cfg is missing beside this script; ask your server's admin for the kit"
auth_url=$(cfg_value AUTH_URL)
as_address=$(cfg_value AS_ADDRESS)
[[ $auth_url =~ ^https?://[^/?#@[:space:]]+$ ]] || die "AUTH_URL in libre-server.cfg must be http(s)://host[:port]"
[[ $as_address =~ ^[^/[:space:]]+:[0-9]+$ ]] || die "AS_ADDRESS in libre-server.cfg must be host:port"

steam_roots() {
	local root
	for root in "${STEAM_COMPAT_CLIENT_INSTALL_PATH-}" "$HOME/.local/share/Steam" "$HOME/.steam/steam" \
		"$HOME/.var/app/com.valvesoftware.Steam/.local/share/Steam"; do
		[[ -n $root && -d $root/steamapps ]] && printf '%s\n' "$root"
	done
	return 0
}

# Every Steam library folder: the roots and the paths libraryfolders.vdf lists.
steam_libraries() {
	local root
	while IFS= read -r root; do
		printf '%s\n' "$root"
		[[ -r $root/steamapps/libraryfolders.vdf ]] &&
			sed -nE 's/^[[:space:]]*"path"[[:space:]]+"([^"]+)".*/\1/p' "$root/steamapps/libraryfolders.vdf"
	done < <(steam_roots)
	return 0
}

remembered="${XDG_CONFIG_HOME:-$HOME/.config}/libretrv/trove-dir"
find_trove() {
	local dir lib
	for dir in "${TROVE_DIR-}" "$(cat "$remembered" 2>/dev/null || true)"; do
		[[ -n $dir && -f $dir/Trove_x64.exe ]] && {
			printf '%s\n' "$dir"
			return 0
		}
	done
	while IFS= read -r lib; do
		for dir in "$lib/steamapps/common/Trove/Games/Trove/Live" \
			"$lib/steamapps/compatdata/304050/pfx/drive_c/Program Files (x86)/Glyph/Games/Trove/Live"; do
			[[ -f $dir/Trove_x64.exe ]] && {
				printf '%s\n' "$dir"
				return 0
			}
		done
	done < <(steam_libraries)
	return 1
}

if ! trove=$(find_trove); then
	[[ -t 0 && $mode == run ]] || die "Trove_x64.exe not found; set TROVE_DIR to the folder that holds it"
	read -r -p "Folder that holds Trove_x64.exe (Games/Trove/Live): " trove
	[[ -f $trove/Trove_x64.exe ]] || die "no Trove_x64.exe in $trove"
	mkdir -p -- "$(dirname -- "$remembered")"
	printf '%s\n' "$trove" >"$remembered"
fi

# A path as the game under Proton sees it: Z: is the Linux root.
winpath() { printf 'Z:%s' "$1" | tr / '\\'; }

game_args=(
	-C "[Auth] ServerAddress = $auth_url"
	-C "[Auth] ChannelId = 131"
	-C "[AuthServer] Address = $as_address"
)
if [[ -f $here/server.pem ]]; then
	game_args+=(-C "[KeyExchange] PublicKeyFile = $(winpath "$here/server.pem")")
fi

if [[ $mode == args ]]; then
	printf '%s\n' "${game_args[@]}"
	exit 0
fi

proton=${PROTON-}
if [[ -z $proton ]]; then
	while IFS= read -r lib; do
		for candidate in "$lib/steamapps/common/Proton - Experimental/proton" "$lib"/steamapps/common/Proton*/proton; do
			[[ -x $candidate ]] && proton=$candidate && break 2
		done
	done < <(steam_libraries)
fi
[[ -n $proton ]] || die "no Proton found; set PROTON to its 'proton' script"
compat=${STEAM_COMPAT_DATA_PATH-}
if [[ -z $compat ]]; then
	while IFS= read -r lib; do
		[[ -d $lib/steamapps/compatdata/304050 ]] && compat=$lib/steamapps/compatdata/304050 && break
	done < <(steam_libraries)
fi
[[ -n $compat ]] || die "Trove's Proton prefix (compatdata/304050) not found; set STEAM_COMPAT_DATA_PATH"
client=${STEAM_COMPAT_CLIENT_INSTALL_PATH:-$(steam_roots | head -n 1)}

command=("$proton" run "$trove/Trove_x64.exe" "${game_args[@]}")
if [[ $mode == dry ]]; then
	printf 'cd %q\n' "$trove"
	printf 'STEAM_COMPAT_DATA_PATH=%q STEAM_COMPAT_CLIENT_INSTALL_PATH=%q' "$compat" "$client"
	printf ' %q' "${command[@]}"
	printf '\n'
	exit 0
fi
cd -- "$trove"
export STEAM_COMPAT_DATA_PATH=$compat STEAM_COMPAT_CLIENT_INSTALL_PATH=$client
exec "${command[@]}"
