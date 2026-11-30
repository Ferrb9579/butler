#!/usr/bin/env bash
set -euo pipefail
source <(awk '/^drawer_sidebar_phrase\(\)/{take=1} /^capture_empty_launcher\(\)/{take=0} take' "$(dirname -- "${BASH_SOURCE[0]}")/capture-desktop-startup.sh")
out=$(mktemp -d)
capture_dir="$out"
trap 'rm -rf -- "$capture_dir"' EXIT
capture=(frame)
if command -v magick >/dev/null; then transform=(magick); else transform=(convert); fi
for key in 400 440 442 520 light double prompt-split; do
  draw=()
  case "$key" in
    light) ;;
    double) draw=(-fill '#e9e9ec' -draw 'line 620,437 909,437 line 620,443 909,443') ;;
    prompt-split) draw=(-fill '#e9e9ec' -draw 'line 620,520 909,520 line 620,525 679,525') ;;
    *) draw=(-fill '#e9e9ec' -draw "line 620,$key 909,$key") ;;
  esac
  "${transform[@]}" -size 1280x800 xc:'#fcfcfc' "${draw[@]}" "$out/$key.png"
done
mkdir "$out/captures"
frame() {
  local dest=${@: -1} key
  case "$dest" in
    *-before.png) key=light ;;
    *-split.png) key=prompt-split ;;
    *-resized.png) if [[ $case == missing-drag-edge ]]; then key=400; else key=440; fi ;;
    *-hidden.png)
      case "$case" in
        occluded-labels) key=440 ;;
        reset-edge-on-hide) key=520 ;;
        ambiguous-edge) key=double ;;
        unreadable-image)  : >"$dest"; return ;;
        *) key=light ;;
      esac ;;
    *-reopened.png) if [[ $case == wrong-reopened-edge ]]; then key=400; else key=442; fi ;;
  esac
  cp -- "$capture_dir/$key.png" "$dest"
}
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
out="$out/captures"
for case in valid wrong-transcript wrong-window bad-drag lost-second wrong-orientation partial-hide wrong-height \
    missing-drag-edge occluded-labels reset-edge-on-hide ambiguous-edge unreadable-image wrong-reopened-edge; do
 rm -f "$out/"*
 if capture_terminal_drawer 1 butler 2>"$out/replay.stderr"; then
  [[ $case == valid && -s "$out/butler-terminal-drawer-notes.txt" && ! -e "$out/butler-terminal-drawer-content-unverified" ]]
  grep -Fxq -- 'Reopen: first row y=485 divider y=442.' "$out/butler-terminal-drawer-gates.txt"
 else
  [[ $case != valid && -e "$out/butler-terminal-drawer-content-unverified" && ! -e "$out/butler-terminal-drawer-notes.txt" ]]
 fi
done
echo 'Native drawer gates passed synthetic replay; no native claim.'

# The Bash probe stays independent from the drawer gesture result.
source <(awk '/^seed_terminal_drawer_bash\(\)/{take=1} /^verify_reference_file_preview\(\)/{take=0} take' \
  "$(dirname -- "${BASH_SOURCE[0]}")/capture-desktop-startup.sh")
seed_terminal_drawer_bash "$capture_dir/home-a" "$capture_dir/a.receipt"
seed_terminal_drawer_bash "$capture_dir/home-b" "$capture_dir/b.receipt"
cmp -- "$capture_dir/a.receipt" "$capture_dir/b.receipt"
[[ $(stat -c '%a' "$capture_dir/home-a/.bashrc") == 600 ]]
if seed_terminal_drawer_bash "$capture_dir/home-a" "$capture_dir/must-not-write"; then exit 1; fi
[[ ! -e "$capture_dir/must-not-write" ]]
settings_phrase() {
  [[ $3 == 'Bash Fixture' && $4 == 7 && $6 == 400% ]] || return 1
  case "$2" in
    215x34+250+522) [[ $case != second-only ]] ;;
    215x34+250+659) [[ $case != first-only ]] ;;
    *) return 1 ;;
  esac
}
case=two
drawer_prompt_pair_in_frame screenshot 520
for case in first-only second-only; do
  if drawer_prompt_pair_in_frame screenshot 520; then exit 1; fi
done
echo 'Matched Bash fixture receipts and independent two-pane prompt gate passed synthetic replay.'
