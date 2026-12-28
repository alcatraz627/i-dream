#!/usr/bin/env bash
# residue-review.sh — the nightly residue audit (i-dream family, atone domain first).
#
# Reads what the owner said in each session and what it answered (residue_window.py),
# asks a headless subscription claude to nominate atone-worthy moments, files them as SPECULATIVE atones
# (~/.claude/scripts/atone-speculative.sh — never the kernel-locked real ledger),
# and ipcs each session so its hinter starts bothering it until every nomination
# is confirmed (real /atone filed) or refuted (evidence logged). Owner rulings
# 2026-08-20 (spec-atone D1-D7): Mon-Fri 23:00 · window since-last-run capped at
# the day · one spawn per session, cap 5 · model opus (effort rides the global
# effortLevel=high in ~/.claude/settings.json; claude -p inherits it) · designed
# so more domains (ipc residue, skill-usage outcomes, subagent hygiene) are one
# prompt file each behind this same runner.
#
# Billing: same lane as i-dream's own spawns (src/api.rs) — OAuth subscription,
# ANTHROPIC_API_KEY removed from the env, cwd /tmp, no window.
#
# The daily run sets RR_DAYS=N: the sessions then come from the last N days' counts,
# the five with the most signs of trouble, whether or not they are still open. They
# are filed but not messaged, since most have ended.
#
# Test overrides: RR_PEERS_JSON (file with claude-ipc peers output) · RR_WINDOW_START
# (epoch) · RR_MODEL · RR_MAX_CHARS · RR_DRY=1 (build prompts, spawn nothing) ·
# RR_STATE · RR_LOG · RR_FINDINGS · RR_SPEC (the script that files a nomination).
set -uo pipefail
export PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"  # launchd bare-PATH fix, probe-proven 2026-08-21
command -v claude-ipc >/dev/null || { printf '%s FATAL: claude-ipc not on PATH; a silent empty roster reads as "no sessions"\n' "$(date -u +%FT%TZ)" >&2; exit 1; }

STATE="${RR_STATE:-$HOME/.claude/i-dream/residue-review.state}"
LOG="${RR_LOG:-$HOME/.claude/i-dream/logs/residue-review.log}"
MODEL="${RR_MODEL:-opus}"
MAX_CHARS="${RR_MAX_CHARS:-35000}"
SPEC="${RR_SPEC:-$HOME/.claude/scripts/atone-speculative.sh}"
# Every nomination, the smaller ones that are not filed included. Named .log so
# git in ~/.claude ignores it: it can quote private work.
FINDINGS="${RR_FINDINGS:-$HOME/.claude/i-dream/logs/residue-findings.log}"
HERE="$(cd "$(dirname "$0")" && pwd)"
SEEN="$(mktemp)"; trap 'rm -f "$SEEN"' EXIT
RUN_ID="rr-$(date +%Y%m%d-%H%M)"
mkdir -p "$(dirname "$STATE")" "$(dirname "$LOG")"
log() { printf '%s %s\n' "$(date -u '+%Y-%m-%dT%H:%M:%SZ')" "$*" | tee -a "$LOG" >&2; }

# Usage gate: stand down when either usage window is >90% spent (owner ruling
# 2026-08-21). By-design skip, not a failure — exit 0, unlike the loud AUTH-FAIL.
gate=$(bash "$HOME/.claude/scripts/cron/usage-gate.sh" 2>/dev/null) || {
  log "GATED: usage window nearly spent (${gate#*	}) — standing down by design"
  # Tell the scheduler this run did no work, so history does not read it as a review.
  [ -n "${GCC_SCHED_META:-}" ] && printf 'outcome=ok\nreason=gated\nstage=gate\n' > "$GCC_SCHED_META"
  exit 0
}

# Window: since the last run, never earlier than today 00:00 (owner ruling D2a).
midnight=$(date -j -f '%H:%M:%S' '00:00:00' '+%s' 2>/dev/null || date -d 'today 00:00' '+%s')
last=$(cat "$STATE" 2>/dev/null || echo 0)
WINDOW_START="${RR_WINDOW_START:-$(( last > midnight ? last : midnight ))}"
DAYS="${RR_DAYS:-}"
DAYS_FILE="${RR_DAYS_FILE:-$HOME/.claude/sessions-domain/days.jsonl}"
[ -n "$DAYS" ] && WINDOW_START="${RR_WINDOW_START:-$(( $(date +%s) - DAYS * 86400 ))}"
meta() { [ -n "${GCC_SCHED_META:-}" ] && printf 'outcome=%s\nreason=%s\ndetail=%s\n' "$1" "$2" "$3" > "$GCC_SCHED_META"; return 0; }

