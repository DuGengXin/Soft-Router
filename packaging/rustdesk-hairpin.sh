#!/bin/sh
set -eu

public_ip='203.0.113.10'
lan_if='lan0'
lan_net='192.168.50.0/24'
container='1Panel-rustdesk-L440'
ensure_bypass() (
  flock -x 9
  rules="$(nft -as list chain inet gateway_kit prerouting 2>/dev/null)" || return 0
  base="iifname \"$lan_if\" ip saddr $lan_net ip daddr $public_ip"
  tcp="$base tcp dport 21115-21119 counter return"
  udp="$base udp dport 21116 counter return"
  batch="$(printf '%s\n' "$rules" | awk -v tcp="$tcp" -v udp="$udp" '
    / tproxy / { proxy = 1 }
    {
      sub(/^[ \t]+/, "")
      handle = $NF
      sub(/ # handle [0-9]+$/, "")
      if ($0 == tcp || $0 == udp) {
        if (!proxy) seen[$0]++
        remove = remove "delete rule inet gateway_kit prerouting handle " handle "\n"
        count++
      }
    }
    END {
      if (count == 2 && seen[tcp] == 1 && seen[udp] == 1) exit
      printf "%s", remove
      print "insert rule inet gateway_kit prerouting " udp
      print "insert rule inet gateway_kit prerouting " tcp
    }')"
  [ -n "$batch" ] || return 0
  printf '%s\n' "$batch" | nft -f -
) 9>/run/lock/rustdesk-hairpin-bypass.lock

if [ "${1:-}" = "--ensure-bypass" ]; then
  ensure_bypass
  exit 0
fi


if [ "${1:-}" = "--watch-bypass" ]; then
  ensure_bypass
  stdbuf -oL nft monitor new chains | while IFS= read -r event; do
    case "$event" in
      'add chain inet gateway_kit prerouting'|'add chain inet gateway_kit prerouting '*)
        ensure_bypass || true
        ;;
    esac
  done
  exit 0
fi

# Docker may still be restoring the container and its network during boot.
attempt=0
while :; do
  container_ip="$(docker inspect -f '{{if .State.Running}}{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}{{end}}' "$container" 2>/dev/null || true)"
  if [ -n "$container_ip" ]; then
    break
  fi
  if [ "$attempt" -ge 30 ]; then
    echo "RustDesk container is not running with an IPv4 address: $container" >&2
    exit 1
  fi
  attempt=$((attempt + 1))
  sleep 1
done

# Replace this table in one nft transaction.
{
  if nft list table ip rustdesk_hairpin >/dev/null 2>&1; then
    printf '%s\n' 'delete table ip rustdesk_hairpin'
  fi
  cat <<NFT
table ip rustdesk_hairpin {
  chain prerouting {
    type nat hook prerouting priority -101; policy accept;
    iifname "$lan_if" ip daddr $public_ip tcp dport 21115-21119 counter dnat to $container_ip
    iifname "$lan_if" ip daddr $public_ip udp dport 21116 counter dnat to $container_ip
  }
  chain output {
    type nat hook output priority -101; policy accept;
    ip daddr $public_ip tcp dport 21115-21119 counter dnat to $container_ip
    ip daddr $public_ip udp dport 21116 counter dnat to $container_ip
  }
}
NFT
} | nft "$@" -f -

if [ "$#" -eq 0 ]; then
  ensure_bypass
fi
