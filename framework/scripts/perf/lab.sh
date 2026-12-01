#!/bin/sh
# Prepares Linux lab machines for Facade performance runs. Runs on the machine that holds this repository and
# reaches the lab machines over ssh, as an admin user with passwordless sudo.
# Usage: [ON=<machine>] lab.sh <manifest> <command> [<arguments>]
#   users                      make the runner and target users on each machine; check every login
#   toolchain                  install build tools and the pinned Rust toolchain for the runner
#   ship <commit> [<features>] copy <commit> of this repository and build release programs as the runner, with the
#                              given Cargo features (for example facade/perf,facade-relay/perf); several ships to
#                              one machine run one after another, as they share its upload folder
#   release <version> <home>...  install a public Framework release into the runner's test homes
#   delay setup|<rtt ms>|off|status|measure|teardown
#                              a network namespace on the delay machine with its own sshd; <rtt ms> delays only
#                              the traffic to its address, by half the round trip in each direction; the
#                              runner there may switch it with sudo /usr/local/lib/facade-perf/delay.sh
#   install <home> [<user>] [<build>]
#                              install a build of the runner (the latest by default, or the folder <build> in its
#                              builds) into the test home <home>, an absolute path, of <user>, the runner by
#                              default; the programs stay beside it in <home>.programs
#   install-release <version> <home> [<user>]
#                              install the release the runner downloaded with `release` into the test home <home>
#                              of <user>, with the release's own installer; the package stays in <home>.package
#   fakecli <machine> <user> <machine>...
#                              copy facade-fakecli from the runner's latest build on the first machine to
#                              ~/.local/bin of <user> on the others, the login PATH of the fake CLI rule
#   run <command>              run a shell command as the runner
# toolchain, ship, release, install, install-release and run act on every runner machine, or on ON alone.
# The manifest is a shell file kept outside the repository; manifest.example lists its settings.
set -eu
usage() { sed -n '/^set -eu/q;2,$s/^# \{0,1\}//p' "$0" >&2; exit 2; }
[ "$#" -ge 2 ] || usage
manifest=$1
command=$2
shift 2
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
repo=$(CDPATH='' cd -- "$here/../../.." && pwd -P)
case "$manifest" in /*) ;; *) manifest=./$manifest ;; esac
. "$manifest"
: "${ADMIN_USER:?}" "${ADMIN_KEY:?}" "${KEYS:?}" "${RUNNERS:?}" "${RUNNER:?}" "${TARGET:?}" "${MACHINES:?}" "${ROOT:?}"
on=${ON:-$RUNNERS}
known_hosts=${KNOWN_HOSTS:-$HOME/.ssh/known_hosts}
lib=/usr/local/lib/facade-perf
upload=facade-perf-upload

value() { eval "printf '%s' \"\${$1_$2-}\""; }
address() {
	a=$(value HOST "$1")
	[ -n "$a" ] || { echo "the manifest has no HOST_$1" >&2; exit 2; }
	printf '%s' "$a"
}
ssh_options() {
	printf '%s\n' -F /dev/null -o "UserKnownHostsFile=$known_hosts" -o GlobalKnownHostsFile=/dev/null \
		-o StrictHostKeyChecking=yes -o BatchMode=yes -o IdentitiesOnly=yes -o ConnectTimeout=10
}
admin() {
	m=$1
	shift
	# shellcheck disable=SC2046
	ssh $(ssh_options) -i "$ADMIN_KEY" "$ADMIN_USER@$(address "$m")" "$@"
}
send() {
	m=$1
	shift
	admin "$m" "rm -rf $upload && mkdir -m 700 $upload"
	# shellcheck disable=SC2046
	scp -q $(ssh_options) -i "$ADMIN_KEY" "$@" "$ADMIN_USER@$(address "$m"):$upload/"
}
# Installs the machine-side scripts where every user can run them.
scripts() {
	send "$1" "$here/user.sh" "$here/build.sh" "$here/release.sh" "$here/delay.sh"
	admin "$1" "sudo install -d -m 755 $lib && sudo install -m 755 $upload/*.sh $lib/ && rm -rf $upload"
}
# runner <machine> <command>: runs a shell command, without single quotes, as the runner in its home.
runner() {
	m=$1
	shift
	admin "$m" "sudo -u $RUNNER -H sh -c 'cd && $*'"
}
# trust <machine> <address>: the runner on <machine> records the host key it sees at <address> and logs in there.
trust() {
	runner "$1" "touch .ssh/known_hosts && (ssh-keygen -F $2 >/dev/null || ssh-keyscan -T 5 -t ed25519 $2 2>/dev/null >>.ssh/known_hosts) && ssh -o BatchMode=yes $TARGET@$2 true && echo $RUNNER@$1 to $TARGET@$2: ok"
}
runner_root() { printf '~%s/%s' "$RUNNER" "$ROOT"; }

users() {
	tmp=$(mktemp -d "${TMPDIR:-/tmp}/facade-perf-lab.XXXXXX")
	trap 'rm -rf "${tmp:?}"' EXIT
	for m in $MACHINES; do
		scripts "$m"
		for u in $(value USERS "$m"); do
			cp "$KEYS/${u}_ed25519.pub" "$tmp/$u.keys"
			# Every other user accepts the runner's own key.
			[ "$u" = "$RUNNER" ] || cat "$KEYS/${RUNNER}_id_ed25519.pub" >>"$tmp/$u.keys"
			if [ "$u" = "$RUNNER" ]; then
				send "$m" "$tmp/$u.keys" "$KEYS/${RUNNER}_id_ed25519"
				admin "$m" "sudo $lib/user.sh $u $upload/$u.keys $upload/${RUNNER}_id_ed25519; rc=\$?; rm -rf $upload; exit \$rc"
			else
				send "$m" "$tmp/$u.keys"
				admin "$m" "sudo $lib/user.sh $u $upload/$u.keys; rc=\$?; rm -rf $upload; exit \$rc"
			fi
		done
	done
	# Each runner trusts each target's host key as seen on the lab network, then logs in to each target.
	for r in $RUNNERS; do
		for m in $MACHINES; do
			case " $(value USERS "$m") " in *" $TARGET "*) ;; *) continue ;; esac
			a=$(value INTERNAL "$m")
			trust "$r" "${a:-$(address "$m")}"
		done
	done
	for m in $MACHINES; do
		for u in $(value USERS "$m"); do
			# shellcheck disable=SC2046
			ssh $(ssh_options) -i "$KEYS/${u}_ed25519" "$u@$(address "$m")" true
			echo "$u@$m by key: ok"
		done
	done
}

case "$command" in
users) users ;;
toolchain)
	channel=$(sed -n 's/^channel = "\(.*\)"/\1/p' "$repo/framework/rust-toolchain.toml")
	for m in $on; do
		scripts "$m"
		admin "$m" 'sudo DEBIAN_FRONTEND=noninteractive apt-get -qq update && sudo DEBIAN_FRONTEND=noninteractive apt-get -qq install -y build-essential pkg-config curl ca-certificates iproute2 >/dev/null'
		runner "$m" "[ -x .cargo/bin/rustup ] || curl -fsSL --proto =https --tlsv1.2 https://sh.rustup.rs | sh -s -- -q -y --no-modify-path --profile minimal --default-toolchain $channel; .cargo/bin/rustup toolchain install $channel --profile minimal -c rustfmt -c clippy >/dev/null 2>&1; .cargo/bin/rustc +$channel --version"
	done
	;;
ship)
	[ "$#" -ge 1 ] || usage
	commit=$(git -C "$repo" rev-parse --verify "$1^{commit}")
	features=${2:-}
	stamp="$(git -C "$repo" log -1 --format=%ct "$commit").$commit"
	tmp=$(mktemp -d "${TMPDIR:-/tmp}/facade-perf-lab.XXXXXX")
	trap 'rm -rf "${tmp:?}"' EXIT
	git -C "$repo" archive --format=tar.gz -o "$tmp/source.tar.gz" "$commit"
	root=$(runner_root)
	for m in $on; do
		scripts "$m"
		send "$m" "$tmp/source.tar.gz"
		admin "$m" "sudo install -d -o $RUNNER -g \$(id -gn $RUNNER) $root $root/upload && sudo install -m 644 -o $RUNNER $upload/source.tar.gz $root/upload/$commit.tar.gz && rm -rf $upload"
		runner "$m" "$lib/build.sh $ROOT $ROOT/upload/$commit.tar.gz $stamp $features"
	done
	;;
release)
	[ "$#" -ge 2 ] || usage
	for m in $on; do
		scripts "$m"
		runner "$m" "$lib/release.sh $ROOT $*"
	done
	;;
delay)
	[ "$#" -ge 1 ] || usage
	: "${DELAY_ON:?}" "${NS_HOST_ADDR:?}" "${NS_ADDR:?}"
	case "$1" in
	setup)
		scripts "$DELAY_ON"
		admin "$DELAY_ON" "sudo $lib/delay.sh setup $NS_HOST_ADDR $NS_ADDR"
		# The runner switches the delay itself between cells: sudo $lib/delay.sh <rtt ms> <namespace address>.
		admin "$DELAY_ON" "printf '%s\\n' '$RUNNER ALL=(root) NOPASSWD: $lib/delay.sh' >facade-perf-sudoers && sudo visudo -cqf facade-perf-sudoers && sudo install -m 440 facade-perf-sudoers /etc/sudoers.d/facade-perf-delay; rc=\$?; rm -f facade-perf-sudoers; exit \$rc"
		trust "$DELAY_ON" "$NS_ADDR"
		;;
	measure)
		# For each setting: ping, and the wall time of ten `ssh <target> true` logins by the runner (milliseconds).
		for rtt in off 30 120 150; do
			echo "== $rtt"
			admin "$DELAY_ON" "sudo $lib/delay.sh $rtt $NS_ADDR | grep '^ping'"
			runner "$DELAY_ON" "printf ssh-true-ms:; for i in 1 2 3 4 5 6 7 8 9 10; do a=\$(date +%s%N); ssh -o BatchMode=yes -o ControlPath=none $TARGET@$NS_ADDR true; b=\$(date +%s%N); echo \$(((b - a) / 1000000)); done | sort -n | paste -s -d,"
		done
		admin "$DELAY_ON" "sudo $lib/delay.sh off $NS_ADDR >/dev/null"
		;;
	*) admin "$DELAY_ON" "sudo $lib/delay.sh $1 $NS_ADDR" ;;
	esac
	;;
install)
	[ "$#" -ge 1 ] || usage
	home=$1
	user=${2:-$RUNNER}
	build=${3:+builds/$3}
	case "$home" in /*) ;; *) usage ;; esac
	case "$home$user$build" in *[!A-Za-z0-9/._@+-]* | *..*) echo "bad home, user or build" >&2; exit 2 ;; esac
	for m in $on; do
		admin "$m" "set -e; from=\$(sudo readlink -e $(runner_root)/${build:-bin}); g=\$(id -gn $user)
			sudo rm -rf '$home.programs' && sudo -u $user mkdir -p '$home.programs'
			sudo find \$from -maxdepth 1 -type f -perm -u+x -exec install -o $user -g \$g -m 755 {} '$home.programs/' ';'
			sudo install -o $user -g \$g -m 644 \$from/BUILD '$home.programs/'
			sudo -u $user -H env -i HOME=\$(getent passwd $user | cut -d: -f6) PATH=/usr/bin:/bin FACADE_HOME='$home' '$home.programs/facade' daemon --install-only
			echo \"$user@$m $home: \$(sudo -u $user env -i FACADE_HOME='$home' '$home/framework/bin/facade' --version)\""
	done
	;;
install-release)
	[ "$#" -ge 2 ] || usage
	version=$1
	home=$2
	user=${3:-$RUNNER}
	case "$home" in /*) ;; *) usage ;; esac
	case "$version$home$user" in *[!A-Za-z0-9/._-]* | *..*) echo "bad version, home or user" >&2; exit 2 ;; esac
	for m in $on; do
		admin "$m" "set -e; from=$(runner_root)/releases/$version; g=\$(id -gn $user)
			sudo rm -rf '$home.package' && sudo -u $user mkdir -p '$home.package' '$home.package/tmp'
			sudo find \$from -maxdepth 1 -type f ! -name 'RECEIPT*' -exec install -o $user -g \$g -m 644 {} '$home.package/' ';'
			sudo -u $user -H env -i HOME=\$(getent passwd $user | cut -d: -f6) PATH=/usr/local/bin:/usr/bin:/bin FACADE_HOME='$home' TMPDIR='$home.package/tmp' sh '$home.package/install.sh' --version $version --expected-build \$(sudo cat \$from/facade-framework-version.txt) --package '$home.package/'facade-framework-linux-\$(uname -m | sed 's/x86_64/x64/;s/aarch64/arm64/').tar.gz --no-path --no-activate
			echo \"$user@$m $home: \$(sudo -u $user env -i FACADE_HOME='$home' '$home/framework/bin/facade' --version)\""
	done
	;;
fakecli)
	[ "$#" -ge 3 ] || usage
	from=$1
	user=$2
	shift 2
	case "$user" in '' | *[!a-z0-9_-]*) usage ;; esac
	tmp=$(mktemp -d "${TMPDIR:-/tmp}/facade-perf-lab.XXXXXX")
	trap 'rm -rf "${tmp:?}"' EXIT
	admin "$from" "sudo cat $(runner_root)/bin/facade-fakecli" >"$tmp/facade-fakecli"
	for m in "$@"; do
		send "$m" "$tmp/facade-fakecli"
		admin "$m" "set -e; g=\$(id -gn $user); h=\$(getent passwd $user | cut -d: -f6)
			sudo install -d -o $user -g \$g \$h/.local \$h/.local/bin
			sudo install -o $user -g \$g -m 755 $upload/facade-fakecli \$h/.local/bin/; rm -rf $upload
			echo \"$user@$m: \$(sudo -u $user -i sh -c 'command -v facade-fakecli')\""
	done
	;;
run)
	[ "$#" -ge 1 ] || usage
	for m in $on; do runner "$m" "$*"; done
	;;
*) usage ;;
esac
