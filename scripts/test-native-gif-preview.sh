#!/usr/bin/env bash
set -euo pipefail
source <(awk '/^native_gif_frame_has_patch\(\)/{take=1} /^capture_native_jpeg_webp\(\)/{take=0} take' \
  "$(dirname -- "${BASH_SOURCE[0]}")/capture-desktop-startup.sh")
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
if command -v magick >/dev/null; then transform=(magick); else transform=(convert); fi
capture=(synthetic_frame)
"${transform[@]}" -size 1280x800 xc:'#fcfcfc' -fill '#B4205A' -draw 'rectangle 1015,455 1026,462' "$scratch/a.png"
"${transform[@]}" -size 1280x800 xc:'#fcfcfc' -fill '#2876D2' -draw 'rectangle 1015,455 1026,462' "$scratch/b.png"
"${transform[@]}" "$scratch/a.png" -fill '#fcfcfc' -draw 'point 1020,459' "$scratch/hole.png"
"${transform[@]}" -size 1280x800 xc:'#fcfcfc' -fill '#B4205A' -draw 'rectangle 715,455 726,462' "$scratch/off-lane.png"
if ! native_gif_frame_has_patch "$scratch/a.png" '#B4205A' ||
   ! native_gif_frame_has_patch "$scratch/b.png" '#2876D2'; then
  echo 'A genuine synthetic patch was rejected' >&2
  exit 1
fi
if native_gif_frame_has_patch "$scratch/a.png" '#2876D2' ||
   native_gif_frame_has_patch "$scratch/hole.png" '#B4205A' ||
   native_gif_frame_has_patch "$scratch/off-lane.png" '#B4205A'; then
  echo 'Wrong color, missing pixel, or off-lane decoy passed' >&2
  exit 1
fi
capture_media_file() {
  [[ $case != cannot-open && $1 == 1 && $2 == preview-animation.gif && $3 == preview-animation ]]
}
settings_phrase() {
  [[ $case != wrong-breadcrumb && $3 == preview-animation.gif ]]
}
sleep() { :; }
synthetic_frame() {
  local phase=a
  samples=$((samples + 1))
  if [[ $case != first-only ]] && ((samples % 2 == 0)); then phase=b; fi
  cp -- "$scratch/$phase.png" "${!#}"
}
for case in valid first-only wrong-breadcrumb cannot-open; do
  out="$scratch/$case"
  mkdir -- "$out"
  samples=0
  if capture_native_gif_preview 1 butler; then
    [[ $case == valid && ! -e "$out/butler-file-gif-unverified" && -s "$out/butler-file-gif-notes.txt" ]]
    cmp -s -- "$scratch/a.png" "$out/butler-file-gif-frame-a.png"
    cmp -s -- "$scratch/b.png" "$out/butler-file-gif-frame-b.png"
  else
    [[ $case != valid && -e "$out/butler-file-gif-unverified" && ! -e "$out/butler-file-gif-notes.txt" ]]
  fi
done
out="$scratch/valid"
case=valid samples=0
capture_native_gif_preview 1 t3
printf '%064d  preview-animation.gif\n' 1 >"$out/t3-file-fixture.sha256"
cp -- "$out/t3-file-fixture.sha256" "$out/butler-file-fixture.sha256"
compare_frames() {
  local phase=$3
  phase=${phase##*-}
  [[ $4 == '520x670+746+85' && $1 == "t3-file-gif-frame-$phase" &&
     $2 == "butler-file-gif-frame-$phase" ]]
  cmp -s -- "$out/$1.png" "$out/$2.png"
}
compare_native_gif_preview_pair
[[ ! -e "$out/file-gif-pair-unverified" ]]
# Identical stale first-frame copies could otherwise compare cleanly for
# phase B despite loss of both real second captures.
for app in t3 butler; do
  cp -- "$scratch/a.png" "$out/$app-file-gif-frame-b.png"
done
if compare_native_gif_preview_pair; then exit 1; fi
[[ -e "$out/file-gif-pair-unverified" ]]
for app in t3 butler; do
  cp -- "$scratch/b.png" "$out/$app-file-gif-frame-b.png"
done
compare_native_gif_preview_pair
[[ ! -e "$out/file-gif-pair-unverified" ]]
printf '%064d  preview-animation.gif\n' 2 >"$out/butler-file-fixture.sha256"
if compare_native_gif_preview_pair; then exit 1; fi
[[ -e "$out/file-gif-pair-unverified" ]]
printf '%064d  wrong.gif\n' 1 >"$out/t3-file-fixture.sha256"
cp -- "$out/t3-file-fixture.sha256" "$out/butler-file-fixture.sha256"
if compare_native_gif_preview_pair; then exit 1; fi
[[ -e "$out/file-gif-pair-unverified" ]]
echo 'GIF capture gates passed synthetic two-phase, file identity and geometry checks; no native parity claim.'