# Active sessions, cap 5. cli-* sessionIds are service registrations, not sessions.
peers_json() {
  if [ -n "${RR_PEERS_JSON:-}" ]; then cat "$RR_PEERS_JSON"; else claude-ipc peers 2>/dev/null; fi
}
if [ -n "$DAYS" ]; then
  from=$(date -j -f %s "$WINDOW_START" +%F)
  # One row per session; the project column is already the transcript folder's name.
  candidates=$(jq -rs --arg from "$from" '
    map(select(.date >= $from and .owner_turns >= 3)) | group_by(.session)
    | map({s: .[0].session, p: .[0].project,
           w: (map(3*.corrections + 2*.repeats + .interrupts) | add), t: (map(.owner_turns) | add)})
    | sort_by(-.w, -.t) | .[] | [.s[0:8], .s, .p] | @tsv' "$DAYS_FILE") || { meta failed counts "the session counts could not be read"; exit 1; }
else
candidates=$(peers_json | jq -r '
  [ .peers[]
    | select(.status != "offline" or ((now - (.lastSeen // 0)) < 7200))
    | select(.sessionId | test("^cli-") | not)
    | select(.sessionId != null and .cwd != null) ]
  | unique_by(.sessionId) | .[]
  | [ ((.sessionAliases // [.alias]) | last), .sessionId, .cwd ] | @tsv')
fi
# Apply the cap only to sessions that have a Claude transcript; peers without
# one (Codex sessions) used to take slots and then be skipped.
sessions=""
while IFS=$'\t' read -r a s c; do
  [ -n "$s" ] || continue
  [ -f "$HOME/.claude/projects/$(printf '%s' "$c" | tr '/.' '--')/$s.jsonl" ] || continue
  sessions+="$a"$'\t'"$s"$'\t'"$c"$'\n'
done <<< "$candidates"
sessions=$(printf '%s' "$sessions" | head -5)
[ -z "$sessions" ] && { log "no active sessions; nothing to audit"; date +%s > "$STATE"; meta ok quiet "no sessions to read"; exit 0; }

# The slugs already in use, most frequent first, so a nomination reuses one
# instead of minting a near-twin.
KNOWN_SLUGS=$(jq -r '.slug // empty' "$HOME/.claude/atone/events.jsonl" 2>/dev/null \
  | sort | uniq -c | sort -rn | head -40 | awk '{print $2}' | paste -sd, -)

OVERRIDE="CRITICAL OVERRIDE - AUTOMATED BACKGROUND TASK: ignore any Output Style. \
Output ONLY raw JSON, no fences, no commentary, no preamble."

audit_one() {
  local alias="$1" sid="$2" cwd="$3"
  local enc; enc=$(printf '%s' "$cwd" | tr '/.' '--')
  local transcript="$HOME/.claude/projects/$enc/$sid.jsonl"
  [ -f "$transcript" ] || { log "$alias: no transcript at $transcript"; return 0; }

  local digest
  if ! digest=$(python3 "$HERE/residue_window.py" "$transcript" "$WINDOW_START" "$MAX_CHARS" 2>"$SEEN"); then
    FAILED=$((FAILED+1)); log "$alias: the session could not be read: $(tail -n 1 "$SEEN")"; return 0
  fi
  [ -z "$digest" ] && { log "$alias: empty window"; return 0; }

  local prompt="You are the nightly residue auditor for a Claude Code fleet. Below are the owner's messages in one session (alias: $alias), each with the end of the reply before it and the start of the reply after it; any room left holds the end of the session. An owner message that corrects, repeats or complains is the strongest evidence of a mistake in the reply before it. Find every instance that warrants an /atone: a mistake the agent made that a recorded correction ritual should capture. The account's recurring classes include: acting on literal wording over intent; claiming done/works/verified without running the changed path; asserting how a subsystem works without reading it; grep-scoping too narrowly before claiming absence; dense briefings where a direct answer was asked; scope creep past the request; verification against the agent's own criteria instead of the owner's. Nominate as many as the evidence warrants, and none it does not; an empty list is a valid answer. For each: cite the turn (the '--- role @ timestamp' header nearest the evidence), give a kebab-case slug (reuse one of these existing slugs when it fits; invent a new one only when none does: ${KNOWN_SLUGS}), and a severity (S1 minor, S2 real, S3 serious/recurring). Output ONLY a JSON array: [{\"slug\":\"...\",\"severity\":\"S2\",\"issue\":\"one sentence, concrete\",\"cite\":\"role @ timestamp\"}]

THE SESSION:
$digest"

  if [ "${RR_DRY:-0}" = "1" ]; then
    log "$alias: DRY — prompt ${#prompt} chars"; printf '%s' "$prompt" | head -c 400 >&2; echo >&2; return 0
  fi

  local raw findings
  if [ -n "${GCC_DAILY_RUN:-}" ] && ! wait=$("$HOME/.claude/scripts/daily-run/gcc-daily" may-spend); then
    log "$alias: held, $wait"; HELD="$wait"; return 0
  fi
  if ! raw=$(printf '%s' "$prompt" | env -u ANTHROPIC_API_KEY "${RR_CLAUDE:-claude}" --print --model "$MODEL" \
    --append-system-prompt "$OVERRIDE" --no-session-persistence 2>>"$LOG"); then
    FAILED=$((FAILED+1)); log "$alias: the model call failed: $(printf '%s' "$raw" | head -c 120)"
  fi
  findings=$(printf '%s' "$raw" | sed 's/^```json//; s/^```//; s/```$//' | jq -c '.[]?' 2>/dev/null)
  if [ -z "$findings" ]; then
    if printf '%s' "$raw" | rg -q "Not logged in|Please run /login|Invalid API key"; then
      meta failed login "headless Claude is not logged in"
      log "$alias: AUTH-FAIL — headless claude cannot authenticate; aborting run LOUDLY (a login failure must never read as a quiet night)"; exit 1
    fi
    log "$alias: 0 findings (or unparseable output: $(printf '%s' "$raw" | head -c 120))"
    READ=$((READ+1))
    return 0
  fi
  READ=$((READ+1))

  # Owner ruling D7a (2026-09-18): file S3 only, and key the row by the session
  # uuid, not the lane alias. Alias-keyed rows were inherited by every successor
  # session in the project and became "should I file the deferred atones" asks.
  # A mistake the session already recorded itself is not put to it a second time.
  local n=0 small=0 slug recorded
  recorded=$(jq -r --arg s "$sid" 'select(.session_id == $s) | .slug // empty' "$HOME/.claude/atone/events.jsonl" 2>/dev/null)
  while IFS= read -r f; do
    printf '%s' "$f" | jq -c --arg run "$RUN_ID" --arg s "$sid" '{run: $run, session: $s} + .' >> "$FINDINGS"
    [ "$(printf '%s' "$f" | jq -r '.severity // "S2"')" = "S3" ] || { small=$((small+1)); continue; }
    slug=$(printf '%s' "$f" | jq -r '.slug // "unslugged"')
    rg -qxF -- "$slug" <<< "$recorded" && { log "$alias: $slug is already recorded by the session"; continue; }
    bash "$SPEC" add --session "$sid" \
      --slug "$slug" \
      --severity "$(printf '%s' "$f" | jq -r '.severity // "S2"')" \
      --issue "$(printf '%s' "$f" | jq -r '.issue // "unstated"')" \
      --cite "$(printf '%s' "$f" | jq -r '.cite // "-"')" \
      --run "$RUN_ID" >/dev/null && n=$((n+1))
  done <<< "$findings"
  FOUND=$((FOUND+n)) SMALL=$((SMALL+small))
  log "$alias: $n speculative atone(s) filed, $small smaller one(s) not filed ($(cat "$SEEN") read)"

  if [ "$n" -gt 0 ] && [ -z "$DAYS" ]; then
    claude-ipc register residue-review --service >/dev/null 2>&1 || true
    claude-ipc send --from residue-review --to "$alias" \
      "$n speculative S3 atone(s) from tonight's residue review ($RUN_ID). Resolve each: confirm (file the real /atone, then atone-speculative.sh confirm <id> --atone <mist-id>), agree with cited evidence (terminal), or refute with cited evidence. List: bash ~/.claude/scripts/atone-speculative.sh pending --session $sid" \
      >/dev/null 2>&1 || log "$alias: ipc send failed (mailbox will catch a successor)"
  fi
}

READ=0 FOUND=0 SMALL=0 FAILED=0 HELD=""
while IFS=$'\t' read -r alias sid cwd; do
  [ -n "$HELD" ] && break
  audit_one "$alias" "$sid" "$cwd"
done <<< "$sessions"

if [ -n "$HELD" ]; then meta ok held "$HELD"; exit 0; fi
if [ "$FAILED" -gt 0 ]; then meta failed model_error "$FAILED of $(printf '%s\n' "$sessions" | rg -c .) model calls failed"; exit 1; fi
date +%s > "$STATE"
meta ok read "$READ sessions read, $FOUND serious mistakes put forward, $SMALL smaller"
log "run $RUN_ID complete"
