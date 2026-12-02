#!/bin/sh
# Builds release programs from a source archive of this repository. Runs as the user who measures.
# Usage: build.sh <root> <archive> <build stamp> [<cargo features>]
# <root> is relative to the home folder unless absolute. The source goes to <root>/src/<commit>; facade, facade-mcp
# and the test programs go to <root>/builds/<commit>[@<features>]/ with a BUILD file, and <root>/bin then points at
# that folder. One target folder is shared by every build, so a newer commit rebuilds only what changed.
set -eu
[ "$#" -ge 3 ] || { echo 'Usage: build.sh <root> <archive> <build stamp> [<cargo features>]' >&2; exit 2; }
root=$1
archive=$2
stamp=$3
features=${4:-}
commit=${stamp#*.}
case "$commit" in '' | *[!0-9a-f]*) echo "bad build stamp: $stamp" >&2; exit 2 ;; esac
case "$root" in /*) ;; *) root=$HOME/$root ;; esac
case "$archive" in /*) ;; *) archive=$HOME/$archive ;; esac
[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"

src=$root/src/$commit
rm -rf "${src:?}"
mkdir -p "$src"
tar -xzf "$archive" -C "$src"
name=$commit
[ -z "$features" ] || name="$commit@$(printf '%s' "$features" | tr '/,' '.+')"

cd "$src/framework"
export CARGO_TARGET_DIR="$root/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export FACADE_BUILD="$stamp"
started=$(date +%s)
# facade, facade-mcp and every test program (facade-stress, facade-fakecli, ...).
programs="facade facade-mcp $(cd tests/src/bin && ls -- *.rs | sed 's/\.rs$//')"
cargo build --quiet --release --locked -p facade -p facade-relay -p facade-scenarios --bins \
	${features:+--features "$features"}

out=$root/builds/$name
rm -rf "${out:?}"
mkdir -p "$out"
for program in $programs; do
	cp "$CARGO_TARGET_DIR/release/$program" "$out/"
done
{
	echo "build=$stamp"
	echo "features=$features"
	echo "rustc=$(rustc --version)"
	echo "built=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
	echo "seconds=$(($(date +%s) - started))"
	echo "version=$("$out/facade" --version)"
} >"$out/BUILD"
ln -sfn "builds/$name" "$root/bin"
cat "$out/BUILD"
echo "programs: $out"
