#!/usr/bin/env bash
set -euo pipefail
source <(awk '/^drawer_sidebar_phrase\(\)/{take=1} /^capture_empty_launcher\(\)/{take=0} take' "$(dirname -- "${BASH_SOURCE[0]}")/capture-desktop-startup.sh")
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
capture=(frame)
frame() { touch "${@: -1}"; }
thread_find_transcript() { [[ $case != wrong-transcript ]]; }
xdotool() {
  if [[ $1 == getwindowfocus ]]; then
    if [[ $case == wrong-window ]]; then echo 2; else echo 1; fi
  fi
}
sleep() { true; }
settings_phrase() {
 local file=$1 query=$3 row
 # Keep the synthetic OCR shim's scale contract identical to settings_phrase.
 case "${6:-300%}" in 300%|400%) ;; *) return 1 ;; esac
 case "$file" in
   *-before.png) return 1 ;;
   *-split.png) row=563 ;;
   *-resized.png) if [[ $case == bad-drag ]]; then row=550; else row=483; fi ;;
   *-hidden.png)
     [[ $case == partial-hide && $query == 'Terminal 1' ]] || return 1
     row=483 ;;
   *-reopened.png) if [[ $case == wrong-height ]]; then row=513; else row=485; fi ;;
 esac
 if [[ $case == lost-second && "$query" == 'Terminal 2' ]]; then return 1; fi
 if [[ $case == wrong-orientation && "$query" == Stacked ]]; then return 1; fi
 if [[ "$query" == 'Terminal 2' ]]; then row=$((row + 26)); fi
 printf '1180 %s\n' "$row"
}
for case in valid wrong-transcript wrong-window bad-drag lost-second wrong-orientation partial-hide wrong-height; do
 rm -f "$out/"*
 if capture_terminal_drawer 1 butler; then
  [[ $case == valid && -s "$out/butler-terminal-drawer-notes.txt" && ! -e "$out/butler-terminal-drawer-content-unverified" ]]
 else
  [[ $case != valid && -e "$out/butler-terminal-drawer-content-unverified" && ! -e "$out/butler-terminal-drawer-notes.txt" ]]
 fi
done
echo 'Native drawer gates passed synthetic replay; no native claim.'
