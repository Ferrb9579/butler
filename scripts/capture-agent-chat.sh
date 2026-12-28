#!/usr/bin/env bash
# Paired pictures of one conversation with a stand-in agent: the pinned T3 Code
# release first, then Butler. Run under Xvfb. No account or network is used.
set -uo pipefail
bundle=$1; butler=$(realpath -- "$2"); out=$3
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
mkdir -p "$out"; out=$(realpath -- "$out")
work=$(mktemp -d); trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/bin"
ln -s "$here/stand-in-claude.mjs" "$work/bin/claude"
# A hermetic PATH: only the stand-in agent, Node and the system tools.
ln -s "$(command -v node)" "$work/bin/node"
profile() {
  mkdir -p "$work/$1"/{home,config,cache,data,state,run}; chmod 700 "$work/$1/run"
  exec env -i DISPLAY="$DISPLAY" XAUTHORITY="${XAUTHORITY:-}" LANG=C.UTF-8 TERM=xterm SHELL=/bin/bash \
    LIBGL_ALWAYS_SOFTWARE=1 PATH="$work/bin:/usr/bin:/bin" HOME="$work/$1/home" \
    XDG_CONFIG_HOME="$work/$1/config" XDG_CACHE_HOME="$work/$1/cache" XDG_DATA_HOME="$work/$1/data" \
    XDG_STATE_HOME="$work/$1/state" XDG_RUNTIME_DIR="$work/$1/run" "${@:2}"
}
if [[ "$bundle" != none ]]; then
bundle=$(realpath -- "$bundle")
( profile t3 ELECTRON_RUN_AS_NODE=1 timeout --kill-after=8s 280s "$bundle/t3code" \
  "$here/capture-reference-chat.cjs" "$bundle" "$out" "$work" "$work/t3.gate" >"$work/t3.log" 2>&1 )
echo "T3 Code finished with $?"
fi

for scheme in light dark; do
  mkdir -p "$work/butler-$scheme/state/butler"
  # Past the welcome screen, with only the stand-in agent turned on.
  printf 'butler-onboarding-complete-v1\n' >"$work/butler-$scheme/state/butler/onboarding"
  printf 1 >"$work/butler-$scheme/state/butler/provider-enabled-claude"
  printf '{"colorScheme":"%s"}' "$scheme" >"$work/butler-$scheme/state/butler/settings.json"
  profile "butler-$scheme" STAND_IN_GATE="$work/$scheme.gate" "$butler" >"$out/butler-$scheme.log" 2>&1 &
  app=$!
  window=""
  for _ in $(seq 60); do
    window=$(xdotool search --onlyvisible --name '^Butler' 2>/dev/null | head -1)
    [[ -n "$window" ]] && break; sleep 0.5
  done
  [[ -n "$window" ]] || { echo "Butler window missing"; kill "$app"; continue; }
  xdotool windowmove "$window" 0 0 windowsize "$window" 1280 800; sleep 3
  shot() { sleep 1; import -window "$window" "$out/butler-$scheme-$1.png"; }
  shot landing
  # "Start without a project", then the message box.
  xdotool windowfocus "$window" mousemove 850 459 click 1; sleep 1
  xdotool mousemove 768 367 click 1
  shot new-thread
  xdotool type --delay 20 '/'; shot slash-menu
  xdotool key BackSpace
  xdotool type --delay 20 'Why does the queue never stop?'; shot typed
  xdotool key Return; sleep 4; shot approval
  # Approve, let the answer come, then point at it.
  touch "$work/$scheme.gate"
  xdotool mousemove 668 334 click 1; sleep 3; shot reply
  xdotool mousemove 640 300; shot reply-hover
  xdotool key ctrl+comma; sleep 1; shot settings
  kill "$app"; wait "$app" 2>/dev/null
done
exit 0
