#!/usr/bin/env bash
set -euo pipefail

# Packs a folder, unless it is empty.
pack() {
  local folder="$1" name=${2:-archive}
  if [[ -z "$(ls -A "$folder")" ]]; then
    echo "nothing in $folder" >&2
    return 1
  fi
  tar --create --gzip -f "$name.tar.gz" "$folder"
}

for folder in src docs; do
  pack "$folder" "out-$folder" || exit 1
done
export DONE=yes
