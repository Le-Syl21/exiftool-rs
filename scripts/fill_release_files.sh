#!/bin/sh
# Complete a tree of ExifTool's repository with the files of the release
# that its tag lacks: those its MANIFEST lists and the tree does not have
# (13.66: lib/Image/ExifTool/Vivo.pm). They come from the release's
# tarball on SourceForge, which keeps every release.
#   sh scripts/fill_release_files.sh EXIFTOOL_TREE VERSION
# The tree is given by a relative path on Windows (GNU tar there takes
# "D:" for a host name).
set -eu
tree=${1:?usage: fill_release_files.sh EXIFTOOL_TREE VERSION}
ver=${2:?usage: fill_release_files.sh EXIFTOOL_TREE VERSION}
missing=$(cd "$tree" && while read -r f _; do [ -e "$f" ] || echo "$f"; done < MANIFEST)
[ -n "$missing" ] || exit 0
echo "Taken from the release tarball: $missing"
tmp="$tree.release"
mkdir -p "$tmp"
curl -fsSL "https://sourceforge.net/projects/exiftool/files/Image-ExifTool-$ver.tar.gz/download" | tar xz -C "$tmp"
for f in $missing; do
    mkdir -p "$tree/$(dirname "$f")"
    cp "$tmp/Image-ExifTool-$ver/$f" "$tree/$f"
done
rm -rf "$tmp"
