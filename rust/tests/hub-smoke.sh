#!/usr/bin/env bash
set -euo pipefail
image="${1:-smotritel-rust-agent}"
name="smotritel-hub-smoke-$$"
tmp="$(mktemp -d)"
container="" fixture="" sampler=""
cleanup() {
  if [[ -n "$sampler" ]]; then kill "$sampler" 2>/dev/null || true; wait "$sampler" 2>/dev/null || true; fi
  if [[ -n "$container" ]]; then docker logs "$container" || true; docker rm -f "$container" >/dev/null || true; fi
  if [[ -n "$fixture" ]]; then kill "$fixture" 2>/dev/null || true; wait "$fixture" 2>/dev/null || true; fi
  rm -rf "$tmp"
}
trap cleanup EXIT
events="$(pwd)/rust-hub-events.jsonl"
: > "$events"
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj '/CN=127.0.0.1' -addext 'subjectAltName=IP:127.0.0.1' -keyout "$tmp/key.pem" -out "$tmp/cert.pem" 2>/dev/null
python3 rust/tests/mock_telegram.py "$tmp/cert.pem" "$tmp/key.pem" "$events" "$tmp/inject.json" &
fixture=$!
for ((i=0;i<30;i++)); do
  if curl -s --cacert "$tmp/cert.pem" --max-time 1 -o /dev/null https://127.0.0.1:18800/; then break; fi
  sleep 0.2
done
container="$(docker run -d --name "$name" --memory 32m --memory-swap 32m --pid host --network host --init   -e MODE=hub -e BOT_TOKEN=123:fixture -e BOT_ADMIN_IDS=123 -e APP_LANG=ru   -e ALERTS_ENABLED=false -e MONITOR_INTERVAL_SECONDS=15 -e TELEGRAM_API_BASE=https://127.0.0.1:18800   -e SMOTRITEL_LOOPBACK_CA_FILE=/fixture/cert.pem -v "$tmp/cert.pem:/fixture/cert.pem:ro"   -v /:/hostfs:ro "$image")"
for ((i=0;i<50;i++)); do grep -q deleteWebhook "$events" && break; sleep 0.2; done
grep -q deleteWebhook "$events"
pid="$(docker inspect -f '{{.State.Pid}}' "$container")"
cg="$(awk -F: '$1=="0" {print $3}' "/proc/$pid/cgroup")"
root="/sys/fs/cgroup$cg"
[[ -n "$cg" && "$cg" != / && -r "$root/memory.current" && -r "$root/memory.stat" ]]
sample(){
  local current inactive
  current="$(cat "$root/memory.current")"
  inactive="$(awk '$1=="inactive_file" {print $2}' "$root/memory.stat")"
  printf '%s\t%s\t%s\n' "$(date +%s%N)" "$((current>inactive?current-inactive:0))" "$current"
}
printf 'phase\ttimestamp_ns\tworking_set_bytes\tcgroup_bytes\n' > rust-hub-memory.tsv
for ((i=0;i<24;i++)); do printf 'idle\t%s\n' "$(sample)" >> rust-hub-memory.tsv; sleep 0.25; done
(
  while true; do printf 'active\t%s\n' "$(sample)" >> rust-hub-memory.tsv; sleep 0.05; done
) &
sampler=$!
# Unauthorized command followed by authorized manual status. The former must
# produce no response and the latter must produce a native Rich Message.
cat > "$tmp/inject.tmp" <<'JSON'
[{"update_id":1,"message":{"from":{"id":999},"chat":{"id":999},"text":"/status"}},{"update_id":2,"message":{"from":{"id":123},"chat":{"id":123},"text":"/status"}}]
JSON
mv "$tmp/inject.tmp" "$tmp/inject.json"
for ((i=0;i<90;i++)); do
  if [[ "$(grep -c sendRichMessage "$events" || true)" -ge 3 ]]; then break; fi
  sleep 0.5
done
[[ "$(grep -c sendRichMessage "$events" || true)" -ge 3 ]]
kill "$sampler"; wait "$sampler" 2>/dev/null || true; sampler=""
# Warm steady-state after several real TLS transmissions.
for ((i=0;i<16;i++)); do printf 'idle\t%s\n' "$(sample)" >> rust-hub-memory.tsv; sleep 0.25; done
python3 - "$events" <<'PY'
import json,sys
events=[json.loads(line) for line in open(sys.argv[1])]
rich=[e["body"] for e in events if e["method"]=="sendRichMessage"]
assert all(x["chat_id"]==123 for x in rich)
assert sum("Статус сервера" in x["rich_message"]["html"] for x in rich)==1
assert sum("Плановый отчёт" in x["rich_message"]["html"] for x in rich)>=2
assert not any(e["method"]=="sendMessage" for e in events)
PY
[[ "$(docker inspect -f '{{.State.Running}} {{.State.OOMKilled}}' "$container")" == "true false" ]]
awk -F '\t' 'NR>1 && $1=="idle" {if($3>idle)idle=$3} NR>1 && $1=="active" {if($3>active)active=$3} END {printf "Hub idle peak: %.2f MiB; hub active peak: %.2f MiB\n",idle/1048576,active/1048576; exit !(idle>0 && active>0 && idle<=10485760 && active<=20971520)}' rust-hub-memory.tsv
