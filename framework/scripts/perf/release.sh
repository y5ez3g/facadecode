#!/bin/sh
# Installs a public Facade Framework release into test homes, the way the release check installs one: the release's
# own install.sh, its package and SHA256SUMS, FACADE_HOME set, no PATH change and no activation.
# Runs as the user who measures, on Linux or macOS.
# Usage: release.sh <root> <version> <home>...
# <root> is relative to the home folder unless absolute. The download stays in <root>/releases/<version>/, each test
# home is <root>/homes/<home>, and <root>/releases/<version>/RECEIPT records the package hash and what Facade reports.
set -eu
[ "$#" -ge 3 ] || { echo 'Usage: release.sh <root> <version> <home>...' >&2; exit 2; }
root=$1
version=$2
shift 2
case "$root" in /*) ;; *) root=$HOME/$root ;; esac
case "$version" in '' | *[!0-9.]*) echo "bad version: $version" >&2; exit 2 ;; esac
case "$(uname -s)" in Linux) os=linux ;; Darwin) os=darwin ;; *) echo 'Linux or macOS only' >&2; exit 2 ;; esac
case "$(uname -m)" in x86_64 | amd64) arch=x64 ;; aarch64 | arm64) arch=arm64 ;; *) echo 'unknown CPU' >&2; exit 2 ;; esac
asset=facade-framework-$os-$arch.tar.gz
url=${FACADE_RELEASES:-https://github.com/y5ez3g/facadecode/releases/download}/framework/$version
dir=$root/releases/$version
mkdir -p "$dir"
for file in install.sh SHA256SUMS facade-framework-version.txt "$asset"; do
	[ -s "$dir/$file" ] || curl -fsSL --retry 3 -o "$dir/$file" "$url/$file"
done
sum() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
hash=$(sum "$dir/$asset")
grep -qx "$hash  $asset" "$dir/SHA256SUMS" || { echo "$asset does not match SHA256SUMS" >&2; exit 1; }
build=$(cat "$dir/facade-framework-version.txt")

receipt=$dir/RECEIPT
{
	echo "version=$version"
	echo "package=$asset"
	echo "sha256=$hash"
	echo "build=$build"
} >"$receipt"
for name in "$@"; do
	case "$name" in '' | */* | .*) echo "bad home name: $name" >&2; exit 2 ;; esac
	home=$root/homes/$name
	work=$(mktemp -d "${TMPDIR:-/tmp}/facade-release.XXXXXX")
	env -i HOME="$HOME" PATH=/usr/local/bin:/usr/bin:/bin FACADE_HOME="$home" TMPDIR="$work" \
		sh "$dir/install.sh" --version "$version" --expected-build "$build" --package "$dir/$asset" --no-path --no-activate
	rm -rf "${work:?}"
	reported=$(env -i HOME="$HOME" PATH=/usr/bin:/bin FACADE_HOME="$home" "$home/framework/bin/facade" --version)
	[ "$reported" = "facade $build" ] || { echo "$name reports $reported" >&2; exit 1; }
	echo "home $name: $reported" >>"$receipt"
done
cat "$receipt"
