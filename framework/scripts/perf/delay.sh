#!/bin/sh
# A fixed-delay route on one Linux machine: a network namespace with its own sshd, reached over a veth pair. netem on
# both ends of the pair delays each direction by half the round trip, so only traffic to the namespace address is
# delayed. Runs as root.
# Usage: delay.sh setup <host address> <namespace address>   the pair gets a /30 between the two addresses
#        delay.sh <rtt ms>|off|status|teardown <namespace address>
set -eu
ns=facade-perf
host_if=fperf-h
ns_if=fperf-n
unit=facade-perf-sshd
[ "$#" -ge 2 ] || { sed -n '5,6p' "$0" | sed 's/^# //' >&2; exit 2; }

ping_summary() { ping -c "${1:-10}" -i 0.2 -q "$2" | sed -n 's/^rtt /ping /p'; }
qdisc() {
	tc qdisc show dev "$host_if" | sed 's/^/host side: /'
	ip netns exec "$ns" tc qdisc show dev "$ns_if" | sed 's/^/namespace side: /'
}

case "$1" in
setup)
	[ "$#" -eq 3 ] || exit 2
	host=$2
	addr=$3
	ip netns list | grep -qw "^$ns" || ip netns add "$ns"
	ip link show "$host_if" >/dev/null 2>&1 || ip link add "$host_if" type veth peer name "$ns_if" netns "$ns"
	ip addr replace "$host/30" dev "$host_if"
	ip link set "$host_if" up
	ip -n "$ns" addr replace "$addr/30" dev "$ns_if"
	ip -n "$ns" link set "$ns_if" up
	ip -n "$ns" link set lo up
	mkdir -p /run/sshd
	# A running sshd rereads its settings, such as users added since it started.
	if systemctl is-active --quiet "$unit"; then
		systemctl kill --signal=HUP --kill-whom=main "$unit"
	else
		systemd-run --quiet --unit="$unit" --property=Restart=on-failure \
			ip netns exec "$ns" /usr/sbin/sshd -D -o "ListenAddress=$addr:22" -o "PidFile=/run/$unit.pid"
	fi
	sleep 0.5
	i=0
	until ip netns exec "$ns" ss -Hltn "sport = :22" | grep -q .; do
		i=$((i + 1))
		[ "$i" -lt 50 ] || { echo "the namespace sshd does not listen" >&2; exit 1; }
		sleep 0.1
	done
	echo "route ready: $host -> $addr:22"
	;;
off)
	tc qdisc del dev "$host_if" root 2>/dev/null || true
	ip netns exec "$ns" tc qdisc del dev "$ns_if" root 2>/dev/null || true
	qdisc
	ping_summary 10 "$2"
	;;
status)
	systemctl is-active "$unit"
	qdisc
	ping_summary 10 "$2"
	;;
teardown)
	systemctl stop "$unit" 2>/dev/null || true
	ip link del "$host_if" 2>/dev/null || true
	ip netns del "$ns" 2>/dev/null || true
	echo "route removed"
	;;
*[!0-9]* | '') echo "unknown command: $1" >&2; exit 2 ;;
*)
	half=$(awk -v r="$1" 'BEGIN { printf "%.1f", r / 2 }')
	tc qdisc replace dev "$host_if" root netem delay "${half}ms" limit 100000
	ip netns exec "$ns" tc qdisc replace dev "$ns_if" root netem delay "${half}ms" limit 100000
	qdisc
	ping_summary 10 "$2"
	;;
esac
