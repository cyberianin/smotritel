#!/usr/bin/env bash
set -euo pipefail
image="${1:-smotritel-rust-agent}"
name="smotritel-rust-smoke-$$"
token="$(openssl rand -hex 32)"
base=http://127.0.0.1:18799
container=""
sampler=""
cleanup() {
  if [[ -n "$sampler" ]]; then kill "$sampler" 2>/dev/null || true; wait "$sampler" 2>/dev/null || true; fi
  if [[ -n "$container" ]]; then docker logs "$container" || true; docker rm -f "$container" >/dev/null || true; fi
}
trap cleanup EXIT
container="$(docker run -d --name "$name" --memory 32m --memory-swap 32m --pid host --network host -e MODE=agent -e PORT=18799 -e API_TOKEN="$token" -e SMOTRITEL_CONTAINER_NAME="$name" -v /:/hostfs:ro -v /var/run/docker.sock:/var/run/docker.sock "$image")"
auth=(-H "Authorization: Bearer $token")
for ((i=0;i<30;i++)); do
  if [[ "$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 "$base/v1/status")" == 401 ]]; then break; fi
  sleep 1
done
[[ "$(curl -s -o /dev/null -w '%{http_code}' "$base/v1/status")" == 401 ]]
pid="$(docker inspect -f '{{.State.Pid}}' "$container")"
cg="$(awk -F: '$1=="0" {print $3}' "/proc/$pid/cgroup")"
root="/sys/fs/cgroup$cg"
[[ -n "$cg" && "$cg" != / && -r "$root/memory.current" && -r "$root/memory.stat" ]]
sample() {
  local current inactive
  current="$(cat "$root/memory.current")"
  inactive="$(awk '$1=="inactive_file" {print $2}' "$root/memory.stat")"
  printf '%s\t%s\t%s\n' "$(date +%s%N)" "$((current>inactive?current-inactive:0))" "$current"
}
printf 'phase\ttimestamp_ns\tworking_set_bytes\tcgroup_bytes\n' > rust-memory.tsv
for ((i=0;i<20;i++)); do printf 'idle\t%s\n' "$(sample)" >> rust-memory.tsv; sleep 0.25; done
(
  while true; do printf 'active\t%s\n' "$(sample)" >> rust-memory.tsv; sleep 0.05; done
) &
sampler=$!
for ((i=0;i<5;i++)); do
  curl -fsS --max-time 10 "${auth[@]}" "$base/v1/status" | jq -e '.ok and (.data.cpu_percent|type=="number") and (.data.ram_total_gb>0)' >/dev/null
  curl -fsS --max-time 10 "${auth[@]}" "$base/status" | jq -e '.ok' >/dev/null
  curl -fsS --max-time 10 "${auth[@]}" "$base/v1/health" | jq -e '.ok and .data.api_version=="v1"' >/dev/null
  curl -fsS --max-time 20 "${auth[@]}" "$base/v1/docker" | jq -e --arg name "$name" '.ok and any(.data[];.name==$name)' >/dev/null
done
curl -fsS --max-time 10 "${auth[@]}" -X POST "$base/v1/docker/$name/restart" | jq -e '.ok and (.data.ok==false)' >/dev/null
curl -fsS --max-time 10 "${auth[@]}" -X POST "$base/v1/docker/$container/restart" | jq -e '.ok and (.data.ok==false)' >/dev/null
[[ "$(curl -s -o /dev/null -w '%{http_code}' "${auth[@]}" -X POST -H 'Content-Type: application/json' -d '{}' "$base/v1/fail2ban/unban")" == 400 ]]
kill "$sampler"; wait "$sampler" 2>/dev/null || true; sampler=""
for ((i=0;i<20;i++)); do printf 'idle\t%s\n' "$(sample)" >> rust-memory.tsv; sleep 0.25; done
awk -F '\t' 'NR>1 && $1=="idle" {if($3>idle)idle=$3} NR>1 && $1=="active" {if($3>active)active=$3} END {printf "Idle peak: %.2f MiB; active peak: %.2f MiB\n",idle/1048576,active/1048576; exit !(idle>0 && active>0 && idle<=10485760 && active<=20971520)}' rust-memory.tsv
