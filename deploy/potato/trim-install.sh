#!/usr/bin/env bash
# Removes from a copy of the game install what trvd never reads, about 1.6 GB down
# to 0.9 GB, for a potato without a content pack (`trvd content-pack` makes a far smaller one).
#
#   deploy/potato/trim-install.sh DIR           lists what would go, and its size
#   deploy/potato/trim-install.sh DIR --apply   removes it
#
# DIR is a copy's Live folder (it holds Trove_x64.exe, manifest.txt and prefabs/). Never trim the
# install Steam or Glyph keeps up to date: the script refuses a path through steamapps or Glyph.
#
# What stays is what trvd reads (checked against every read of a whole start; docs/runbooks/
# potato.md). That is prefabs, blueprints, models and languages/en. Also ui and particles, whose
# names trvd lists and whose archives its index check wants on disk. manifest.txt and
# Trove_x64.exe stay for the build fingerprint and the framing key. Everything else goes:
# textures, audio, movies, fonts, shaders, the anti-cheat, the other languages, the client's
# DLLs and programs.
set -euo pipefail

usage() {
	echo "usage: deploy/potato/trim-install.sh DIR [--apply]" >&2
	exit 2
}
(($# >= 1 && $# <= 2)) || usage
apply=0
case ${2-} in
'') ;;
--apply) apply=1 ;;
*) usage ;;
esac
dir=$(readlink -f -- "$1")
for need in Trove_x64.exe manifest.txt prefabs; do
	if [[ ! -e $dir/$need ]]; then
		echo "$dir holds no $need: not a Live folder" >&2
		exit 1
	fi
done
case ${dir,,} in
*/steamapps/* | */glyph/*)
	echo "$dir is a kept install: trim a copy of it" >&2
	exit 1
	;;
esac

keep=(prefabs blueprints models ui particles languages manifest.txt Trove_x64.exe)
doomed=()
shopt -s dotglob nullglob
for item in "$dir"/*; do
	name=${item##*/}
	[[ " ${keep[*]} " == *" $name "* ]] || doomed+=("$item")
done
for item in "$dir"/languages/*; do
	[[ ${item##*/} == en ]] || doomed+=("$item")
done
if ((${#doomed[@]} == 0)); then
	echo "nothing to remove: $dir is trimmed"
	exit 0
fi
bytes=$(du -scbL -- "${doomed[@]}" | tail -1 | cut -f1)
for item in "${doomed[@]}"; do
	printf '%s\n' "${item#"$dir"/}"
done
echo "$((bytes >> 20)) MiB in ${#doomed[@]} items"
if ((apply)); then
	rm -rf --one-file-system -- "${doomed[@]}"
	echo "removed; left: $(du -shL -- "$dir" | cut -f1)"
else
	echo "dry run: add --apply to remove them"
fi
