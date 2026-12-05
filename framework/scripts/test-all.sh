#!/bin/sh
# Runs every test of the workspace in an empty temporary folder of its own, then lists any process the run left behind
# and anything a test wrote to the home folder.
# Usage: scripts/test-all.sh [<log> [-- <cargo test arguments>]]
# The tests run with HOME and a fallback FACADE_HOME in the temporary folder. Each scenario sets its own FACADE_HOME.
# Writes to the fallback home are reported; cargo and rustup keep their own folders. The log,
# target/test-all.log by default, gets the commit, cargo's exit code, how many tests passed and failed, the first
# failures, what was written to the home folder, and the leftover check. <log>.full gets cargo's output.
# A selected run puts stderr into <log>.stderr so child diagnostics leave libtest's result rows intact. Exits 1
# when a test failed, a test wrote to the home folder, or a process was left; the temporary folder then stays for a
# look.
set -u
framework=$(cd "$(dirname "$0")/.." && pwd -P) || exit 2
log=${1:-$framework/target/test-all.log}
selected=false
progress=false
if [ "$#" -le 1 ]; then
	if [ "${TEST_ALL_PROGRESS:-0}" = 1 ]; then
		progress=true
		set -- --workspace --no-fail-fast
	else
		set -- -q --workspace --no-fail-fast
	fi
else
	shift
	if [ "$1" != -- ] || [ "$#" -lt 2 ]; then
		echo 'usage: scripts/test-all.sh [<log> [-- <cargo test arguments>]]' >&2
		exit 2
	fi
	shift
	selected=true
fi
tmp=$(mktemp -d "${TMPDIR:-/tmp}/facade-test-all.XXXXXX") || exit 2
for name in $(env | cut -d= -f1 | grep -E '^(FACADE_|CLAUDE_)[A-Za-z0-9_]*$'); do
	unset "$name"
done
# Git's own list of the variables that tie a command to one repository, such as the GIT_DIR that `git rebase -x`
# passes on: inherited, they would point every test's Git at that repository.
unset $(git rev-parse --local-env-vars)
# rustup puts cargo here; a non-interactive shell may not have it on its PATH.
[ -d "${CARGO_HOME:-$HOME/.cargo}/bin" ] && PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
export GIT_CONFIG_GLOBAL="$tmp/gitconfig"
printf '[user]\n    name = Facade Framework QA\n    email = qa@example.invalid\n' > "$GIT_CONFIG_GLOBAL"
mkdir -p "$tmp/home"
cd "$framework" || exit 2
mkdir -p "$(dirname "$log")"
echo "== start $(date '+%Y-%m-%d %H:%M') $(git rev-parse --short HEAD) changed-files=$(git status --porcelain -- . | wc -l | tr -d ' ')" > "$log"
run_cargo() { HOME=$tmp/home FACADE_HOME=$tmp/home/.facade TMPDIR=$tmp cargo test "$@"; }
if "$progress"; then
	HOME=$tmp/home FACADE_HOME=$tmp/home/.facade TMPDIR=$tmp \
		python3 -B "$framework/scripts/test-progress.py" "$log.full" cargo test "$@" -- -Z unstable-options --format=json
elif "$selected"; then
	run_cargo "$@" > "$log.full" 2> "$log.stderr"
else
	run_cargo "$@" > "$log.full" 2>&1
fi
tests=$?
echo "tests exit $tests" >> "$log"
grep -E "^test result" "$log.full" | awk '{ p += $4; f += $6 } END { print "passed", p, "failed", f }' >> "$log"
grep -E "^---- " "$log.full" | head -20 >> "$log"
written=$(cd "$tmp/home" && find . -mindepth 1 | head -20)
if [ -n "$written" ]; then
	printf 'written to the home folder:\n%s\n' "$written" >> "$log"
else
	echo "nothing written to the home folder" >> "$log"
fi
"$framework/scripts/leftovers.sh" "$tmp" "$framework" > "$log.left" 2>&1
left=$?
head -20 "$log.left" >> "$log"
rm -f "$log.left"
echo "== end $(date '+%Y-%m-%d %H:%M')" >> "$log"
cat "$log"
if [ "$tests" -eq 0 ] && [ -z "$written" ] && [ "$left" -eq 0 ]; then
	rm -rf "${tmp:?}" && exit 0
fi
echo "kept $tmp"
exit 1
