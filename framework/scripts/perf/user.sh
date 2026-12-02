#!/bin/sh
# Makes a login user for performance runs on a Linux machine, or updates one. Runs as root.
# Usage: user.sh <user> <authorized keys file> [<private key for the user's own logins>]
# The keys file replaces the user's authorized_keys. sshd lets the user in through its own drop-in file, next to
# the machine's other settings, which stay as they are.
set -eu
[ "$#" -ge 2 ] || { echo 'Usage: user.sh <user> <authorized keys file> [<identity>]' >&2; exit 2; }
user=$1
keys=$2
identity=${3:-}
case "$user" in '' | *[!a-z0-9_-]*) echo "bad user name: $user" >&2; exit 2 ;; esac
id "$user" >/dev/null 2>&1 || useradd --create-home --shell /bin/bash "$user"
home=$(getent passwd "$user" | cut -d: -f6)
group=$(id -gn "$user")
install -d -m 700 -o "$user" -g "$group" "$home/.ssh"
install -m 600 -o "$user" -g "$group" "$keys" "$home/.ssh/authorized_keys"
if [ -n "$identity" ]; then
	install -m 600 -o "$user" -g "$group" "$identity" "$home/.ssh/id_ed25519"
	ssh-keygen -y -f "$home/.ssh/id_ed25519" >"$home/.ssh/id_ed25519.pub"
	chown "$user:$group" "$home/.ssh/id_ed25519.pub"
fi

conf=/etc/ssh/sshd_config.d/10-facade-perf.conf
users=$(sed -n 's/^AllowUsers //p' "$conf" 2>/dev/null || true)
case " $users " in
*" $user "*) ;;
*)
	[ ! -e "$conf" ] || cp "$conf" "$conf.before"
	printf 'AllowUsers %s\n' "${users:+$users }$user" >"$conf"
	chmod 644 "$conf"
	if ! sshd -t; then
		if [ -e "$conf.before" ]; then mv "$conf.before" "$conf"; else rm -f "$conf"; fi
		echo 'sshd rejected the new setting; restored the old one' >&2
		exit 1
	fi
	rm -f "$conf.before"
	systemctl reload ssh
	;;
esac
sshd -T 2>/dev/null | grep -qx "allowusers $user" || { echo "sshd does not list $user" >&2; exit 1; }
echo "user $user ready"
