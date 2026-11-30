#!/usr/bin/env bash
# Capture unmodified startup windows in independent, clean X11 sessions.
set -euo pipefail
if (( $# != 3 )); then
  echo "Usage: $0 T3_APPIMAGE_EXTRACTED_DIR BUTLER_BINARY OUTPUT_DIR" >&2
  exit 2
fi
t3=$(realpath "$1")
butler=$(realpath "$2")
out=$(realpath -m "$3")
width=1280
height=800
new_project_title='Native Created Project'
new_project_slug='native-created-project'
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT

if command -v magick >/dev/null; then
  transform=(magick)
  capture=(magick import)
  identify=(magick identify)
  compare=(magick compare)
else
  transform=(convert)
  capture=(import)
  identify=(identify)
  compare=(compare)
fi

capture_one() (
  set -euo pipefail
  local name=$1; shift
  local profile=${CAPTURE_PROFILE:-$name}
  local runtime="$tmp/$profile" window="" tick dimensions ready="" window_pid window_xid=""
  local log="$out/$name.log"
  mkdir -p -m 700 "$runtime"/{config,cache,data,state,run}
  if [[ "$name" == t3-thread-find || "$name" == t3-compact-details || "$name" == t3-branch-details ||
        "$name" == t3-markdown-find || "$name" == t3-file-preview || "$name" == t3-file-panel-toggle ||
        "$name" == t3-empty-launcher || "$name" == t3-terminal-panel || "$name" == t3-terminal-drawer || "$name" == t3-archive-panel ]]; then
    # The upstream release smoke launches the pinned executable directly and
    # opens the thread by its DOM row. Use that known-good navigation only
    # for this optional fixture, then keep the actual Electron window alive
    # for the same X11 capture and OCR gates as before.
    ready="$runtime/electron.ready"
    set -- env ELECTRON_RUN_AS_NODE=1 timeout --kill-after=8s 210s "$1" \
      "$(dirname -- "${BASH_SOURCE[0]}")/diagnose-reference-find.cjs" \
      "$t3" "$out/$name-renderer-diagnostic.json" "$ready" "$width" "$height" \
      "$out/$name-renderer-diagnostic.png"
    if [[ "$name" == t3-branch-details ]]; then set -- "$@" "$BRANCH_DETAILS_REF"; fi
    if [[ "$name" == t3-markdown-find ]]; then set -- "$@" --markdown-fixture; fi
    if [[ "$name" == t3-file-preview ]]; then set -- "$@" --file-preview-styles; fi
    if [[ "$name" == t3-archive-panel ]]; then set -- "$@" --archive-panel; fi
    if [[ "$name" == t3-empty-launcher ]]; then set -- "$@" --tab-drag-trace; fi
    # Do not upload raw helper or Chromium logs.
    log=/dev/null
  elif [[ "$name" == butler-compact-details ]]; then
    set -- env 'COMPUTERNAME=Compact Fixture' "$@"
  elif [[ "$name" == butler-branch-details ]]; then
    set -- env 'COMPUTERNAME=Branch Fixture' "$@"
  fi
  XDG_CONFIG_HOME="$runtime/config" XDG_CACHE_HOME="$runtime/cache" \
    XDG_DATA_HOME="$runtime/data" XDG_STATE_HOME="$runtime/state" \
    XDG_RUNTIME_DIR="$runtime/run" "$@" >"$log" 2>&1 &
  local pid=$!
  trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT

  # Both toolkits set _NET_WM_PID on their top-level client; ignore helper windows.
  for ((tick=0; tick<90; tick++)); do
    kill -0 "$pid" 2>/dev/null || { cat "$log" >&2; return 1; }
    window_pid="$pid"
    if [[ -n "$ready" ]]; then
      if [[ ! -s "$ready" ]]; then sleep 1; continue; fi
      read -r window_pid window_xid <"$ready" || return 1
      [[ "$window_pid" =~ ^[1-9][0-9]*$ && "$window_xid" =~ ^[1-9][0-9]*$ ]] &&
        kill -0 "$window_pid" 2>/dev/null || return 1
    fi
    while read -r id; do
      local geometry
      [[ -z "$window_xid" || "$id" == "$window_xid" ]] || continue
      geometry=$(xdotool getwindowgeometry --shell "$id" 2>/dev/null) || continue
      if grep -Eq '^WIDTH=([5-9][0-9]{2}|[0-9]{4,})$' <<<"$geometry" &&
         grep -Eq '^HEIGHT=([3-9][0-9]{2}|[0-9]{4,})$' <<<"$geometry"; then
        window=$id
        break
      fi
    done < <(xdotool search --onlyvisible --pid "$window_pid" 2>/dev/null || true)
    [[ -z "$window" ]] || break
    sleep 1
  done
  if [[ -z "$window" ]]; then
    xwininfo -root -tree >&2 || true
    cat "$log" >&2
    echo "No visible client window for $name (pid $pid)" >&2
    return 1
  fi

  if [[ -z "$ready" ]]; then
    xdotool windowmove "$window" 0 0 windowsize "$window" "$width" "$height"
  fi
  xdotool mousemove 1390 890
  sleep 3
  if [[ "$name" == t3 || "$name" == t3-new-project-form || "$name" == t3-git-url-review ||
        "$name" == t3-local-folder-match || "$name" == t3-sidebar-toggle || "$name" == butler ]]; then
    await_text "$window" "$out/$name-startup.png" 'Start without an agent' '240x42+270+601'
  elif [[ "$name" == *-archive-panel ]]; then
    if [[ "$name" == butler-archive-panel ]]; then
      await_project_phrase "$window" "$out/$name-active.png" '251x60+0+103' 'Launch Check' 11 >/dev/null || return 1
      ! settings_phrase "$out/$name-active.png" '239x302+5+118' 'Release launch check' 11 >/dev/null || return 1
      xdotool windowfocus "$window" key --clearmodifiers ctrl+comma || return 1
    fi
    await_project_phrase "$window" "$out/$name-startup.png" '420x56+280+41' 'Settings' 11 >/dev/null || return 1
  elif [[ "$name" == butler-project-reopened ]]; then
    await_text "$window" "$out/$name-startup.png" 'Parity[[:space:]]*Fixture'
  elif [[ "$name" == butler-relative-create ]]; then
    await_text "$window" "$out/$name-startup.png" 'Relative Root' '244x62+0+104'
  elif [[ "$name" == butler-created-project-reopened ]]; then
    await_new_project_workspace "$window" "$out/$name-startup.png"
  elif [[ "$name" == butler-thread-chooser ]]; then
    await_thread_draft "$window" "$out/$name-startup.png" 'Project Beta'
  elif [[ "$name" == butler-root-recent || "$name" == butler-root-depth ]]; then
    await_thread_draft "$window" "$out/$name-startup.png" 'Other Project'
  elif [[ "$name" == butler-file-preview ]]; then
    await_thread_draft "$window" "$out/$name-startup.png" 'Launch Check'
  elif [[ "$name" == *-thread-find || "$name" == *-compact-details || "$name" == *-branch-details ||
          "$name" == *-markdown-find || "$name" == t3-file-preview || "$name" == *-file-panel-toggle ||
          "$name" == *-empty-launcher || "$name" == *-terminal-panel || "$name" == *-terminal-drawer ||
          "$name" == butler-right-panel-restart ]]; then
    local thread_title='Release launch check'
    local thread_app=${name%%-*}
    if [[ "$thread_app" == butler ]]; then thread_title='Does the release open'; fi
    local title_crop
    title_crop=$(thread_find_row_crop "$thread_app") || return 1
    await_project_phrase "$window" "$out/$name-startup.png" "$title_crop" "$thread_title" 11 >/dev/null || return 1
  else
    await_text "$window" "$out/$name-startup.png" 'What should we work on' '465x103+535+355'
  fi
  dimensions=$("${identify[@]}" -format '%wx%h' "$out/$name-startup.png")
  if [[ "$dimensions" != "${width}x${height}" ]]; then
    echo "$name client is $dimensions, expected ${width}x${height}" >&2
    return 1
  fi
  local colors
  colors=$("${identify[@]}" -format '%k' "$out/$name-startup.png")
  if (( colors < 10 )); then
    echo "$name capture is blank or did not finish rendering" >&2
    return 1
  fi
  if [[ "$name" == t3 && "${CAPTURE_REFERENCE_LANDING:-0}" == 1 ]]; then
    xdotool windowfocus "$window" mousemove --window "$window" 365 620 click 1
    xdotool mousemove 1390 890
    if await_text "$window" "$out/t3-after-welcome.png" 'what should we work on' '465x103+535+355'; then
      xdotool windowfocus "$window" mousemove --window "$window" 670 462 click 1
      xdotool mousemove 1390 890
      if await_text "$window" "$out/t3-add-project.png" 'Local folder'; then
        xdotool windowfocus "$window" mousemove --window "$window" 438 230 click 1
        xdotool mousemove 1390 890
        sleep 2
        "${capture[@]}" -window "$window" "$out/t3-local-folder.png"
        xdotool windowfocus "$window" key Escape Escape
        await_text "$window" "$out/t3-after-welcome.png" 'What should we work on' '465x103+535+355'
      else
        xdotool windowfocus "$window" key Escape
        touch "$out/t3-project-sources-unverified"
      fi
      # A profile without a provider must enter the gated scratch composer.
      xdotool windowfocus "$window" mousemove --window "$window" 828 462 click 1
      xdotool mousemove 1390 890
      assert_provider_gate "$window" "$out/t3-scratch-draft.png"
      xdotool windowfocus "$window" mousemove --window "$window" 800 424 click 1
      xdotool mousemove 1390 890
      if ! await_text "$window" "$out/t3-provider-settings.png" 'Add provider|Refresh provider status' ||
         ! assert_disabled_cursor "$window" "$out/t3-provider-settings.png"; then
        touch "$out/t3-provider-settings-unverified"
      else
        capture_about_settings "$window" t3
      fi
    else
      touch "$out/t3-landing-unverified"
    fi
  elif [[ "$name" == t3-new-project-form ]]; then
    capture_reference_new_project_form "$window"
  elif [[ "$name" == butler-new-project-keys ]]; then
    capture_butler_new_project_keys "$window" "$runtime/state/butler"
  elif [[ "$name" == butler-local-folder-filter || "$name" == butler-local-folder-tab ]]; then
    capture_butler_local_folder_filter "$window" "$runtime/state/butler" "$runtime/home" "$name"
  elif [[ "$name" == t3-local-folder-match || "$name" == butler-local-folder-match ]]; then
    capture_local_folder_match "$window" "$name"
  elif [[ "$name" == butler-relative-create ]]; then
    capture_butler_relative_create "$window" "$runtime/state/butler"
  elif [[ "$name" == butler-project-base-settings ]]; then
    capture_butler_project_base_settings "$window" "$runtime/state/butler"
  elif [[ "$name" == t3-sidebar-toggle || "$name" == butler-sidebar-toggle ]]; then
    capture_sidebar_toggle "$window" "$name"
  elif [[ "$name" == t3-git-url-review || "$name" == butler-git-url-review ]]; then
    capture_git_url_review "$window" "${name%-git-url-review}" "$runtime"
  elif [[ "$name" == butler-git-url-keys ]]; then
    capture_butler_git_url_keys "$window"
  elif [[ "$name" == butler && "${VERIFY_BUTLER_ONBOARDING:-0}" == 1 ]]; then
    # Coordinates refer to the fixed-size Welcome fixture captured above.
    # Check durable state and a rendered route, not only a successful X11 click.
    [[ ! -e "$runtime/state/butler/onboarding" ]]
    xdotool windowfocus "$window" mousemove --window "$window" 365 620 click 1
    xdotool mousemove 1390 890
    for ((tick=0; tick<15; tick++)); do
      [[ -f "$runtime/state/butler/onboarding" ]] && break
      kill -0 "$pid" 2>/dev/null || return 1
      sleep 1
    done
    if ! grep -qx 'butler-onboarding-complete-v1' "$runtime/state/butler/onboarding"; then
      echo "Welcome skip did not persist onboarding completion" >&2
      return 1
    fi
    await_text "$window" "$out/butler-after-welcome.png" 'What should we work on' '465x103+535+355'
    verify_scratch_draft "$window" "$out/butler-after-welcome"
  elif [[ "$name" == butler-reopened ]]; then
    verify_scratch_draft "$window" "$out/butler-reopened"
    xdotool windowfocus "$window" mousemove --window "$window" 800 424 click 1
    xdotool mousemove 1390 890
    await_text "$window" "$out/butler-provider-settings.png" 'Display[[:space:]]*name'
    assert_disabled_cursor "$window" "$out/butler-provider-settings.png"
    if [[ "${CAPTURE_REFERENCE_LANDING:-0}" == 1 ]]; then
      capture_about_settings "$window" butler
    fi
  elif [[ "$name" == butler-import ]]; then
    xdotool windowfocus "$window" mousemove --window "$window" 670 462 click 1
    xdotool mousemove 1390 890
    await_text "$window" "$out/butler-add-project.png" 'Local[[:space:]]*folder' '260x24+365+214'
    xdotool windowfocus "$window" mousemove --window "$window" 438 230 click 1
    xdotool mousemove 1390 890
    await_project_phrase "$window" "$out/butler-local-folder.png" '430x112+362+127' 'Directories' 11 >/dev/null
    xdotool windowfocus "$window" mousemove --window "$window" 456 104 click 1
    xdotool key --clearmodifiers ctrl+a
    xdotool type --clearmodifiers "$project_fixture"
    # The input is left of the action. OCR may split a single fixture
    # word visually, but the recognized leaf must still end the query.
    await_text "$window" "$out/butler-local-folder-typed.png" '/Parity[[:space:]]*Fixture[[:space:]|]*$' '350x30+390+91'
    click_project_control "$window" "$out/butler-local-folder-add.png" '100x40+824+84' 'Add Enter' 7
    await_text "$window" "$out/butler-imported.png" 'Parity[[:space:]]*Fixture'
    grep -Fxq "$project_fixture" "$runtime/state/butler/local-projects"
    [[ "$(git -C "$project_fixture" rev-parse --show-toplevel)" == "$project_fixture" ]]
    [[ -z "$(git -C "$project_fixture" status --porcelain)" ]]
  elif [[ "$name" == butler-create-project ]]; then
    create_native_project "$window" "$runtime/state/butler"
  elif [[ "$name" == butler-created-project-reopened ]]; then
    assert_new_project_files "$runtime/state/butler"
  elif [[ "$name" == butler-thread-chooser ]]; then
    capture_native_thread_chooser "$window" "$runtime"
  elif [[ "$name" == butler-root-recent ]]; then
    capture_native_root_recent "$window" || return 1
    if ! capture_native_root_message "$window" butler-root-message; then
      echo 'Optional native palette message hit did not verify' >&2
    fi
  elif [[ "$name" == butler-root-depth ]]; then
    capture_native_root_depth "$window"
  elif [[ "$name" == t3-empty-launcher ]]; then
    capture_empty_launcher "$window" t3
  elif [[ "$name" == t3-terminal-panel ]]; then
    capture_terminal_panel "$window" t3
  elif [[ "$name" == t3-terminal-drawer ]]; then
    capture_terminal_drawer "$window" t3
  elif [[ "$name" == t3-file-panel-toggle ]]; then
    capture_reference_file_preview "$window" "$out/$name-file" || return 1
    capture_file_panel_toggle "$window" t3
  elif [[ "$name" == t3-file-preview ]]; then
    capture_reference_file_preview "$window" || return 1
    if capture_native_file_breadcrumb "$window" t3 /tmp/t3-launch-check-workspace; then
      if ! capture_native_file_breadcrumb_label "$window" t3; then
        echo 'Optional native t3 breadcrumb label navigation did not verify' >&2
      fi
    else
      echo 'Optional native T3 breadcrumb menu did not verify' >&2
    fi
    if ! capture_native_breadcrumb_tooltips "$window" t3 /tmp/t3-launch-check-workspace; then
      echo 'Optional T3 long breadcrumb tooltips did not verify' >&2
    fi
    if ! capture_large_file_search "$window" t3; then
      echo 'Optional reference large-file search did not verify its control' >&2
    fi
    if ! capture_native_gif_preview "$window" t3; then
      echo 'Optional native t3 animated GIF did not verify' >&2
    fi
    if ! capture_native_file_markdown "$window" t3 /tmp/t3-launch-check-workspace; then
      echo 'Optional reference file Markdown route did not verify' >&2
    fi
  elif [[ "$name" == butler-right-panel-restart ]]; then
    capture_native_restored_files "$window" "$runtime" "$pid" || return 1
  elif [[ "$name" == butler-file-panel-toggle || "$name" == butler-empty-launcher ||
          "$name" == butler-terminal-panel || "$name" == butler-terminal-drawer ]]; then
    local row
    row=$(settings_phrase "$out/$name-startup.png" "$(thread_find_row_crop butler)" 'Does the release open' 11) || return 1
    local x y
    read -r x y <<<"$row"
    xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
    local tick
    for ((tick=0; tick<12; tick++)); do
      "${capture[@]}" -window "$window" "$out/$name-chat.png" || return 1
      if thread_find_transcript butler "$out/$name-chat.png"; then break; fi
      sleep 0.3
    done
    (( tick < 12 )) || return 1
    if [[ "$name" == butler-empty-launcher ]]; then
      capture_empty_launcher "$window" butler || return 1
      printf '%s\n' "$pid" >"$runtime/first-butler-pid"
      return
    fi
    if [[ "$name" == butler-terminal-panel ]]; then
      capture_terminal_panel "$window" butler
      return
    fi
    if [[ "$name" == butler-terminal-drawer ]]; then
      capture_terminal_drawer "$window" butler
      return
    fi
    capture_native_file_preview "$window" "$out/$name-opened" || return 1
    capture_file_panel_toggle "$window" butler
  elif [[ "$name" == butler-file-preview ]]; then
    local preview_done=1
    if capture_native_file_preview "$window"; then
      preview_done=0
      # Start the two-tab test before breadcrumb navigation accumulates a
      # third file and a folder tab. The selected file then closes to its
      # actual adjacent tab, not a coincidentally retained arbitrary tab.
      if capture_native_content_search "$window"; then
        if ! capture_native_file_tabs "$window"; then
          echo 'Optional native file tab switch did not verify' >&2
        fi
      else
        echo 'Optional native content search did not verify' >&2
      fi
      if capture_native_file_breadcrumb "$window" butler "$runtime/project"; then
        if ! capture_native_file_breadcrumb_label "$window" butler; then
          echo 'Optional native butler breadcrumb label navigation did not verify' >&2
        fi
      else
        echo 'Optional native Butler breadcrumb menu did not verify' >&2
      fi
      if ! capture_native_png_preview "$window"; then
        echo 'Optional native PNG preview did not verify' >&2
      fi
    fi
    # This opens its own exact file from the palette; a failed optional
    # breadcrumb menu must not prevent an independent hover proof.
    if ! capture_native_breadcrumb_tooltips "$window" butler "$runtime/project"; then
      echo 'Optional Butler long breadcrumb tooltips did not verify' >&2
    fi
    if ! capture_large_file_search "$window" butler "$runtime"; then
      echo 'Optional Butler large-file search did not verify its control' >&2
    fi
    if ! capture_native_file_tree_bulk "$window"; then
      echo 'Optional native file tree bulk expansion did not verify' >&2
    fi
    if ! capture_native_file_mention "$window"; then
      echo 'Optional native file mention clipboard route did not verify' >&2
    fi
    if ! capture_native_jpeg_webp "$window"; then
      echo 'Optional native JPEG/WebP did not verify' >&2
    fi
    if ! capture_native_gif_preview "$window" butler; then
      echo 'Optional native butler animated GIF did not verify' >&2
    fi
    if ! capture_native_file_markdown "$window" butler "$runtime/project"; then
      echo 'Optional Butler file Markdown route did not verify' >&2
    fi
    touch "$out/butler-file-resize-unverified" || return 1
    if capture_native_file_editor "$window" "$runtime"; then
      if ! capture_native_file_resize "$window" "$runtime"; then
        echo 'Optional native resize did not verify' >&2
      fi
    else
      echo 'Optional native workspace editor did not verify' >&2
    fi
    return "$preview_done"
  elif [[ "$name" == t3-thread-find || "$name" == butler-thread-find ]]; then
    capture_native_thread_find "$window" "${name%-thread-find}" "$thread_title" "$ready"
  elif [[ "$name" == t3-compact-details || "$name" == butler-compact-details ]]; then
    capture_native_compact_details "$window" "$thread_app" "$thread_title"
  elif [[ "$name" == t3-branch-details || "$name" == butler-branch-details ]]; then
    capture_native_branch_details "$window" "$thread_app" "$thread_title" "$BRANCH_DETAILS_REF" || return 1
    if ! capture_native_branch_totals "$window" "$thread_app"; then
      echo "$thread_app: optional Details branch line totals did not verify" >&2
    elif ! capture_native_branch_breakdown "$window" "$thread_app"; then
      echo "$thread_app: optional Details change breakdown did not verify" >&2
      xdotool mousemove 1390 890 || true
    fi
    if ! capture_native_commit_preview "$window" "$thread_app"; then
      echo "$thread_app: optional read-only Commit dialog did not verify" >&2
      xdotool key --clearmodifiers Escape || true
    fi
    if ! capture_native_committed_review "$window" "$thread_app" "$ready"; then
      echo 'Optional committed review did not verify; original branch fixture remains independent.' >&2
    else
      if ! capture_native_diff_find "$window" "$thread_app"; then
        echo "$thread_app: optional committed diff Find did not verify" >&2
      fi
      if ! capture_native_review_context "$window" "$thread_app"; then
        echo "$thread_app: optional committed context expansion did not verify" >&2
      fi
    fi
    if ! capture_native_worktree_review "$window" "$thread_app" "$ready"; then
      echo "$thread_app: optional Uncommitted fixture did not verify" >&2
    elif ! capture_native_multiple_review_files "$window" "$thread_app"; then
      echo "$thread_app: optional multiple expanded files did not verify" >&2
    fi
  elif [[ "$name" == t3-markdown-find || "$name" == butler-markdown-find ]]; then
    capture_native_markdown_find "$window" "$thread_app" "$thread_title"
  elif [[ "$name" == *-archive-panel ]]; then
    if [[ "$name" == t3-archive-panel ]]; then
      capture_reference_keybindings_editor "$ready" ||
        printf '%s\n' 'T3: optional connected Keybindings editor did not verify' >&2
    else
      capture_native_keybindings_catalog "$window" ||
        printf '%s\n' 'Butler: optional owned-desktop Keybindings catalog did not verify' >&2
    fi
    capture_native_populated_archive "$window" "${name%%-*}" "$ready" || exit 1
  fi
)

await_text() {
  local window=$1 file=$2 expected=$3 crop=${4:-} tick actual
  local -a image_options ocr_options
  if [[ -n "$crop" ]]; then
    image_options=(-crop "$crop" +repage -resize 350%)
    if [[ "$crop" == '465x103+535+355' || "$crop" == '190x85+620+265' ]]; then
      ocr_options=(--psm 6)
    else
      ocr_options=(--psm 7)
    fi
  else
    image_options=(-resize 150%)
    ocr_options=(--psm 11)
  fi
  for ((tick=0; tick<45; tick++)); do
    "${capture[@]}" -window "$window" "$file"
    # OCR the real frame; window chrome alone does not imply app readiness.
    actual=$(
      "${transform[@]}" "$file" "${image_options[@]}" -colorspace gray -contrast-stretch 1%x1% png:- |
        tesseract stdin stdout "${ocr_options[@]}" 2>/dev/null
    )
    if grep -qiE "$expected" <<<"$actual"; then return 0; fi
    sleep 1
  done
  printf 'Expected text "%s" in %s; last recognized text:\n%s\n' "$expected" "$file" "$actual" >&2
  return 1
}

assert_disabled_cursor() {
  local window=$1 file=$2
  # Read the editor's status, not a different provider's list label.
  await_text "$window" "$file" '^[[:space:]]*Disabled[[:space:]]*$' '190x85+620+265'
}

# Read words from only the sidebar or the page body and convert the exact
# phrase's Tesseract bounding box back to X11 client coordinates. This avoids
# hard-coding row/button positions that differ between the two apps.
settings_ocr() {
  local file=$1 crop=$2 psm=$3 channel=${4:-gray} scale=${5:-300%}
  local -a grayscale=(-colorspace gray)
  if [[ "$channel" == red ]]; then grayscale=(-channel R -separate +channel); fi
  "${transform[@]}" "$file" -crop "$crop" +repage -resize "$scale" \
    "${grayscale[@]}" -contrast-stretch 1%x1% png:- |
    tesseract stdin stdout --psm "$psm" tsv 2>/dev/null
}

settings_phrase() {
  local file=$1 crop=$2 phrase=$3 psm=${4:-11} channel=${5:-gray} scale=${6:-300%}
  local roi_height roi_width x y factor
  case "$scale" in 300%) factor=6 ;; 400%) factor=8 ;; *) return 1 ;; esac
  if [[ ! "$crop" =~ ^([0-9]+)x([0-9]+)\+([0-9]+)\+([0-9]+)$ ]]; then
    return 1
  fi
  roi_width=${BASH_REMATCH[1]}; roi_height=${BASH_REMATCH[2]}
  x=${BASH_REMATCH[3]}; y=${BASH_REMATCH[4]}
  settings_ocr "$file" "$crop" "$psm" "$channel" "$scale" |
    awk -F '\t' -v phrase="$phrase" -v x="$x" -v y="$y" -v w="$roi_width" -v h="$roi_height" -v factor="$factor" '
      BEGIN { n = split(tolower(phrase), want, " ") }
      $1 == 5 && $11 >= 20 && $12 != "" {
        key = $2 FS $3 FS $4 FS $5
        if (key != line) { line = key; matched = 0 }
        word = tolower($12)
        gsub(/^[[:punct:]]+|[[:punct:]]+$/, "", word)
        if (word == "") next
        if (word != want[matched+1]) matched = 0
        if (word != want[matched+1]) next
        if (matched == 0) { left = $7; top = $8; bottom = $8 + $10 }
        if ($8 < top) top = $8
        if ($8 + $10 > bottom) bottom = $8 + $10
        if (++matched == n) {
          cx = (left + $7 + $9) / factor; cy = (top + bottom) / factor
          if (!found && cx >= 0 && cx < w && cy >= 0 && cy < h) {
            printf "%d %d\n", x + cx, y + cy
            found = 1
          }
          matched = 0
        }
      }
      END { if (!found) exit 1 }
    '
}

wait_for_settings_view() {
  local window=$1 file=$2 title=$3 heading=$4 tick header
  # The breadcrumb and first section heading must both match in the same
  # 1280×800 frame; the About sidebar label alone is not a route check.
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$file" || return 1
    header=$(settings_phrase "$file" '410x45+288+42' "Settings $title" 7) || header=
    if [[ -z "$header" && "$title" == 'Open source licenses' ]] &&
       settings_phrase "$file" '80x40+296+47' 'Settings' 7 >/dev/null &&
       settings_phrase "$file" '278x36+379+48' 'Open source licenses' 7 >/dev/null; then
      # The separators can split the two components into separate OCR lines.
      # Require both exact components in separate nonoverlapping header crops.
      header=verified
    fi
    if [[ -n "$header" ]] && settings_phrase "$file" '932x250+294+99' "$heading" >/dev/null; then
      return 0
    fi
    sleep 0.4
  done
  return 1
}

click_settings_phrase() {
  local window=$1 probe=$2 crop=$3 phrase=$4 scroll_x=$5 scroll_y=$6
  local found cx cy tick
  for ((tick=0; tick<7; tick++)); do
    "${capture[@]}" -window "$window" "$probe" || return 1
    if found=$(settings_phrase "$probe" "$crop" "$phrase"); then
      read -r cx cy <<<"$found"
      xdotool windowfocus "$window" mousemove --window "$window" "$cx" "$cy" click 1 || return 1
      xdotool mousemove 1390 890 || return 1
      return 0
    fi
    # Stop and preserve the final diagnostic rather than guessing a click.
    (( tick < 6 )) || break
    xdotool mousemove --window "$window" "$scroll_x" "$scroll_y" click --repeat 4 5 || return 1
    xdotool mousemove 1390 890 || return 1
    sleep 0.4
  done
  return 1
}

capture_about_settings() {
  local window=$1 app=$2 probe="$tmp/$2-about-target.png"
  local about="$out/$app-about-settings.png" notices="$out/$app-open-source-licenses.png"
  local about_unverified="$out/$app-about-settings-unverified"
  local notices_unverified="$out/$app-open-source-licenses-unverified"
  local step='find About in the Settings sidebar'
  touch "$about_unverified" "$notices_unverified"
  if click_settings_phrase "$window" "$probe" '218x704+52+48' 'About' 180 700; then
    step='verify the About breadcrumb and App section'
    if wait_for_settings_view "$window" "$about" 'About' 'App'; then
      rm -f -- "$about_unverified"
      printf '%s: verified the native About route\n' "$app"
      step='find the View licenses button on the About page'
      # The full-body sparse OCR dropped Butler's visible label in
      # run 45363944626. These button crops were verified on both real frames.
      local licenses_crop='140x42+1042+637'
      if [[ "$app" == butler ]]; then licenses_crop='140x42+1042+302'; fi
      if click_settings_phrase "$window" "$probe" "$licenses_crop" 'View licenses' 1120 700; then
        step='verify the Open source licenses breadcrumb and Third-party notices heading'
        if wait_for_settings_view "$window" "$notices" 'Open source licenses' 'Third-party notices'; then
          rm -f -- "$notices_unverified"
          printf '%s: verified the native Third-party notices route\n' "$app"
          if ! capture_archive_settings_empty "$window" "$app" "$notices"; then
            printf '%s: optional empty Archive settings comparison did not verify\n' "$app" >&2
          fi
          return 0
        fi
      fi
    fi
  fi
  if [[ -f "$probe" ]]; then
    cp -- "$probe" "$out/$app-about-target-unverified.png"
  fi
  printf '%s: optional About capture incomplete (could not %s); see unverified markers\n' \
    "$app" "$step" >&2
  return 0
}

# This fixture is the fresh post-onboarding profile in both apps. It verifies
# the empty Archive settings route without mutating a transcript or checkout.
capture_archive_settings_empty() {
  local window=$1 app=$2 prior=$3 sidebar='218x704+52+48' tick
  local evidence="$out/$2-archive-settings-empty.png"
  local probe="$out/$2-archive-settings-empty-target.png"
  local marker="$out/$2-archive-settings-empty-unverified"
  local body='930x360+297+99'
  touch "$marker" || return 1
  ! settings_phrase "$prior" "$body" 'No archived threads' >/dev/null || return 1
  click_settings_phrase "$window" "$probe" "$sidebar" 'Archive' 180 700 || return 1
  wait_for_settings_view "$window" "$evidence" 'Archive' 'Archived threads' || return 1
  # Both the loading body and the empty body use the same route heading.
  # Verify the two empty-state labels together, never the interim spinner.
  for ((tick=0; tick<10; tick++)); do
    if settings_phrase "$evidence" "$body" 'No archived threads' >/dev/null &&
       settings_phrase "$evidence" "$body" 'Archived threads will appear here' >/dev/null; then
      rm -f -- "$marker"
      return 0
    fi
    sleep 0.25
    "${capture[@]}" -window "$window" "$evidence" || return 1
  done
  return 1
}

archive_scope_header_in_frame() {
  local screenshot=$1
  local header='790x66+292+99'
  settings_phrase "$screenshot" "$header" 'Applying settings for' 11 >/dev/null &&
    settings_phrase "$screenshot" "$header" 'All projects' 11 >/dev/null &&
    settings_phrase "$screenshot" "$header" 'across' 11 >/dev/null &&
    { settings_phrase "$screenshot" "$header" 'All environments' 11 >/dev/null ||
      # The previous crop included the chevron after the trigger
      # tightened; OCR then merged it into the label. Read the text only.
      settings_phrase "$screenshot" '119x24+668+116' 'All environments' 7 gray 400% >/dev/null; }
}

# Open the exact project scope chip using the verified header in the same
# window. The popup crop excludes both the chip and the underlying group
# heading; neither can accidentally satisfy the two menu-label checks.
capture_archive_project_menu() {
  local window=$1 app=$2 start=$3 tick point x y opened=0
  local all_row='101x26+499+151' selected_row='102x23+525+187'
  local stem="$out/$2-archive-project-menu"
  local marker="$stem-unverified"
  touch "$marker" || return 1
  point=$(settings_phrase "$start" '113x30+498+110' 'All projects' 7 gray 400%) || return 1
  read -r x y <<<"$point"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<9; tick++)); do
    "${capture[@]}" -window "$window" "$stem.png" || return 1
    if settings_phrase "$stem.png" "$all_row" 'All projects' 7 gray 400% >/dev/null &&
       settings_phrase "$stem.png" "$selected_row" 'Launch Check' 7 gray 400% >/dev/null; then
      opened=1
      break
    fi
    sleep 0.22
  done
  # Dismiss without picking a scope or activating an archive action.
  (( opened )) || return 1
  # With --window, xdotool uses XSendEvent rather than the real focused
  # input path. Test the same unmodified Escape a desktop user sends.
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  for ((tick=0; tick<9; tick++)); do
    "${capture[@]}" -window "$window" "$stem-closed.png" || return 1
    if settings_phrase "$stem-closed.png" '113x30+498+110' 'All projects' 7 gray 400% >/dev/null &&
       ! settings_phrase "$stem-closed.png" "$all_row" 'All projects' 7 gray 400% >/dev/null &&
       ! settings_phrase "$stem-closed.png" "$selected_row" 'Launch Check' 7 gray 400% >/dev/null &&
       settings_phrase "$stem-closed.png" '920x400+300+102' 'Release launch check' 11 >/dev/null; then
      rm -f -- "$marker"
      return 0
    fi
    sleep 0.22
  done
  return 1
}

# The mouse/Escape check left the verified scope trigger focused. Exercise
# native keyboard-only selection and reset in the same synthetic profile.
# Only the non-destructive scope menu is used; verify both rows before Return.
capture_archive_project_keyboard() {
  local window=$1 app=$2 start=$3 tick phase key expect got
  local all_row='101x26+499+151' project_row='110x23+525+187'
  local chip='130x30+493+110' all_chip='113x30+498+110' content='920x400+300+102'
  local stem="$out/$2-archive-project-keyboard"
  touch "$stem-unverified" || return 1
  settings_phrase "$start" "$all_chip" 'All projects' 7 gray 400% >/dev/null || return 1
  for phase in selected restored; do
    if [[ "$phase" == selected ]]; then key=Up; expect='Launch Check'
    else key=Down; expect='All projects'; chip=$all_chip; fi
    xdotool windowfocus "$window" key --clearmodifiers "$key" || return 1
    got=0
    for ((tick=0; tick<6; tick++)); do
      "${capture[@]}" -window "$window" "$stem-$phase-menu.png" || return 1
      if settings_phrase "$stem-$phase-menu.png" "$all_row" 'All projects' 7 gray 400% >/dev/null &&
         settings_phrase "$stem-$phase-menu.png" "$project_row" 'Launch Check' 7 gray 400% >/dev/null; then
        got=1
        break
      fi
      sleep 0.22
    done
    if (( ! got )); then
      xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
      return 1
    fi
    xdotool windowfocus "$window" key --clearmodifiers Return || return 1
    got=0
    for ((tick=0; tick<6; tick++)); do
      "${capture[@]}" -window "$window" "$stem-$phase.png" || return 1
      if settings_phrase "$stem-$phase.png" "$chip" "$expect" 7 gray 400% >/dev/null &&
         ! settings_phrase "$stem-$phase.png" "$all_row" 'All projects' 7 gray 400% >/dev/null &&
         ! settings_phrase "$stem-$phase.png" "$project_row" 'Launch Check' 7 gray 400% >/dev/null &&
         settings_phrase "$stem-$phase.png" "$content" 'Release launch check' 11 >/dev/null; then
        got=1
        break
      fi
      sleep 0.22
    done
    (( got )) || return 1
  done
  rm -f -- "$stem-unverified"
}

# Read-only proof against the synthetic copied profile. Do not activate Confirm.
# The exact fixture row and color-verified destructive glyph identify the
# icon-only action. Never click a guessed position or activate Confirm.
archive_delete_glyph() {
  local screenshot=$1 top=$2 crop="54x29+1126+$2"
  "${transform[@]}" "$screenshot" -crop "$crop" +repage -colorspace sRGB -alpha off -depth 8 rgb:- |
    python3 -c '
import sys
base_y = int(sys.argv[1])
data = sys.stdin.buffer.read()
width, height = 54, 29
if len(data) != width * height * 3:
    raise SystemExit(1)
points = []
for i, (r, g, b) in enumerate(zip(data[::3], data[1::3], data[2::3])):
    if r >= 160 and r - g >= 70 and r - b >= 70:
        points.append((i % width, i // width))
if not 16 <= len(points) <= 160:
    raise SystemExit(1)
left = min(x for x, _ in points)
right = max(x for x, _ in points)
top = min(y for _, y in points)
bottom = max(y for _, y in points)
if not (7 <= right - left <= 20 and 7 <= bottom - top <= 20
        and 4 <= left < right <= 49 and 1 <= top < bottom <= 27):
    raise SystemExit(1)
print(1126 + (left + right) // 2, base_y + (top + bottom) // 2)
' "$top"
}

archive_delete_cancelled_in_frame() {
  local frame=$1
  settings_phrase "$frame" '500x32+327+217' 'Release launch check' 7 gray 400% >/dev/null &&
    ! settings_phrase "$frame" '530x300+375+249' 'Delete thread' 11 >/dev/null
}

# Both probes open only the fixture's OCR-and-icon-verified Delete trigger.
open_archive_delete_confirmation() {
  local window=$1 start=$2 capture_open=$3 point unused row_y x y tick
  point=$(settings_phrase "$start" '920x360+300+99' 'Release launch check' 11) || return 1
  read -r unused row_y <<<"$point"
  [[ "$row_y" =~ ^[0-9]+$ ]] && (( row_y >= 210 && row_y <= 260 )) || return 1
  point=$(archive_delete_glyph "$start" "$((row_y - 3))") || return 1
  read -r x y <<<"$point"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$capture_open" || return 1
    if settings_phrase "$capture_open" '530x300+375+249' 'Delete thread' 11 >/dev/null &&
       settings_phrase "$capture_open" '530x300+375+249' 'This permanently clears conversation history for this thread' 11 >/dev/null &&
       # Sparse OCR on the whole modal omitted both visible buttons in
       # run 46267733742. Read each measured button independently.
       settings_phrase "$capture_open" '65x27+716+439' 'Cancel' 7 gray 300% >/dev/null &&
       settings_phrase "$capture_open" '75x27+795+439' 'Confirm' 7 gray 300% >/dev/null; then
      return 0
    fi
    sleep 0.23
  done
  return 1
}

# Count a straight span of blue inset ring pixels, not a blue speck. OCR
# separately confirms the alert and its two controls before any key is sent.
archive_focus_ring_span() {
  local frame=$1 action=$2 crop
  case "$action" in
    Cancel) crop='60x13+719+433' ;;
    Confirm) crop='66x13+800+433' ;;
    *) return 1 ;;
  esac
  "${transform[@]}" "$frame" -crop "$crop" +repage -colorspace sRGB -alpha off -depth 8 rgb:- |
    python3 -c '
import sys
raw = sys.stdin.buffer.read()
width = int(sys.argv[1])
if len(raw) != width * 13 * 3:
    raise SystemExit(1)
best = 0
for i in range(0, len(raw), width * 3):
    span = 0
    for j in range(i, i + width * 3, 3):
        r, g, b = raw[j:j+3]
        span = span + 1 if r < 100 and 45 <= g <= 135 and b >= 160 and b - g >= 65 else 0
        best = max(best, span)
print(best)
' "${crop%%x*}"
}

# Independent of the preceding Escape check. Never send Enter or Space;
# the fixture modal is closed by Escape even if a diagnostic step fails.
capture_archive_delete_focus_cycle() {
  local window=$1 app=$2 start=$3 phase key a b status=0
  local stem="$out/$2-archive-delete-focus"
  touch "$stem-unverified" || return 1
  if open_archive_delete_confirmation "$window" "$start" "$stem-first.png"; then
    sleep 0.4
    for phase in settled tab reverse; do
      case "$phase" in
        settled) key='' ;;
        tab) key=Tab ;;
        reverse) key=Shift+Tab ;;
      esac
      if [[ -n "$key" ]]; then
        xdotool windowfocus "$window" key --clearmodifiers "$key" || { status=1; break; }
        sleep 0.32
      fi
      "${capture[@]}" -window "$window" "$stem-$phase.png" || { status=1; break; }
    done
    if (( ! status )); then
      for phase in first settled tab reverse; do
        a=$(archive_focus_ring_span "$stem-$phase.png" Cancel) || { status=1; break; }
        b=$(archive_focus_ring_span "$stem-$phase.png" Confirm) || { status=1; break; }
        printf '%s Cancel=%s Confirm=%s\n' "$phase" "$a" "$b"
      done > "$stem-spans.txt"
      if awk '
        { split($2, c, "="); split($3, f, "=") }
        $1 == "settled" { initial = c[2] >= 25 && f[2] < 10 }
        $1 == "tab" { forward = c[2] < 10 && f[2] >= 25 }
        $1 == "reverse" { reverse = c[2] >= 25 && f[2] < 10 }
        END { exit !(initial && forward && reverse) }
      ' "$stem-spans.txt"; then
        touch "$stem-ring-match" || status=1
      else
        touch "$stem-ring-mismatch" || status=1
      fi
    fi
  else
    status=1
  fi
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  for ((a=0; a<6; a++)); do
    "${capture[@]}" -window "$window" "$stem-closed.png" || return 1
    if archive_delete_cancelled_in_frame "$stem-closed.png"; then
      (( ! status )) || return 1
      rm -f -- "$stem-unverified"
      return 0
    fi
    sleep 0.23
  done
  return 1
}

capture_archive_delete_confirm_cancel() {
  local window=$1 app=$2 start=$3
  local marker="$out/$app-archive-delete-confirm-unverified"
  local capture_open="$out/$app-archive-delete-confirm.png"
  local capture_closed="$out/$app-archive-delete-cancelled.png"
  local point x y tick
  touch "$marker" || return 1
  open_archive_delete_confirmation "$window" "$start" "$capture_open" || return 1
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$capture_closed" || return 1
    if archive_delete_cancelled_in_frame "$capture_closed"; then
      rm -f -- "$marker"
      return 0
    fi
    sleep 0.23
  done
  # In run 46270161780 Butler's post-Escape capture was pixel-identical
  # to the dialog. Exercise the real Cancel button separately so a keyboard
  # regression cannot prevent collecting unrelated Archive proof.
  local pointer="$out/$app-archive-delete-pointer-cancelled.png"
  "${capture[@]}" -window "$window" "$pointer" || return 1
  settings_phrase "$pointer" '530x300+375+249' 'Delete thread' 11 >/dev/null || return 1
  point=$(settings_phrase "$pointer" '65x27+716+439' 'Cancel' 7 gray 300%) || return 1
  read -r x y <<<"$point"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$pointer" || return 1
    if archive_delete_cancelled_in_frame "$pointer"; then
      touch "$out/$app-archive-delete-pointer-cancel-verified" || return 1
      break
    fi
    sleep 0.23
  done
  # The failed Escape path remains unverified even if pointer Cancel works.
  return 1
}

# Inspect the Electron OS menu on an isolated X11 desktop. Capturing the
# application client would miss a separately managed toolkit popup window.
capture_reference_archive_row_context() {
  local window=$1 start=$2 point x y location screen_x screen_y crop tick
  local stem="$out/t3-archive-row-context"
  touch "$stem-unverified" || return 1
  point=$(settings_phrase "$start" '500x32+327+217' 'Release launch check' 7 gray 400%) || return 1
  read -r x y <<<"$point"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" || return 1
  location=$(xdotool getmouselocation --shell) || return 1
  screen_x=$(awk -F= '$1=="X" {print $2}' <<<"$location")
  screen_y=$(awk -F= '$1=="Y" {print $2}' <<<"$location")
  [[ "$screen_x" =~ ^[0-9]+$ && "$screen_y" =~ ^[0-9]+$ ]] || return 1
  (( screen_x >= 20 && screen_y >= 20 )) || return 1
  crop="230x130+$((screen_x - 12))+$((screen_y - 8))"
  "${capture[@]}" -window root "$stem-before.png" || return 1
  ! settings_phrase "$stem-before.png" "$crop" 'Unarchive' 11 >/dev/null || return 1
  xdotool click 3 || return 1
  local opened=0
  for ((tick=0; tick<8; tick++)); do
    if "${capture[@]}" -window root "$stem.png" &&
       settings_phrase "$stem.png" "$crop" 'Unarchive' 11 >/dev/null &&
       settings_phrase "$stem.png" "$crop" 'Delete' 11 >/dev/null; then
      opened=1
      break
    fi
    sleep 0.23
  done
  # Never select either native menu command, even on failure.
  xdotool key --clearmodifiers Escape || return 1
  (( opened )) || return 1
  for ((tick=0; tick<8; tick++)); do
    "${capture[@]}" -window root "$stem-closed.png" || return 1
    if ! settings_phrase "$stem-closed.png" "$crop" 'Unarchive' 11 >/dev/null &&
       ! settings_phrase "$stem-closed.png" "$crop" 'Delete' 11 >/dev/null; then
      "${capture[@]}" -window "$window" "$stem-archive-after.png" || return 1
      settings_phrase "$stem-archive-after.png" '500x32+327+217' 'Release launch check' 7 gray 400% >/dev/null || return 1
      rm -f -- "$stem-unverified"
      return 0
    fi
    sleep 0.23
  done
  return 1
}

capture_reference_archive_focus() {
  local ready=$1 tick
  local target="$out/t3-archive-panel-confirmation-focus.json"
  local marker="$out/t3-archive-panel-confirmation-focus-unverified"
  [[ -s "$ready" ]] || return 1
  touch "$marker" "$ready.archive-confirmation-focus" || return 1
  for ((tick=0; tick<36; tick++)); do
    if [[ -s "$target" ]]; then
      # Keep the report even when its observations disagree with expectations.
      python3 - "$target" <<'PYFOCUS' || return 1
import json, sys
with open(sys.argv[1], encoding="utf-8") as handle:
    result = json.load(handle)
fields = {
    "focusedAfterMount", "tabReachedConfirm", "reverseTabReachedCancel",
    "archivedRowPreserved", "focusRestoredToDelete",
}
assert set(result) == fields and all(isinstance(result[name], bool) for name in fields)
PYFOCUS
      rm -f -- "$marker"
      return 0
    fi
    sleep 0.35
  done
  return 1
}

capture_native_populated_archive() {
  local window=$1 app=$2 electron_ready=${3:-} prefix="$out/$2-archive-panel"
  local marker="$prefix-unverified" content='920x400+300+102'
  touch "$marker" || return 1
  click_settings_phrase "$window" "$prefix-target.png" '218x704+52+48' 'Archive' 180 700 || return 1
  wait_for_settings_view "$window" "$prefix-open.png" 'Archive' 'Launch Check' || return 1
  settings_phrase "$prefix-open.png" "$content" 'Release launch check' 11 >/dev/null || return 1
  settings_phrase "$prefix-open.png" "$content" 'Archived' 11 >/dev/null || return 1
  settings_phrase "$prefix-open.png" "$content" 'Created' 11 >/dev/null || return 1
  ! settings_phrase "$prefix-open.png" "$content" 'No archived threads' 11 >/dev/null || return 1
  if [[ "$app" == t3 ]]; then
    capture_reference_archive_focus "$electron_ready" ||
      printf '%s: optional Archive confirmation focus did not verify\n' "$app" >&2
  fi
  capture_archive_delete_confirm_cancel "$window" "$app" "$prefix-open.png" ||
    printf '%s: optional Archive Delete confirmation did not verify\n' "$app" >&2
  if [[ -f "$out/$app-archive-delete-cancelled.png" &&
        ! -e "$out/$app-archive-delete-confirm-unverified" ]]; then
    capture_archive_delete_focus_cycle "$window" "$app" "$out/$app-archive-delete-cancelled.png" ||
      printf '%s: optional Archive focus-ring cycle did not verify\n' "$app" >&2
  fi
  if archive_scope_header_in_frame "$prefix-open.png"; then
    cp -- "$prefix-open.png" "$out/$app-archive-scope-default.png" || return 1
    capture_archive_project_menu "$window" "$app" "$prefix-open.png" ||
      printf '%s: optional Archive project menu did not verify\n' "$app" >&2
  fi
  if [[ -f "$out/$app-archive-project-menu-closed.png" &&
        ! -e "$out/$app-archive-project-menu-unverified" ]]; then
    capture_archive_project_keyboard "$window" "$app" "$out/$app-archive-project-menu-closed.png" ||
      printf '%s: optional Archive project keyboard flow did not verify\n' "$app" >&2
  fi
  if [[ "$app" == t3 && -f "$out/t3-archive-project-menu-closed.png" &&
        ! -e "$out/t3-archive-project-menu-unverified" ]]; then
    capture_reference_archive_row_context "$window" "$out/t3-archive-project-menu-closed.png" ||
      printf '%s: optional Archive row context menu did not verify\n' "$app" >&2
  fi
  printf '%s
' 'Opened Archive settings and verified the exact synthetic project, archived thread and date labels. No archive mutation was executed.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

# The connected reference is separate from Butler's disconnected catalog.
# Only the disposable Electron fixture can navigate to the unsaved editor.
capture_reference_keybindings_editor() {
  local ready=$1 prefix="$out/t3-keybindings-editor" tick
  [[ -s "$ready" ]] || return 1
  touch "$prefix-unverified" "$ready.keybindings-editor" || return 1
  for ((tick=0; tick<64; tick++)); do
    if [[ -s "$prefix-geometry.json" && -s "$prefix-draft.png" && -s "$prefix-command.png" ]]; then
      rm -f -- "$prefix-unverified"
      return 0
    fi
    sleep 0.35
  done
  return 1
}

# Positive owned-desktop catalog and unsaved editor, without a config write.
capture_native_keybindings_catalog() {
  local window=$1 prefix="$out/butler-keybindings-connected" tick point x y
  local body='920x470+300+95' input='675x160+297+110'
  touch "$prefix-unverified" || return 1
  "${capture[@]}" -window "$window" "$prefix-target.png" || return 1
  # Archive leaves the Settings rail scrolled. In the native failure artifact
  # Keybindings was visible at the very top but outside broad OCR's text lines.
  if point=$(settings_phrase "$prefix-target.png" '205x28+64+43' 'Keybindings' 7); then
    read -r x y <<<"$point"
    xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  else
    # If it is completely above the viewport, scroll the verified sidebar area
    # to the top first. Do not click a guessed row coordinate.
    xdotool windowfocus "$window" mousemove --window "$window" 165 180 click --repeat 12 4 || return 1
    click_settings_phrase "$window" "$prefix-target.png" '218x430+52+48' 'Keybindings' 165 180 || return 1
  fi
  wait_for_settings_view "$window" "$prefix-open.png" 'Keybindings' 'Navigation' || return 1
  ! settings_phrase "$prefix-open.png" "$body" 'Connect an environment to change keybindings' 11 >/dev/null || return 1
  settings_phrase "$prefix-open.png" "$body" 'Command Palette Toggle' 11 >/dev/null || return 1
  click_settings_phrase "$window" "$prefix-search.png" "$input" 'Search keybindings' 540 151 || return 1
  xdotool type --clearmodifiers "file picker" || return 1
  for ((tick=0; tick<8; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-filtered.png" || return 1
    if settings_phrase "$prefix-filtered.png" "$body" 'File Picker Toggle' 11 >/dev/null &&
       ! settings_phrase "$prefix-filtered.png" "$body" 'Command Palette Toggle' 11 >/dev/null; then
      break
    fi
    sleep 0.22
  done
  (( tick < 8 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  for ((tick=0; tick<8; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-cleared.png" || return 1
    if settings_phrase "$prefix-cleared.png" "$body" 'Command Palette Toggle' 11 >/dev/null &&
       settings_phrase "$prefix-cleared.png" "$input" 'Search keybindings' 11 >/dev/null; then
      rm -f -- "$prefix-unverified"
      capture_native_keybindings_editor "$window" ||
        printf '%s\n' 'Butler: optional owned Keybindings Add form did not verify' >&2
      return 0
    fi
    sleep 0.22
  done
  return 1
}

# Reach the end of the open scrollable list with physical mouse movement
# over the affordance; do not select a command or click a Settings control.
capture_native_keybindings_hover_end() {
  local window=$1 prefix=$2 trigger_x=$3 trigger_y=$4 tick x y point last_x last_y
  local marker="$prefix-hover-unverified" candidate="$prefix-hover-probe.png"
  touch "$marker" || return 1
  # The fixture is the 1280x800 non-clamped popup. The 28 px trigger,
  # 4 px offset, 290 px menu and 24 px hit area put its center here.
  x=$((trigger_x + 90))
  y=$((trigger_y + 296))
  (( x > 670 && x < 962 && y > 625 && y < 655 )) || return 1
  xdotool mousemove --window "$window" "$((x - 2))" "$y" || return 1
  xdotool mousemove --window "$window" "$x" "$y" || return 1
  # The roughly 100 selectable commands step every 40ms. The positive
  # last-option OCR check, not the delay alone, verifies displacement.
  # The broad sparse crop missed this exact row on the successful T3 still;
  # recognize the expected footer line and preserve the last probe on failure.
  for ((tick=0; tick<20; tick++)); do
    sleep 0.25
    "${capture[@]}" -window "$window" "$candidate" || return 1
    if point=$(settings_phrase "$candidate" '185x26+668+616' 'Usage Period 90 days' 7); then
      read -r last_x last_y <<<"$point"
      # At the list end the final row center is seven pixels above the
      # arrow center (1 px rim, 4 px list padding and 14 px half row).
      (( last_x > 664 && last_y >= y - 11 && last_y <= y - 3 )) || continue
      xdotool mousemove 1390 890 || return 1
      "${capture[@]}" -window "$window" "$prefix-hover-end.png" || return 1
      point=$(settings_phrase "$prefix-hover-end.png" '185x26+668+616' 'Usage Period 90 days' 7) || return 1
      read -r last_x last_y <<<"$point"
      (( last_x > 664 && last_y >= y - 11 && last_y <= y - 3 )) || return 1
      rm -f -- "$marker" "$candidate"
      return 0
    fi
  done
  xdotool mousemove 1390 890 || return 1
  return 1
}

keybindings_editor_phrase() {
  local file=$1 stage=$2
  case "$stage" in
    route) settings_phrase "$file" '410x45+288+42' 'Settings Keybindings' 7 ;;
    add) settings_phrase "$file" '165x32+968+225' 'Add keybinding' 7 ;;
    draft) settings_phrase "$file" '215x39+342+308' 'New keybinding' 7 ;;
    key) settings_phrase "$file" '163x37+897+320' 'Unassigned' 7 ;;
    command) settings_phrase "$file" '149x36+664+321' 'Command' 7 ;;
    *) return 1 ;;
  esac
}

capture_native_keybindings_editor() {
  local window=$1 prefix="$out/butler-keybindings-editor" tick point= x y
  touch "$prefix-unverified" || return 1
  # The scoped route puts Add near y242. In run 46293078652 the old
  # multiregion crop missed its visible label and the generic helper
  # scrolled away from the Add control on retry. Do not change route
  # position merely because OCR has not recognized the still.
  for ((tick=0; tick<8; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-target.png" || return 1
    if keybindings_editor_phrase "$prefix-target.png" route >/dev/null &&
       point=$(keybindings_editor_phrase "$prefix-target.png" add); then
      break
    fi
    sleep 0.25
  done
  [[ -n "$point" ]] || return 1
  read -r x y <<<"$point"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  point=
  for ((tick=0; tick<8; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-draft.png" || return 1
    if keybindings_editor_phrase "$prefix-draft.png" route >/dev/null &&
       keybindings_editor_phrase "$prefix-draft.png" draft >/dev/null &&
       keybindings_editor_phrase "$prefix-draft.png" key >/dev/null &&
       point=$(keybindings_editor_phrase "$prefix-draft.png" command); then
      break
    fi
    sleep 0.25
  done
  [[ -n "$point" ]] || return 1
  read -r x y <<<"$point"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<8; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-command.png" || return 1
    if settings_phrase "$prefix-command.png" '895x390+328+197' 'Appearance Cycle' 11 >/dev/null &&
       settings_phrase "$prefix-command.png" '895x390+328+197' 'Chat Find' 11 >/dev/null; then
      capture_native_keybindings_hover_end "$window" "$prefix" "$x" "$y" ||
        printf '%s\n' 'Butler optional keybinding picker hover verification pending' >&2
      # No command is selected and Save was never activated.
      xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
      rm -f -- "$prefix-unverified"
      return 0
    fi
    sleep 0.25
  done
  return 1
}

verify_native_archive_panels() {
  local source=$1 root="$tmp/paired-archive-panel" app name runtime binary rc
  mkdir -m 700 -- "$root" || return 1
  touch "$out/t3-archive-panel-unverified" "$out/butler-archive-panel-unverified" "$out/archive-panel-pair-unverified" || return 1
  python3 "$(dirname -- "${BASH_SOURCE[0]}")/seed-archive-desktop-fixture.py" "$source" "$root" || return 1
  for app in t3 butler; do
    name="$app-archive-panel"
    runtime="$root/$name"
    mkdir -m 700 -- "$runtime/home" || return 1
    binary="$butler"; [[ "$app" != t3 ]] || binary="$t3/t3code"
    HOME="$runtime/home" T3CODE_HOME="$runtime/t3-code" T3CODE_TELEMETRY_ENABLED=false \
      T3CODE_DISABLE_AUTO_UPDATE=true GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 \
      BUTLER_ARCHIVE_FOCUS_TRACE=1 CAPTURE_PROFILE="paired-archive-panel/$name" \
      capture_one "$name" "$binary"
    rc=$?
    (( rc == 0 )) || printf '%s: optional archive panel did not verify
' "$app" >&2
  done
  [[ ! -e "$out/t3-archive-panel-unverified" && ! -e "$out/butler-archive-panel-unverified" ]] || return 1
  cmp -s -- "$out/t3-archive-panel-notes.txt" "$out/butler-archive-panel-notes.txt" || return 1
  compare_frames t3-archive-panel-open butler-archive-panel-open archive-panel '926x408+304+95' || return 1
  rm -f -- "$out/archive-panel-pair-unverified"
  if [[ -f "$out/t3-archive-scope-default.png" && -f "$out/butler-archive-scope-default.png" ]]; then
    compare_frames t3-archive-scope-default butler-archive-scope-default archive-scope '790x66+292+99' || return 1
  else
    touch "$out/archive-scope-pair-unverified" || return 1
  fi
  if [[ -f "$out/t3-archive-project-menu.png" && -f "$out/butler-archive-project-menu.png" &&
        ! -e "$out/t3-archive-project-menu-unverified" && ! -e "$out/butler-archive-project-menu-unverified" ]]; then
    compare_frames t3-archive-project-menu butler-archive-project-menu archive-project-menu '310x106+493+140' || return 1
  else
    touch "$out/archive-project-menu-pair-unverified" || return 1
  fi
  if [[ -f "$out/t3-archive-delete-confirm.png" && -f "$out/butler-archive-delete-confirm.png" &&
        ! -e "$out/t3-archive-delete-confirm-unverified" && ! -e "$out/butler-archive-delete-confirm-unverified" ]]; then
    compare_frames t3-archive-delete-confirm butler-archive-delete-confirm archive-delete-confirm '600x310+340+247' || return 1
  else
    touch "$out/archive-delete-confirm-pair-unverified" || return 1
  fi
}

assert_provider_gate() {
  local window=$1 file=$2
  await_text "$window" "$file" 'Enable a provider in Settings to send a message' '600x64+295+333'
}

verify_scratch_draft() {
  local window=$1 prefix=$2
  xdotool windowfocus "$window" mousemove --window "$window" 828 462 click 1
  xdotool mousemove 1390 890
  assert_provider_gate "$window" "$prefix-scratch.png"
}

await_project_phrase() {
  local window=$1 file=$2 crop=$3 phrase=$4 psm=$5 coords tick
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$file" || return 1
    if coords=$(settings_phrase "$file" "$crop" "$phrase" "$psm"); then
      printf '%s\n' "$coords"
      return 0
    fi
    sleep 0.4
  done
  printf 'Could not find "%s" in %s (crop %s)\n' "$phrase" "$file" "$crop" >&2
  return 1
}

click_project_control() {
  local window=$1; shift
  local coords x y
  coords=$(await_project_phrase "$window" "$@") || return 1
  read -r x y <<<"$coords"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool mousemove 1390 890
}

await_new_project_workspace() {
  local window=$1 file=$2 tick
  # Match the selected project in the workspace composer, not text in
  # the picker or the breadcrumb's responsive layout; confirm the gate too.
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$file" || return 1
    if settings_phrase "$file" '380x33+485+290' "$new_project_title" 7 >/dev/null &&
       settings_phrase "$file" '600x64+295+333' \
         'Enable a provider in Settings to send a message' 7 >/dev/null; then
      return 0
    fi
    sleep 0.4
  done
  printf 'Could not verify the project workspace title and provider gate in %s\n' "$file" >&2
  return 1
}

assert_new_project_files() {
  local profile=$1 root canonical tracked registry
  root="$profile/projects/$new_project_slug"
  canonical=$(realpath -e -- "$root") || return 1
  [[ "$canonical" == "$root" && -d "$root/.git" ]] || return 1
  [[ "$(git -C "$root" rev-parse --show-toplevel)" == "$canonical" ]] || return 1
  grep -Fxq -- "# $new_project_title" "$root/README.md" || return 1
  [[ -s "$root/assets/icon.svg" ]] || return 1
  # ls-files visits the index both after commit and when no Git identity is
  # configured and Butler leaves the two files staged instead.
  tracked=$(git -C "$root" ls-files) || return 1
  [[ "$tracked" == $'README.md\nassets/icon.svg' ]] || return 1
  registry=$(cat -- "$profile/local-projects") || return 1
  [[ "$registry" == "$(printf '%s\ntitle\t"%s"' "$canonical" "$new_project_title")" ]]
}

create_native_project() {
  local window=$1 profile=$2
  [[ ! -e "$profile/local-projects" && ! -e "$profile/projects/$new_project_slug" ]] || return 1
  # The landing button, source palette and inherited input row bounds are
  # from the existing 1280×800 import captures. A crop only limits OCR;
  # the script never clicks without a recognized, exact control label.
  click_project_control "$window" "$out/butler-create-project-landing.png" \
    '160x40+604+442' 'Add project' 7 || return 1
  click_project_control "$window" "$out/butler-create-project-sources.png" \
    '574x240+353+81' 'New project' 11 || return 1
  click_project_control "$window" "$out/butler-create-project-name.png" \
    '510x40+390+84' 'Project name' 7 || return 1
  xdotool type --clearmodifiers "$new_project_title" || return 1
  await_project_phrase "$window" "$out/butler-create-project-named.png" \
    '510x40+390+84' "$new_project_title" 7 >/dev/null || return 1
  click_project_control "$window" "$out/butler-create-project-submit.png" \
    '114x36+807+87' 'Create' 7 || return 1
  await_new_project_workspace "$window" "$out/butler-created-project.png" || return 1
  assert_new_project_files "$profile" || {
    echo 'Created workspace rendered, but its local Git scaffold or project registry did not match' >&2
    return 1
  }
}

capture_butler_new_project_keys() {
  local window=$1 state=$2 tick
  local prefix="$out/butler-new-project-keys"
  local title='Picker Key Fixture' slug='picker-key-fixture'
  local input='400x40+389+84' footer='570x41+353+249'
  local row='220x32+365+191' sources='574x320+353+120'
  [[ ! -e "$state/local-projects" && ! -e "$state/projects/$slug" ]] || return 1
  click_project_control "$window" "$prefix-landing.png" '160x40+604+442' 'Add project' 7 || return 1
  click_project_control "$window" "$prefix-sources-before.png" "$sources" 'New project' 11 || return 1
  click_project_control "$window" "$prefix-empty.png" "$input" 'Project name' 7 || return 1
  xdotool type --clearmodifiers "$title" || return 1
  await_project_phrase "$window" "$prefix-typed.png" "$input" "$title" 7 >/dev/null || return 1
  xdotool windowfocus "$window" key --clearmodifiers Down || return 1

  # Only send Enter once, from a frame showing the typed name, actual result,
  # selected-action footer and the newly modified Create accessory.
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-selected.png" || return 1
    if settings_phrase "$prefix-selected.png" "$input" "$title" 7 >/dev/null &&
       settings_phrase "$prefix-selected.png" "$row" 'Add existing project' 11 >/dev/null &&
       settings_phrase "$prefix-selected.png" "$footer" 'Enter Select' 7 >/dev/null &&
       settings_phrase "$prefix-selected.png" '153x33+768+89' 'Create Ctrl Enter' 7 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || { echo 'Native New Project selection was not verified; Enter was not sent' >&2; return 1; }
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-sources-after.png" || return 1
    if settings_phrase "$prefix-sources-after.png" "$sources" 'Sources' 11 >/dev/null &&
       settings_phrase "$prefix-sources-after.png" "$sources" 'Local folder' 11 >/dev/null &&
       settings_phrase "$prefix-sources-after.png" "$sources" 'Git URL' 11 >/dev/null &&
       ! settings_phrase "$prefix-sources-after.png" "$input" "$title" 7 >/dev/null; then
      [[ ! -e "$state/local-projects" && ! -e "$state/projects/$slug" ]] || return 1
      return 0
    fi
    sleep 0.4
  done
  echo 'Native New Project Enter did not return to Sources without creation' >&2
  return 1
}

verify_butler_new_project_keys() (
  local name='butler-new-project-keys' rc
  local state="$tmp/$name/state/butler" marker="$out/$name-unverified" notes="$out/$name-capture-notes.txt"
  touch "$marker" || return 1
  echo 'Native Linux New Project selected-route check; disposable profile; separate click/create baseline retained.' >"$notes" || return 1
  mkdir -p "$state" || return 1
  printf '%s\n' 'butler-onboarding-complete-v1' >"$state/onboarding" || return 1
  set +e
  capture_one "$name" "$butler"
  rc=$?
  set -e
  if (( rc != 0 )) || [[ -e "$state/local-projects" || -e "$state/projects/picker-key-fixture" ]]; then
    echo 'New Project keyboard capture unverified; raw frames diagnostic only.' | tee -a "$notes" >&2
    return 1
  fi
  rm -f -- "$marker" || return 1
  echo 'New Project fixture verified: Down selected Add existing, one Return opened Sources, no project created or registered.' | tee -a "$notes"
)

capture_butler_local_folder_filter() {
  local window=$1 state=$2 home=$3 name=$4 tick coords x y frame
  local prefix="$out/$name"
  local input='430x40+389+84' rows='430x188+362+155' add='156x40+767+84'
  [[ ! -e "$state/local-projects" ]] || return 1
  click_project_control "$window" "$prefix-landing.png" '160x40+604+442' 'Add project' 7 || return 1
  click_project_control "$window" "$prefix-sources.png" '574x320+353+120' 'Local folder' 11 || return 1
  await_project_phrase "$window" "$prefix-empty.png" '430x112+362+127' 'Directories' 11 >/dev/null || return 1
  if [[ "$name" != butler-local-folder-tab ]]; then
    xdotool windowfocus "$window" mousemove --window "$window" 450 104 click 1 || return 1
  fi
  # In the keyboard fixture the input must already have focus.
  xdotool key --clearmodifiers ctrl+a || return 1
  xdotool type --clearmodifiers "$home/" || return 1
  frame="$prefix-unfiltered.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if settings_phrase "$frame" "$rows" 'Alpha' 11 >/dev/null &&
       settings_phrase "$frame" "$rows" 'Alpine' 11 >/dev/null &&
       ! settings_phrase "$frame" "$rows" 'Hidden Fixture' 11 >/dev/null &&
       ! settings_phrase "$frame" "$rows" 'Alpine File' 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  if [[ "$name" == butler-local-folder-tab ]]; then
    # With both results visible, Tab must expand "a" to "Alp" without
    # leaving the input. Then typing "i" distinguishes it from a no-op.
    xdotool type --clearmodifiers a || return 1
    xdotool windowfocus "$window" key --clearmodifiers Tab || return 1
    xdotool type --clearmodifiers i || return 1
  else
    xdotool type --clearmodifiers 'alpi' || return 1
  fi
  frame="$prefix-filtered.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if coords=$(settings_phrase "$frame" "$rows" 'Alpine' 11) &&
       settings_phrase "$frame" "$add" 'Create Add Enter' 7 >/dev/null &&
       ! settings_phrase "$frame" "$rows" 'Alpha' 11 >/dev/null &&
       ! settings_phrase "$frame" "$rows" 'Alpine File' 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  if [[ "$name" == butler-local-folder-tab ]]; then
    # Send the second Tab only after the real filtered row is visible.
    xdotool windowfocus "$window" key --clearmodifiers Tab || return 1
  else
    read -r x y <<<"$coords"
    # The only result click is bound to real Alpine row pixels. Never use Open.
    xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  fi
  xdotool mousemove 1390 890 || return 1
  await_project_phrase "$window" "$prefix-browsed.png" "$rows" 'Nested Child' 11 >/dev/null || return 1
  settings_phrase "$prefix-browsed.png" "$add" 'Add Enter' 7 >/dev/null || return 1
  [[ ! -e "$state/local-projects" ]] || return 1
  if [[ "$name" == butler-local-folder-tab ]]; then
    # Up from the unhighlighted input selects the only child, not Parent.
    # A successful Return then reveals a name unique to that child listing.
    xdotool windowfocus "$window" key --clearmodifiers Up Return || return 1
    await_project_phrase "$window" "$prefix-entered.png" "$rows" 'Keyboard Proof' 11 >/dev/null || return 1
    ! settings_phrase "$prefix-entered.png" "$rows" 'Nested Child' 11 >/dev/null || return 1
    [[ ! -e "$state/local-projects" ]] || return 1
  fi
}

verify_butler_local_folder_filter() (
  local name=${1:-butler-local-folder-filter} rc
  local runtime="$tmp/$name" marker="$out/$name-unverified" notes="$out/$name-capture-notes.txt"
  touch "$marker" || return 1
  printf 'Optional Butler-only %s using a disposable home; separate manual-import fixture retained.\n' "$name" >"$notes" || return 1
  mkdir -p "$runtime/home/Alpha" "$runtime/home/Alpine/Nested Child" "$runtime/home/.Hidden Fixture" "$runtime/state/butler" || return 1
  if [[ "$name" == butler-local-folder-tab ]]; then
    mkdir -p "$runtime/home/Alpine/Nested Child/Keyboard Proof" || return 1
  fi
  touch "$runtime/home/Alpine File" || return 1
  printf '%s\n' 'butler-onboarding-complete-v1' >"$runtime/state/butler/onboarding" || return 1
  set +e
  HOME="$runtime/home" capture_one "$name" "$butler"
  rc=$?
  set -e
  if (( rc != 0 )) || [[ -e "$runtime/state/butler/local-projects" ]]; then
    echo 'Local folder typeahead unverified; raw frames are diagnostic only.' | tee -a "$notes" >&2
    return 1
  fi
  rm -f -- "$marker" || return 1
  if [[ "$name" == butler-local-folder-tab ]]; then
    echo 'Local folder keyboard verified without clicking the input: Tab extended a to Alp, typing i filtered to Alpine, Tab showed Nested Child, and Up then Return showed Keyboard Proof without registration.' | tee -a "$notes"
  else
    echo 'Local folder fixture verified: typed filter excluded Alpha, clicking Alpine showed Nested Child, and no project was registered.' | tee -a "$notes"
  fi
)

capture_local_folder_match() {
  local window=$1 name=$2 tick frame="$out/$2.png"
  # Isolate the short query from the wider Create & Add accessory.
  local input='84x28+390+91' rows='430x116+362+157' accessory='165x40+756+84'
  if [[ "$name" == t3-* ]]; then
    click_project_control "$window" "$out/$name-welcome.png" '240x42+270+601' 'Start without an agent' 7 || return 1
  fi
  click_project_control "$window" "$out/$name-landing.png" '160x40+604+442' 'Add project' 7 || return 1
  click_project_control "$window" "$out/$name-sources.png" '574x320+353+120' 'Local folder' 11 || return 1
  # Both native apps receive the same path into the same disposable home.
  # Click the already visible input area (not Add) and do not press Enter.
  await_project_phrase "$window" "$out/$name-initial.png" '430x112+362+127' 'Directories' 11 >/dev/null || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 450 104 click 1 || return 1
  xdotool key --clearmodifiers ctrl+a || return 1
  xdotool type --clearmodifiers '~/alpi' || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if "${transform[@]}" "$frame" -crop "$input" +repage -resize 350% -colorspace gray png:- |
       tesseract stdin stdout --psm 7 -c tessedit_char_whitelist='~/alpi' 2>/dev/null | grep -qFx '~/alpi' &&
       settings_phrase "$frame" "$accessory" 'Create Add Enter' 7 >/dev/null &&
       settings_phrase "$frame" "$rows" 'Alpine' 11 >/dev/null &&
       ! settings_phrase "$frame" "$rows" 'Alpha' 11 >/dev/null &&
       ! settings_phrase "$frame" "$rows" 'Alpine File' 11 >/dev/null; then
      return 0
    fi
    sleep 0.4
  done
  return 1
}

verify_local_folder_match() (
  local home="$tmp/local-folder-matched-home" state="$tmp/butler-local-folder-match/state/butler"
  local marker="$out/local-folder-match-unverified" notes="$out/local-folder-match-capture-notes.txt"
  local t3_rc butler_rc
  touch "$marker" || return 1
  printf '%s\n' 'Optional matched X11 fixture: two disposable profiles, same home containing Alpha, Alpine and Alpine File, type ~/alpi and do not add.' >"$notes" || return 1
  mkdir -p "$home/Alpha" "$home/Alpine" "$state" || return 1
  touch "$home/Alpine File" || return 1
  printf '%s\n' 'butler-onboarding-complete-v1' >"$state/onboarding" || return 1
  set +e
  HOME="$home" T3CODE_HOME="$tmp/t3-local-folder-match/t3-code" T3CODE_TELEMETRY_ENABLED=false \
    T3CODE_DISABLE_AUTO_UPDATE=true capture_one t3-local-folder-match "$t3/AppRun"
  t3_rc=$?
  HOME="$home" capture_one butler-local-folder-match "$butler"
  butler_rc=$?
  set -e
  if (( t3_rc != 0 || butler_rc != 0 )) || [[ -e "$state/local-projects" ]]; then
    printf 'Local folder match unverified (T3=%d, Butler=%d); images diagnostic only.\n' "$t3_rc" "$butler_rc" | tee -a "$notes" >&2
    return 1
  fi
  compare_frames t3-local-folder-match butler-local-folder-match local-folder-match || return 1
  rm -f -- "$marker" || return 1
  printf '%s\n' 'Both native fixtures verified ~/alpi with only Alpine visible; no project added. Diff is not a parity verdict.' | tee -a "$notes"
)

capture_butler_relative_create() {
  local window=$1 state=$2 prefix="$out/butler-relative-create"
  local root="$tmp/butler-relative-create/repo/Relative Root" registry="$state/local-projects"
  local boxes='430x188+362+155' create='156x40+767+84'
  local requested="$root/New Base/Native Folder" tick
  [[ "$(cat -- "$registry")" == "$root" && ! -e "$requested" ]] || return 1
  # Confirm the disposable project's sidebar before clicking its folder-plus
  # icon (the 28 px header action at x=208, y=64 at this fixed width).
  await_project_phrase "$window" "$prefix-workspace.png" '244x62+0+104' 'Relative Root' 11 >/dev/null || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 208 64 click 1 || return 1
  click_project_control "$window" "$prefix-sources.png" '574x320+353+120' 'Local folder' 11 || return 1
  await_project_phrase "$window" "$prefix-starting.png" '430x112+362+127' 'Directories' 11 >/dev/null || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+a || return 1
  xdotool type --clearmodifiers './src/' || return 1
  await_project_phrase "$window" "$prefix-project.png" "$boxes" 'Project Only' 11 >/dev/null || return 1
  ! settings_phrase "$prefix-project.png" "$boxes" 'Home Only' 11 >/dev/null || return 1

  xdotool key --clearmodifiers ctrl+a || return 1
  xdotool type --clearmodifiers '../other/' || return 1
  await_project_phrase "$window" "$prefix-sibling.png" "$boxes" 'Sibling Only' 11 >/dev/null || return 1
  ! settings_phrase "$prefix-sibling.png" "$boxes" 'Project Only' 11 >/dev/null || return 1
  [[ "$(cat -- "$registry")" == "$root" && ! -e "$requested" ]] || return 1

  xdotool key --clearmodifiers ctrl+a || return 1
  xdotool type --clearmodifiers './New Base/Native Folder' || return 1
  # Send Enter only after both the real header action and the missing-folder
  # empty state are visible, and only in the disposable profile.
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-missing.png" || return 1
    if settings_phrase "$prefix-missing.png" "$create" 'Create Add Enter' 7 >/dev/null &&
       settings_phrase "$prefix-missing.png" '500x95+389+137' 'Press Enter to create this folder' 7 >/dev/null &&
       "${transform[@]}" "$prefix-missing.png" -crop '365x30+389+89' +repage -resize 350% -colorspace gray png:- |
         tesseract stdin stdout --psm 7 2>/dev/null | grep -qiE 'New Base/Native Folder'; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  [[ "$(cat -- "$registry")" == "$root" && ! -e "$requested" ]] || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  for ((tick=0; tick<15; tick++)); do
    [[ -d "$requested" && "$(head -n1 -- "$registry")" == "$requested" ]] && break
    sleep 0.4
  done
  [[ -d "$requested" && "$(cat -- "$registry")" == "$requested"$'
'"$root" ]] || return 1
  [[ -z "$(find "$requested" -mindepth 1 -print -quit)" ]] || return 1
  await_project_phrase "$window" "$prefix-added.png" '244x62+0+104' 'Native Folder' 11 >/dev/null || return 1
  ! settings_phrase "$prefix-added.png" "$create" 'Create Add Enter' 7 >/dev/null
}

verify_butler_relative_create() (
  local name=butler-relative-create rc
  local runtime="$tmp/$name" marker="$out/$name-unverified" notes="$out/$name-capture-notes.txt"
  local root="$tmp/$name/repo/Relative Root" state="$tmp/$name/state/butler"
  touch "$marker" || return 1
  printf '%s
' 'Optional X11 fixture: explicit relative lookup and confirmed folder creation in an isolated local profile.' >"$notes" || return 1
  mkdir -p "$runtime/home/src/Home Only" "$root/src/Project Only" "$runtime/repo/other/Sibling Only" "$state" || return 1
  printf '%s
' 'butler-onboarding-complete-v1' >"$state/onboarding" || return 1
  printf '%s
' "$root" >"$state/local-projects" || return 1
  set +e
  HOME="$runtime/home" capture_one "$name" "$butler"
  rc=$?
  set -e
  (( rc == 0 )) || { echo 'Relative folder fixture unverified; image files are diagnostic only.' >>"$notes"; return 1; }
  rm -f -- "$marker" || return 1
  printf '%s
' 'Verified active-project relative navigation, parent-context navigation, and creating exactly the selected empty folder only after Enter.' >>"$notes"
)

capture_butler_project_base_settings() {
  local window=$1 state=$2 prefix="$out/butler-project-base-settings" tick
  local sidebar='205x66+46+392' body='845x270+335+99'
  local editor='420x40+389+84' rows='430x180+362+152'
  [[ ! -e "$state/local-projects" ]] || return 1
  await_project_phrase "$window" "$prefix-workspace.png" '465x103+535+355' 'What should we work on' 11 >/dev/null || return 1
  # The fixed-width empty workspace footer shows the gear icon at this point.
  xdotool windowfocus "$window" mousemove --window "$window" 36 776 click 1 || return 1
  click_project_control "$window" "$prefix-provider.png" "$sidebar" 'Threads' 11 || return 1
  await_project_phrase "$window" "$prefix-threads.png" "$body" 'Add project starts in' 11 >/dev/null || return 1
  settings_phrase "$prefix-threads.png" "$body" 'Clone into host folders' 11 >/dev/null || return 1
  settings_phrase "$prefix-threads.png" "$body" 'Sources' 11 >/dev/null || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 1218 66 click 1 || return 1

  click_project_control "$window" "$prefix-after.png" '160x40+604+442' 'Add project' 7 || return 1
  click_project_control "$window" "$prefix-local-sources.png" '574x320+353+120' 'Local folder' 11 || return 1
  await_project_phrase "$window" "$prefix-local.png" "$rows" 'Configured Folder' 11 >/dev/null || return 1
  ! settings_phrase "$prefix-local.png" "$rows" 'Home Decoy' 11 >/dev/null || return 1
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1

  click_project_control "$window" "$prefix-before-git.png" '160x40+604+442' 'Add project' 7 || return 1
  click_project_control "$window" "$prefix-git-sources.png" '574x320+353+120' 'Git URL' 11 || return 1
  click_project_control "$window" "$prefix-git-url.png" "$editor" 'Enter Git clone URL' 7 || return 1
  xdotool type --clearmodifiers 'Fixture/ReviewClone' || return 1
  # Continue opens a local preview only. Never send Enter or click Clone after it.
  click_project_control "$window" "$prefix-continue.png" '128x40+789+84' 'Continue Enter' 7 || return 1
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-git-review.png" || return 1
    if "${transform[@]}" "$prefix-git-review.png" -crop "$editor" +repage -resize 350% -colorspace gray png:- |
        tesseract stdin stdout --psm 7 2>/dev/null | grep -qiE 'Sources/github[.]com/Fixture/ReviewClone'; then
      [[ ! -e "$state/local-projects" && ! -e "$tmp/butler-project-base-settings/home/Sources/github.com" ]] || return 1
      if ! capture_native_palette_settings "$window" "$state" "$body"; then
        echo 'Optional palette-to-settings route did not verify' >&2
      fi
      return 0
    fi
    sleep 0.4
  done
  return 1
}

capture_native_palette_settings() {
  local window=$1 state=$2 body=$3 prefix="$out/butler-palette-settings"
  local marker="$out/butler-palette-settings-unverified" input='405x39+386+84'
  local rows='510x130+367+133' frame tick
  touch "$marker" || return 1
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  await_project_phrase "$window" "$prefix-landing.png" '465x103+535+355' 'What should we work on' 11 >/dev/null || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+k || return 1
  await_project_phrase "$window" "$prefix-open.png" "$input" 'Search commands projects and threads' 7 >/dev/null || return 1
  xdotool type --clearmodifiers ghq || return 1
  frame="$prefix-filtered.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if palette_text "$frame" "$input" ghq &&
       settings_phrase "$frame" "$rows" 'Clone into host folders' 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  frame="$prefix-routed.png"
  # The filtered palette row also contains "Clone into host folders".
  # It must not satisfy the gate before the real Settings route appears.
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if palette_settings_routed "$frame" "$body"; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  [[ "$(cat -- "$state/add-project-base-directory")" == Sources && "$(cat -- "$state/clone-into-host-folders")" == 1 ]] || return 1
  rm -f -- "$marker"
}

palette_settings_routed() {
  local frame=$1 body=$2
  settings_phrase "$frame" '408x30+330+51' 'Threads' 11 >/dev/null &&
    settings_phrase "$frame" "$body" 'Clone into host folders' 11 >/dev/null &&
    settings_phrase "$frame" "$body" 'Add project starts in' 11 >/dev/null
}

verify_butler_project_base_settings() (
  local name=butler-project-base-settings rc
  local runtime="$tmp/$name" marker="$out/$name-unverified" notes="$out/$name-capture-notes.txt"
  local state="$tmp/$name/state/butler"
  touch "$marker" || return 1
  printf '%s
' 'Optional X11 fixture: local Threads settings plus their effects on Local and Git URL review. No checkout or external network request.' >"$notes" || return 1
  mkdir -p "$runtime/home/Sources/Configured Folder" "$runtime/home/Home Decoy" "$state" || return 1
  printf '%s
' 'butler-onboarding-complete-v1' >"$state/onboarding" || return 1
  printf %s 'Sources' >"$state/add-project-base-directory" || return 1
  printf %s 1 >"$state/clone-into-host-folders" || return 1
  set +e
  HOME="$runtime/home" capture_one "$name" "$butler"
  rc=$?
  set -e
  (( rc == 0 )) || { echo 'Settings fixture unverified; images are diagnostic only.' >>"$notes"; return 1; }
  rm -f -- "$marker" || return 1
  printf '%s
' 'Verified local Threads controls, configured Local folder listing, and configured host-layout review without checkout.' >>"$notes"
)

capture_sidebar_toggle() {
  local window=$1 name=$2 prefix="$out/$2" tick
  local nav='210x100+10+41' hero='580x111+351+345'
  if [[ "$name" == t3-* ]]; then
    click_project_control "$window" "$prefix-welcome.png" '240x42+270+601' 'Start without an agent' 7 || return 1
  fi
  await_project_phrase "$window" "$prefix-expanded.png" "$nav" 'No projects yet' 11 >/dev/null || return 1
  settings_phrase "$prefix-expanded.png" "$nav" 'Search' 11 >/dev/null || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 27 20 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-collapsed.png" || return 1
    if settings_phrase "$prefix-collapsed.png" "$hero" 'What should we work on' 11 >/dev/null &&
       ! settings_phrase "$prefix-collapsed.png" "$nav" 'Search' 11 >/dev/null &&
       ! settings_phrase "$prefix-collapsed.png" "$nav" 'No projects yet' 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 27 20 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  await_project_phrase "$window" "$prefix-restored.png" "$nav" 'No projects yet' 11 >/dev/null || return 1
  settings_phrase "$prefix-restored.png" "$nav" 'Search' 11 >/dev/null || return 1
  if ! capture_root_palette_landing "$window" "${name%%-*}" "$nav"; then
    echo "$name: optional palette capture did not complete" >&2
  fi
}

capture_root_palette_landing() {
  local window=$1 app=$2 nav=$3 marker="$out/$2-root-palette-landing-unverified"
  local file="$out/$app-root-palette-landing.png" candidate="$tmp/$app-root-palette-landing-probe.png"
  local input='435x45+365+78' list='550x390+365+130' tick
  touch "$marker" || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+k || return 1
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$candidate" || return 1
    if settings_phrase "$candidate" "$input" 'Search commands projects and threads' 7 >/dev/null &&
       settings_phrase "$candidate" "$list" 'Actions' 11 >/dev/null &&
       settings_phrase "$candidate" "$list" 'Add project' 11 >/dev/null; then
      cp -- "$candidate" "$file" || return 1
      break
    fi
    sleep 0.4
  done
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  if (( tick < 15 )) &&
     await_project_phrase "$window" "$tmp/$app-root-palette-landing-dismissed.png" "$nav" 'No projects yet' 11 >/dev/null; then
    rm -f -- "$marker" || return 1
  else
    echo "$app: optional native root landing palette did not verify" >&2
  fi
}

verify_sidebar_toggle_pair() (
  local notes="$out/sidebar-toggle-capture-notes.txt" marker="$out/sidebar-toggle-pair-unverified"
  local t3_rc butler_rc home="$tmp/sidebar-toggle-home" state="$tmp/butler-sidebar-toggle/state/butler"
  touch "$marker" || return 1
  printf '%s
' 'Optional native sidebar toggle pair. Same disposable landing state, two independent profiles, no project actions.' >"$notes" || return 1
  mkdir -p "$home" "$state" || return 1
  printf '%s
' 'butler-onboarding-complete-v1' >"$state/onboarding" || return 1
  set +e
  HOME="$home" T3CODE_HOME="$tmp/t3-sidebar-toggle/t3-code" T3CODE_TELEMETRY_ENABLED=false \
    T3CODE_DISABLE_AUTO_UPDATE=true capture_one t3-sidebar-toggle "$t3/AppRun"
  t3_rc=$?
  HOME="$home" capture_one butler-sidebar-toggle "$butler"
  butler_rc=$?
  set -e
  if (( t3_rc != 0 || butler_rc != 0 )) || [[ -e "$state/local-projects" ]]; then
    printf 'Sidebar toggle pair unverified (T3=%s, Butler=%s); raw images are diagnostic only.\n' "$t3_rc" "$butler_rc" >>"$notes"
    return 1
  fi
  compare_frames t3-sidebar-toggle-collapsed butler-sidebar-toggle-collapsed sidebar-toggle-collapsed || return 1
  rm -f -- "$marker" || return 1
  printf '%s
' 'Both apps concealed the sidebar, kept the landing content, and exposed the same visible control to restore it.' >>"$notes"
  touch "$out/root-palette-landing-pair-unverified" || return 1
  if [[ ! -e "$out/t3-root-palette-landing-unverified" &&
        ! -e "$out/butler-root-palette-landing-unverified" &&
        -f "$out/t3-root-palette-landing.png" && -f "$out/butler-root-palette-landing.png" ]] &&
     compare_frames t3-root-palette-landing butler-root-palette-landing root-palette-landing; then
    rm -f -- "$out/root-palette-landing-pair-unverified" || return 1
    printf '%s
' 'Native root palette landing comparison captured; any differing controls or positions remain diagnostic.' >>"$notes"
  fi
)

verify_native_new_project() {
  local profile='butler-new-project' location rc
  location="$tmp/$profile/state/butler"
  touch "$out/butler-create-project-unverified" "$out/butler-created-project-reopened-unverified"
  # Onboarding has its own native check. Seed only its documented marker
  # here, keeping this profile isolated from the existing import and About fixtures.
  mkdir -p "$location"
  printf '%s\n' 'butler-onboarding-complete-v1' >"$location/onboarding"
  set +e
  CAPTURE_PROFILE="$profile" capture_one butler-create-project "$butler"
  rc=$?
  set -e
  if (( rc != 0 )); then
    echo 'Requested native New project smoke failed; see butler-create-project-unverified' >&2
    return 1
  fi
  rm -f -- "$out/butler-create-project-unverified"
  set +e
  CAPTURE_PROFILE="$profile" capture_one butler-created-project-reopened "$butler"
  rc=$?
  set -e
  if (( rc != 0 )); then
    echo 'Requested native New project reopen failed; see butler-created-project-reopened-unverified' >&2
    return 1
  fi
  rm -f -- "$out/butler-created-project-reopened-unverified"
  echo 'Native New project creation, local Git scaffold, and title after restart verified'
}

await_reference_project_form() {
  local window=$1 file=$2 input=$3 destination=$4 tick coords
  # Project name is unique to the pinned New project form. Confirm the
  # destination preview in the same frame so a similarly named row is not
  # mistaken for a focusable input or a completed name change.
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$file" || return 1
    coords=$(settings_phrase "$file" '510x40+390+84' "$input" 7) || coords=
    if [[ -n "$coords" ]] && settings_phrase "$file" '574x190+353+125' "$destination" >/dev/null; then
      printf '%s\n' "$coords"
      return 0
    fi
    sleep 0.4
  done
  printf 'Could not verify the T3 New project form (%s and %s) in %s\n' "$input" "$destination" "$file" >&2
  return 1
}

capture_reference_new_project_form() {
  local window=$1 coords x y
  # Only open the local form in this fresh T3 profile. Never activate Create,
  # send a prompt, or open a provider/remote repository option.
  click_project_control "$window" "$out/t3-create-project-welcome.png" \
    '240x42+270+601' 'Start without an agent' 7 || return 1
  click_project_control "$window" "$out/t3-create-project-landing.png" \
    '160x40+604+442' 'Add project' 7 || return 1
  click_project_control "$window" "$out/t3-create-project-sources.png" \
    '574x240+353+81' 'New project' 11 || return 1
  [[ -n "${T3CODE_HOME:-}" && ! -e "$T3CODE_HOME/projects/$new_project_slug" ]] || return 1
  coords=$(await_reference_project_form "$window" "$out/t3-create-project-name.png" \
    'Project name' 'Goes in') || return 1
  rm -f -- "$out/t3-create-project-name-unverified"
  read -r x y <<<"$coords"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool type --clearmodifiers "$new_project_title" || return 1
  xdotool mousemove 1390 890 || return 1
  await_reference_project_form "$window" "$out/t3-create-project-named.png" \
    "$new_project_title" 'Creates' >/dev/null || return 1
  if [[ -e "$T3CODE_HOME/projects/$new_project_slug" ]]; then
    echo 'T3 New project was unexpectedly written; do not use the comparison frames' >&2
    touch "$out/t3-create-project-name-unverified"
    return 1
  fi
  rm -f -- "$out/t3-create-project-named-unverified"
}

verify_reference_new_project_form() {
  local profile='t3-new-project-form' capture_rc state
  local notes="$out/new-project-form-capture-notes.txt"
  touch "$out/t3-create-project-name-unverified" "$out/t3-create-project-named-unverified"
  printf '%s\n' \
    'Fresh native X11 local New project forms, empty and with the same typed title: Native Created Project.' \
    'The reference form was not submitted. The Butler creation/restart smoke is separate.' \
    'The two apps use different temporary profile and project roots; path previews and raw diffs are diagnostic, not parity claims.' \
    'See provenance.txt for exact builds; any *-unverified marker means the associated frame or pair is diagnostic only.' \
    >"$notes"
  set +e
  T3CODE_HOME="$tmp/$profile/home" CAPTURE_PROFILE="$profile" capture_one "$profile" "$t3/AppRun"
  capture_rc=$?
  set -e
  if (( capture_rc != 0 )); then
    echo 'Optional T3 New project form capture incomplete; see t3-create-project-*-unverified markers' \
      | tee -a "$notes" >&2
  fi
  for state in name named; do
    if [[ "${VERIFY_BUTLER_NEW_PROJECT:-0}" == 1 && ! -e "$out/butler-create-project-unverified" &&
          ! -e "$out/t3-create-project-$state-unverified" &&
          -f "$out/t3-create-project-$state.png" && -f "$out/butler-create-project-$state.png" ]] &&
       compare_frames "t3-create-project-$state" "butler-create-project-$state" "new-project-form-$state"; then
      rm -f -- "$out/new-project-form-$state-pair-unverified"
      printf 'New project form %s: verified route pair (raw diagnostic diff)\n' "$state" | tee -a "$notes"
    else
      touch "$out/new-project-form-$state-pair-unverified"
      printf 'New project form %s: optional pair not verified\n' "$state" | tee -a "$notes" >&2
    fi
  done
}

# Compare one recognized line literally. Tesseract sometimes inserts spaces
# around URL punctuation, but case, slashes, the tilde and .git must all match.
project_literal() {
  local file=$1 crop=$2 expected=$3 psm=$4 recognized
  recognized=$(
    "${transform[@]}" "$file" -crop "$crop" +repage -resize 400% \
      -colorspace gray -contrast-stretch 1%x1% png:- |
      tesseract stdin stdout --psm "$psm" 2>/dev/null
  ) || return 1
  sed 's/[[:space:]]//g' <<<"$recognized" | grep -Fxq -- "$expected"
}

# Unlike project_literal, the palette checks keep real inter-word spaces:
# they must reject a different query that merely collapses to the same bytes.
palette_text() {
  local file=$1 crop=$2 expected=$3 recognized
  recognized=$(
    "${transform[@]}" "$file" -crop "$crop" +repage -resize 400%       -colorspace gray -contrast-stretch 1%x1% png:- |
      tesseract stdin stdout --psm 7 2>/dev/null
  ) || return 1
  [[ "$recognized" != *$'\n'* ]] || return 1
  recognized=$(sed -E 's/^[[:space:]]+|[[:space:]]+$//g; s/[[:space:]]+/ /g; s/[[:space:]]*[|]$//' <<<"$recognized")
  [[ "$recognized" == "$expected" ]]
}

git_destination_frame() {
  local app=$1 frame=$2 destination=$3 remote=$4
  local query action_crop='174x34+744+87'
  [[ "$app" == t3 || "$app" == butler ]] || return 1
  # Read only the destination, separately from the Enter accessory.
  # A focused raw frame can show a caret, but no other query difference passes.
  query=$(
    "${transform[@]}" "$frame" -crop '132x26+390+92' +repage -resize 400% -colorspace gray png:- |
      tesseract stdin stdout --psm 7 2>/dev/null | tr -d '[:space:]'
  ) || return 1
  [[ "$query" == "$destination" || "$query" == "$destination|" ]] || return 1
  project_literal "$frame" "$action_crop" 'Create&CloneEnter' 7 &&
    project_literal "$frame" '120x32+363+127' 'Repository' 7 &&
    { project_literal "$frame" '345x22+390+189' "$remote" 7 ||
      project_literal "$frame" '345x22+390+177' "$remote" 7; } &&
    { project_literal "$frame" '205x24+363+222' 'Selectwheretoclone' 7 ||
      project_literal "$frame" '180x21+363+204' 'Selectwheretoclone' 7; }
}

capture_git_url_review() {
  local window=$1 app=$2 runtime=$3 tick coords x y
  local url_input='ButlerFixture/CaseRepo'
  local remote='https://github.com/ButlerFixture/CaseRepo.git'
  local destination='~/CaseRepo'
  local prefix="$out/$app-git-url-review"
  # Both existing New project native frames use this input row. Limit clicks
  # to the expected controls and their respective halves of the palette.
  local input_crop='395x40+389+84' submit_crop='134x42+791+83'
  if [[ "$app" == t3 ]]; then
    click_project_control "$window" "$prefix-welcome.png" \
      '240x42+270+601' 'Start without an agent' 7 || return 1
  fi
  click_project_control "$window" "$prefix-landing.png" \
    '160x40+604+442' 'Add project' 7 || return 1
  # The actual T3 and Butler Sources frames include a similarly described
  # GitHub repository row. Match the plain Git URL control, not its neighbor.
  click_project_control "$window" "$prefix-sources.png" \
    '574x380+353+81' 'Git URL' 11 || return 1
  click_project_control "$window" "$prefix-empty.png" \
    "$input_crop" 'Enter Git clone URL' 7 || return 1
  xdotool type --clearmodifiers "$url_input" || return 1
  xdotool mousemove 1390 890 || return 1

  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-typed.png" || return 1
    coords=$(settings_phrase "$prefix-typed.png" "$submit_crop" 'Continue' 7) || coords=
    if [[ -n "$coords" ]] && project_literal "$prefix-typed.png" "$input_crop" "$url_input" 7; then
      break
    fi
    sleep 0.4
  done
  if (( tick == 15 )); then
    printf '%s: did not verify the exact shorthand and Continue in the URL entry step\n' "$app" >&2
    return 1
  fi
  rm -f -- "$prefix-typed-unverified"

  # Pinned T3 CommandPalette.tsx:2191-2232 normalizes the plain URL and
  # switches to confirm locally; provider lookup is a different branch.
  # Its clone dispatch is only in the subsequent confirm step (:2278-2337).
  # This is the ONLY click on the action accessory, after OCR says Continue.
  read -r x y <<<"$coords"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool mousemove 1390 890 || return 1

  # No more clicks or keys. Confirm the exact destination and normalized
  # remote from the same image as the Repository/Select where to clone UI.
  for ((tick=0; tick<15; tick++)); do
    local frame="$prefix-destination.png"
    "${capture[@]}" -window "$window" "$frame" || return 1
    if git_destination_frame "$app" "$frame" "$destination" "$remote"; then
      break
    fi
    sleep 0.4
  done
  if (( tick == 15 )); then
    printf '%s: did not verify %s and %s in the destination step\n' "$app" "$remote" "$destination" >&2
    return 1
  fi
  if [[ -e "$HOME/CaseRepo" || -L "$HOME/CaseRepo" ||
        -e "$runtime/state/butler/local-projects" ]] ||
     compgen -G "$HOME/.butler-clone-*" >/dev/null; then
    echo "$app: unexpected clone filesystem state; both frames are diagnostic only" >&2
    touch "$prefix-typed-unverified"
    return 1
  fi
  rm -f -- "$prefix-destination-unverified"
}

verify_git_url_review_pairs() {
  local app name runtime binary rc state
  local notes="$out/git-url-review-capture-notes.txt"
  printf '%s\n' \
    'Native Git URL review from fresh, separate X11 test profiles: ButlerFixture/CaseRepo.' \
    'Expected normalized URL: https://github.com/ButlerFixture/CaseRepo.git; displayed draft destination: ~/CaseRepo.' \
    'Continue was the last click. Clone was not clicked and no Enter was sent. T3 lists directories from its local test home.' \
    'These frames verify local review, not clone execution or transport. See provenance.txt; unverified frames are diagnostic only.' \
    >"$notes"
  for app in t3 butler; do
    name="$app-git-url-review"
    runtime="$tmp/$name"
    mkdir -p -m 700 "$runtime/home/FixtureFolder" "$runtime/state/butler"
    touch "$out/$name-typed-unverified" "$out/$name-destination-unverified"
    binary="$t3/AppRun"
    if [[ "$app" == butler ]]; then
      binary="$butler"
      printf '%s\n' 'butler-onboarding-complete-v1' >"$runtime/state/butler/onboarding"
    fi
    set +e
    HOME="$runtime/home" T3CODE_HOME="$runtime/t3-code" \
      GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 capture_one "$name" "$binary"
    rc=$?
    set -e
    if (( rc != 0 )); then
      printf '%s: optional Git URL review incomplete; see unverified markers\n' "$app" | tee -a "$notes" >&2
    fi
  done
  for state in typed destination; do
    if [[ ! -e "$out/t3-git-url-review-$state-unverified" &&
          ! -e "$out/butler-git-url-review-$state-unverified" ]] &&
       compare_frames "t3-git-url-review-$state" "butler-git-url-review-$state" "git-url-review-$state"; then
      rm -f -- "$out/git-url-review-$state-pair-unverified"
      printf 'Git URL %s: verified route pair (raw diagnostic diff)\n' "$state" | tee -a "$notes"
    else
      touch "$out/git-url-review-$state-pair-unverified"
      printf 'Git URL %s: optional pair not verified\n' "$state" | tee -a "$notes" >&2
    fi
  done
}

git_url_key_frame() {
  local file=$1 phase=$2 query=${3:-}
  local input='395x40+389+84' accessory='134x42+791+83' sources='574x380+353+81'
  [[ $("${identify[@]}" -format '%wx%h' "$file") == '1280x800' ]] || return 1
  case "$phase" in
    before-backspace)
      # Normal line OCR can misread the disposable trailing X as lowercase.
      # Retry as a raw line, but require exact case in either read.
      [[ -n "$query" ]] &&
        { project_literal "$file" "$input" "${query}X" 7 ||
          project_literal "$file" "$input" "${query}X" 13; } &&
        settings_phrase "$file" "$accessory" 'Continue' 7 >/dev/null
      ;;
    typed)
      [[ -n "$query" ]] && project_literal "$file" "$input" "$query" 7 &&
        settings_phrase "$file" "$accessory" 'Continue' 7 >/dev/null
      ;;
    empty)
      settings_phrase "$file" "$input" 'Enter Git clone URL' 7 >/dev/null &&
        settings_phrase "$file" '500x35+389+161' 'Enter a Git clone URL and press Enter to continue' 7 >/dev/null
      ;;
    sources)
      settings_phrase "$file" "$sources" 'Git URL' 11 >/dev/null &&
        settings_phrase "$file" "$sources" 'Local folder' 11 >/dev/null &&
        settings_phrase "$file" "$sources" 'GitHub repository' 11 >/dev/null
      ;;
    closed)
      settings_phrase "$file" '470x104+535+355' 'What should we work on' 11 >/dev/null &&
        settings_phrase "$file" '160x40+604+442' 'Add project' 7 >/dev/null &&
        ! settings_phrase "$file" "$input" 'Enter Git clone URL' 7 >/dev/null
      ;;
    destination)
      git_destination_frame butler "$file" '~/CaseRepo' 'https://github.com/ButlerFixture/CaseRepo.git'
      ;;
    *) return 1 ;;
  esac
}

await_git_url_key_frame() {
  local window=$1 file=$2 phase=$3 tick; shift 3
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$file" || return 1
    if git_url_key_frame "$file" "$phase" "$@"; then return 0; fi
    # A focus caret can affect single-line OCR. Retry only the capture.
    sleep 0.4
  done
  printf 'Butler Git URL keyboard fixture: unverified %s (%s)\n' "$phase" "${file##*/}" >&2
  return 1
}

git_clone_typeahead_frame() {
  local frame=$1 input=$2 rows=$3
  palette_text "$frame" "$input" '~/FixtureFolder/Review Alpi' &&
    settings_phrase "$frame" "$rows" 'Review Alpine' 11 >/dev/null &&
    ! settings_phrase "$frame" "$rows" 'Review Alpha' 11 >/dev/null &&
    ! settings_phrase "$frame" "$rows" 'Review Alpine File' 11 >/dev/null
}

capture_butler_git_url_keys() {
  local window=$1 prefix="$out/butler-git-url-keys"
  local query='ButlerFixture/CaseRepo' input='395x40+389+84' sources='574x380+353+81'
  click_project_control "$window" "$prefix-landing.png" '160x40+604+442' 'Add project' 7 || return 1
  click_project_control "$window" "$prefix-sources.png" "$sources" 'Git URL' 11 || return 1
  click_project_control "$window" "$prefix-empty.png" "$input" 'Enter Git clone URL' 7 || return 1
  xdotool type --clearmodifiers "${query}X" || return 1
  await_git_url_key_frame "$window" "$prefix-before-backspace.png" before-backspace "$query" || return 1
  xdotool windowfocus "$window" key --clearmodifiers BackSpace || return 1
  await_git_url_key_frame "$window" "$prefix-edited.png" typed "$query" || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+a BackSpace || return 1
  await_git_url_key_frame "$window" "$prefix-cleared.png" empty || return 1
  xdotool windowfocus "$window" key --clearmodifiers BackSpace || return 1
  await_git_url_key_frame "$window" "$prefix-back-to-sources.png" sources || return 1

  click_project_control "$window" "$prefix-sources-for-escape.png" "$sources" 'Git URL' 11 || return 1
  click_project_control "$window" "$prefix-empty-for-escape.png" "$input" 'Enter Git clone URL' 7 || return 1
  await_git_url_key_frame "$window" "$prefix-before-escape.png" empty || return 1
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  await_git_url_key_frame "$window" "$prefix-closed.png" closed || return 1

  click_project_control "$window" "$prefix-reopened-from-landing.png" '160x40+604+442' 'Add project' 7 || return 1
  click_project_control "$window" "$prefix-sources-for-enter.png" "$sources" 'Git URL' 11 || return 1
  click_project_control "$window" "$prefix-empty-for-enter.png" "$input" 'Enter Git clone URL' 7 || return 1
  xdotool type --clearmodifiers "$query" || return 1
  await_git_url_key_frame "$window" "$prefix-before-enter.png" typed "$query" || return 1
  # Exactly one Return, only in the verified URL-entry state. Review
  # receives query editing and Escape, never a second confirmation.
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  await_git_url_key_frame "$window" "$prefix-destination.png" destination || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+a || return 1
  xdotool type --clearmodifiers '~/FixtureFolder/Review Alpi' || return 1
  local rows='445x155+362+217' frame="$prefix-destination-typeahead.png" tick
  # The matching row is already visible during "Alp", before the last
  # key reaches the editor. Check exact input and both decoys in one frame.
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if git_clone_typeahead_frame "$frame" "$input" "$rows"; then
      break
    fi
    sleep 0.4
  done
  if (( tick == 15 )); then
    echo 'Git URL review did not settle on the full Review Alpi query and unique directory' >&2
    return 1
  fi
  # Tab is navigation only. The first Tab enters the sole row. Up selects
  # the only child in that new parent, and the next Tab enters it too.
  xdotool windowfocus "$window" key --clearmodifiers Tab || return 1
  await_project_phrase "$window" "$prefix-destination-tab.png" "$rows" 'Review Deep' 11 >/dev/null || return 1
  xdotool windowfocus "$window" key --clearmodifiers Up Tab || return 1
  await_project_phrase "$window" "$prefix-destination-highlighted-tab.png" "$rows" 'Arrow Proof' 11 >/dev/null || return 1
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  await_git_url_key_frame "$window" "$prefix-destination-closed.png" closed
}

verify_butler_git_url_keys() (
  local name='butler-git-url-keys' rc
  local runtime="$tmp/$name" notes="$out/$name-capture-notes.txt" marker="$out/$name-unverified"
  touch "$marker" || return 1
  printf '%s\n' \
    'Optional Butler-only raw X11 Git URL keyboard fixture; separate from the click comparison.' \
    'A focused Backspace deletes one character; Backspace on empty returns to Sources; Escape closes to the landing.' \
    'One Return is sent only in the verified URL entry. Review gets typeahead, Tab navigation and Escape, never confirmation.' \
    'A non-root, nonwritable fixture HOME and browse folder block clone staging before the transport can run.' \
    >"$notes" || return 1
  local browse="$runtime/home/FixtureFolder" deeper="$runtime/home/FixtureFolder/Review Alpine"
  mkdir -p -m 700 "$browse/Review Alpha" "$deeper/Review Deep/Arrow Proof" "$runtime/state/butler" || return 1
  touch "$runtime/home/FixtureFolder/Review Alpine File" || return 1
  printf '%s\n' 'butler-onboarding-complete-v1' >"$runtime/state/butler/onboarding" || return 1
  # clone_runner deliberately clears ambient Git settings. Keep the actual
  # destination parent read-only instead: clone_stage must create its
  # private staging directory there before it can invoke the transport.
  chmod 500 "$runtime/home" "$browse" "$deeper" "$deeper/Review Deep" || return 1
  trap 'chmod 700 "$runtime/home" "$browse" "$deeper" "$deeper/Review Deep"' EXIT
  if (( EUID == 0 )) || [[ -w "$runtime/home" || -w "$browse" || -w "$deeper" || -w "$deeper/Review Deep" ]]; then
    echo 'Keyboard fixture not launched: could not enforce a nonwritable HOME.' | tee -a "$notes" >&2
    return 1
  fi
  set +e
  HOME="$runtime/home" GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 capture_one "$name" "$butler"
  rc=$?
  set -e
  if (( rc != 0 )) || [[ -w "$runtime/home" || -e "$runtime/home/CaseRepo" || -L "$runtime/home/CaseRepo" ||
       -w "$browse" || -w "$deeper" || -w "$deeper/Review Deep" ||
       -e "$browse/Review Alpi" || -e "$deeper/CaseRepo" || -e "$deeper/Review Deep/CaseRepo" ||
       -e "$runtime/state/butler/local-projects" ]] ||
       compgen -G "$runtime/home/.butler-clone-*" >/dev/null ||
       compgen -G "$runtime/home/FixtureFolder/.butler-clone-*" >/dev/null; then
    echo 'Butler Git URL keyboard fixture incomplete; raw frames are diagnostic only.' | tee -a "$notes" >&2
    return 1
  fi
  rm -f -- "$marker" || return 1
  echo 'Butler Git URL keyboard fixture verified (local review only).' | tee -a "$notes"
)

await_thread_draft() {
  local window=$1 file=$2 title=$3 tick
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$file" || return 1
    # Assert the selected workspace and actual blank draft content. The
    # responsive breadcrumb gets its own geometry regression.
    if settings_phrase "$file" '380x33+485+290' "$title" 7 >/dev/null &&
       settings_phrase "$file" '480x58+393+246' 'What should we work on' 7 >/dev/null &&
       settings_phrase "$file" '600x64+295+333' \
         'Enable a provider in Settings to send a message' 7 >/dev/null; then
      return 0
    fi
    sleep 0.4
  done
  printf 'Could not verify the %s fresh draft and provider gate in %s\n' "$title" "$file" >&2
  return 1
}

thread_chooser_registry() {
  local runtime=$1 first=$2 second=$3 title
  for title in "$first" "$second"; do
    printf '%s/fixtures/draft-%s-fixture\ntitle\t"Project %s"\n' "$runtime" "${title,,}" "$title"
  done
}

thread_chooser_snapshot() (
  cd -- "$1/fixtures" || return 1
  # Directories must not get new children or metadata changes. Ctime/mtime
  # and the sentinel hashes catch writes without treating ordinary reads as writes.
  find . -printf '%P\t%y\t%m\t%s\t%T@\t%C@\n' | LC_ALL=C sort
  sha256sum -- draft-alpha-fixture/fixture.txt draft-beta-fixture/fixture.txt
)

capture_native_thread_chooser() {
  local window=$1 runtime tick coords x y frame
  runtime=$(realpath -e -- "$2") || return 1
  local profile="$runtime/state/butler" prefix="$out/butler-thread-chooser"
  local input_crop='395x40+389+84' rows_crop='500x102+383+154'
  local placeholder='New thread in' alpha='Project Alpha' beta='Project Beta'
  # New thread is the rightmost glyph-only control in the 255px sidebar.
  # empty_workspace.rs uses a 12px right spacer, a 28px button and a
  # 48px Search row below the 40px title. The previous real project-open
  # frame shows the same gutter. Gate this source-derived click on Search
  # in the active project draft, and require the chooser after clicking.
  settings_phrase "$prefix-startup.png" '164x40+15+44' 'Search' 7 >/dev/null || {
    echo 'Could not confirm the active sidebar Search row before the New thread glyph click' >&2
    return 1
  }
  xdotool windowfocus "$window" mousemove --window "$window" 229 64 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  frame="$prefix-choices.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    coords=$(settings_phrase "$frame" "$input_crop" "$placeholder" 7) || coords=
    if [[ -n "$coords" ]] &&
       settings_phrase "$frame" '160x27+363+129' 'Projects' 7 >/dev/null &&
       settings_phrase "$frame" "$rows_crop" "$alpha" 11 >/dev/null &&
       settings_phrase "$frame" "$rows_crop" "$beta" 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  if (( tick == 15 )); then
    echo 'Could not verify the New thread in… chooser and both fixtures' >&2
    return 1
  fi

  read -r x y <<<"$coords"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool type --clearmodifiers 'ALPHA' || return 1
  xdotool mousemove 1390 890 || return 1
  frame="$prefix-filtered.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    coords=$(settings_phrase "$frame" "$rows_crop" "$alpha" 11) || coords=
    if [[ -n "$coords" ]] && project_literal "$frame" "$input_crop" 'ALPHA' 7 &&
       ! settings_phrase "$frame" "$rows_crop" "$beta" 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  if (( tick == 15 )); then
    echo 'Could not verify the case-insensitive ALPHA filter and exact visible row' >&2
    return 1
  fi
  [[ "$(cat -- "$profile/local-projects")" == "$(thread_chooser_registry "$runtime" Beta Alpha)" ]] || {
    echo 'The saved project order or titles unexpectedly changed before selecting a result' >&2
    return 1
  }

  # The only click after filtering is the verified project’s OCR hitbox.
  read -r x y <<<"$coords"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  await_thread_draft "$window" "$prefix-selected.png" "$alpha" || return 1
  local keys_marker="$out/butler-thread-chooser-shortcut-unverified"
  touch "$keys_marker" || return 1
  if capture_native_thread_chooser_shortcut "$window" "$prefix" "$input_crop" "$rows_crop" "$alpha" "$beta"; then
    rm -f -- "$keys_marker" || return 1
  else
    # This optional probe cannot leave its own modal in front of the
    # separately marked root-palette fixture.
    xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  fi
  local palette_marker="$out/butler-root-palette-unverified"
  touch "$palette_marker" || return 1
  if await_thread_draft "$window" "$prefix-before-root-palette.png" "$alpha" &&
     capture_native_root_palette "$window" "$out/butler-root-palette" "$alpha"; then
    rm -f -- "$palette_marker" || return 1
  else
    # Never leave an unsuccessful optional dialog in front of later checks.
    xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  fi
  [[ "$(cat -- "$profile/local-projects")" == "$(thread_chooser_registry "$runtime" Alpha Beta)" ]] &&
    [[ ! -e "$profile/threads" && ! -e "$profile/scratch" ]] || {
      echo 'Draft rendered, but saved projects (order/titles) or no-send state did not match' >&2
      return 1
    }
}

capture_native_thread_chooser_shortcut() {
  local window=$1 prefix=$2 input_crop=$3 rows_crop=$4 alpha=$5 beta=$6 frame tick
  # The shell shortcut is window-wide. Type immediately into the awakened
  # chooser; do not click an input or press Enter. Escape must not switch.
  xdotool windowfocus "$window" key --clearmodifiers ctrl+n || return 1
  await_project_phrase "$window" "$prefix-shortcut.png" "$input_crop" "New thread in" 7 >/dev/null || return 1
  await_project_phrase "$window" "$prefix-shortcut.png" "$rows_crop" "$alpha" 11 >/dev/null || return 1
  settings_phrase "$prefix-shortcut.png" "$rows_crop" "$beta" 11 >/dev/null || return 1
  xdotool type --clearmodifiers BETA || return 1
  frame="$prefix-shortcut-filtered.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if project_literal "$frame" "$input_crop" BETA 7 &&
       settings_phrase "$frame" "$rows_crop" "$beta" 11 >/dev/null &&
       ! settings_phrase "$frame" "$rows_crop" "$alpha" 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  if (( tick == 15 )); then
    echo 'New thread shortcut did not settle on the exact BETA query and sole Beta result' >&2
    return 1
  fi
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  await_thread_draft "$window" "$prefix-shortcut-cancelled.png" "$alpha" || return 1
}

capture_native_root_palette() {
  local window=$1 prefix=$2 current=$3 input_crop='404x40+386+83' row_crop='498x130+376+134'
  # Opens with the same nonempty profile as the project chooser. Typing
  # goes straight to the palette, and opening Sources must not alter files.
  xdotool windowfocus "$window" key --clearmodifiers ctrl+k || return 1
  await_project_phrase "$window" "$prefix-open.png" "$input_crop" 'Search commands projects and threads' 7 >/dev/null || return 1
  settings_phrase "$prefix-open.png" '500x285+380+133' 'New project' 11 >/dev/null || return 1
  xdotool type --clearmodifiers 'clone remote' || return 1
  await_root_clone_action "$window" "$prefix-filtered.png" "$input_crop" "$row_crop" || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  await_project_phrase "$window" "$prefix-sources.png" "$row_crop" 'Local folder' 11 >/dev/null || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 376 106 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  await_root_clone_action "$window" "$prefix-back.png" "$input_crop" "$row_crop" || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+k || return 1
  await_thread_draft "$window" "$prefix-closed.png" "$current" || return 1
}

await_root_clone_action() {
  local window=$1 frame=$2 input=$3 rows=$4 tick
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if palette_text "$frame" "$input" 'clone remote' &&
       settings_phrase "$frame" "$rows" 'Add project' 11 >/dev/null &&
       ! settings_phrase "$frame" "$rows" 'New project' 11 >/dev/null; then
      return 0
    fi
    sleep 0.4
  done
  echo "Root palette did not settle on the exact clone remote query and Add project action" >&2
  return 1
}

verify_native_thread_chooser() {
  local name='butler-thread-chooser' runtime profile before after rc
  local notes="$out/butler-thread-chooser-notes.txt" marker="$out/butler-thread-chooser-unverified"
  runtime=$(realpath -m "$tmp/$name") || return 1
  profile="$runtime/state/butler"
  touch "$marker"
  printf '%s\n' \
    'Native X11 New thread chooser, with two untouched local fixtures seeded in a fresh profile.' \
    'Starts on Project Beta; both named rows must render; ALPHA must filter to Project Alpha without switching until clicked.' \
    'The selected project must open an unsent draft with its provider gate, become most recent, and preserve both display titles.' \
    'Ctrl+N must reopen the chooser, focus typing a different filter, and Escape must preserve the selected project.' \
    'Ctrl+K must open the root palette, filter by an action alias, navigate to Sources and return with the same query.' \
    'No provider, message or remote project action is used. If the unverified marker exists, all frames are diagnostic only.' \
    >"$notes"
  mkdir -p -m 700 "$profile" "$runtime/fixtures"/{draft-alpha-fixture,draft-beta-fixture}
  printf '%s\n' 'butler-onboarding-complete-v1' >"$profile/onboarding"
  thread_chooser_registry "$runtime" Beta Alpha >"$profile/local-projects"
  printf '%s\n' 'Alpha read-only fixture' >"$runtime/fixtures/draft-alpha-fixture/fixture.txt"
  printf '%s\n' 'Beta read-only fixture' >"$runtime/fixtures/draft-beta-fixture/fixture.txt"
  before=$(thread_chooser_snapshot "$runtime") || return 1
  set +e
  CAPTURE_PROFILE="$name" capture_one "$name" "$butler"
  rc=$?
  set -e
  after=$(thread_chooser_snapshot "$runtime") || return 1
  if [[ "$before" != "$after" ]]; then
    echo 'The chooser changed a fixture tree; native verification failed' | tee -a "$notes" >&2
    return 1
  fi
  if (( rc != 0 )); then
    echo 'Requested native thread chooser smoke failed; see the unverified marker' | tee -a "$notes" >&2
    return 1
  fi
  rm -f -- "$marker"
  echo 'Verified native chooser choices, filter, fresh draft, saved project order/titles, and unchanged fixture trees' | tee -a "$notes"
}

thread_find_row_crop() {
  if [[ "$1" == butler ]]; then
    # Verified on the real 5c2504d fixture frame. The generic tall
    # sidebar crop misses this one thin row when no other history exists.
    # Keep room for the taller project caption introduced at 93eaf3a.
    printf '%s\n' '220x82+8+148'
  else
    printf '%s\n' '246x650+6+75'
  fi
}

thread_find_transcript() {
  local app=$1 file=$2 phase=${3:-before-find} user_crop assistant_crop channel=gray
  # Single-line role regions measured on the original 45411570052 native
  # fixture frames. Never accept the repeated user title in the breadcrumb
  # or sidebar, or a phrase found in the other role's position.
  case "$app" in
    t3) user_crop='220x41+753+64'; assistant_crop='338x44+296+147' ;;
    butler) user_crop='220x42+753+60'; assistant_crop='338x42+296+109' ;;
    *) return 1 ;;
  esac
  # T3's active orange highlight shares the glyphs' contrast in luminance.
  # Use the red plane for these two ROIs only: the highlight stays bright
  # and the dark letterforms remain intact on the genuine native frame.
  if [[ "$app" == t3 && "$phase" == find ]]; then channel=red; fi
  if ! settings_phrase "$file" "$user_crop" 'Does the release open' 7 "$channel" >/dev/null; then
    # The earlier Butler layout placed the user bubble farther right.
    # Accept that exact region only before Find opens; it overlaps Find.
    [[ "$app" == butler && "$phase" == before-find ]] &&
      settings_phrase "$file" '205x42+1044+60' 'Does the release open' 7 >/dev/null || return 1
  fi
  settings_phrase "$file" "$assistant_crop" 'The release opens and shows this thread' 7 "$channel" >/dev/null
}

await_thread_find_count() {
  local app=$1 window=$2 file=$3 query=$4 count=$5 anchor_y=$6 tick coords unused y
  local input="135x29+995+$((anchor_y - 14))"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$file" || return 1
    coords=$(settings_phrase "$file" "$input" "$query" 7) || coords=
    if [[ -n "$coords" ]]; then
      read -r unused y <<<"$coords"
      if (( y >= anchor_y-5 && y <= anchor_y+5 )) &&
         palette_text "$file" "$input" "$query" &&
         thread_find_count_label "$file" "$count" "$y" &&
         thread_find_transcript "$app" "$file" find; then
        return 0
      fi
    fi
    sleep 0.4
  done
  printf 'Could not verify Find input %s, count %s, and both transcript messages in %s\n' "$query" "$count" "$file" >&2
  return 1
}

thread_find_count_label() {
  local file=$1 count=$2 center_y=$3 top
  top=$((center_y - 12))
  # The input and count share a baseline. Isolate the label before the
  # glyph-only arrow buttons; recognize the slash and both digits literally.
  project_literal "$file" "49x25+1138+$top" "$count" 7 ||
    settings_ocr "$file" "87x25+1112+$top" 11 |
      awk -F '\t' -v want="$count" '$1 == 5 && $11 >= 20 && $12 == want {found=1} END {exit !found}'
}

capture_native_thread_find() {
  local window=$1 app=$2 title=$3 ready=$4 coords x y anchor_y input title_crop deadline
  local prefix="$out/$app-thread-find" bar='278x92+988+37'
  if [[ "$app" == butler ]]; then
    title_crop=$(thread_find_row_crop "$app") || return 1
    click_project_control "$window" "$prefix-thread-row.png" "$title_crop" "$title" 11 || return 1
  fi
  deadline=$((SECONDS + 60))
  while (( SECONDS < deadline )); do
    "${capture[@]}" -window "$window" "$prefix-transcript.png" || return 1
    if thread_find_transcript "$app" "$prefix-transcript.png"; then break; fi
    sleep 0.5
  done
  if ! thread_find_transcript "$app" "$prefix-transcript.png"; then
    echo "$app: could not verify both saved messages in the opened transcript" >&2
    if [[ "$app" == t3 && -n "$ready" ]]; then
      # For diagnosis only, request same-size Chromium pixels from the exact
      # BrowserWindow. This frame can't pass or replace native OCR.
      touch "$ready.diagnostic" || return 1
      deadline=$((SECONDS + 8))
      while [[ ! -f "$ready.diagnosed" ]] && (( SECONDS < deadline )); do sleep 0.25; done
    fi
    return 1
  fi

  # Incular button clicks don't take keyboard focus. Normal Tab moves focus
  # inside the selected workspace so Butler's scoped Find shortcut can run.
  if [[ "$app" == butler ]]; then xdotool windowfocus "$window" key Tab || return 1; fi
  xdotool windowfocus "$window" key ctrl+f || return 1
  coords=$(await_project_phrase "$window" "$prefix-open.png" "$bar" 'Find in thread' 11) || return 1
  # Only type after the Find placeholder is OCR-verified in the pane's
  # top-right bar. Never press Return or click a send/provider control.
  read -r x y <<<"$coords"
  anchor_y=$y
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool type --clearmodifiers 'release' || return 1
  xdotool mousemove 1390 890 || return 1
  await_thread_find_count "$app" "$window" "$prefix-match.png" 'release' '1/2' "$anchor_y" || return 1

  # Both pinned bars end 12 px from the pane edge, with 1 px border,
  # 4 px right padding and three 24 px buttons separated by 2 px.
  # Only after OCR established Find and 1/2, click the middle (Next) slot,
  # centered at x=1225 in the 1280 px client. The count must actually advance.
  local next_x=$((width - 12 - 1 - 4 - 12 - 26))
  if xdotool windowfocus "$window" mousemove --window "$window" "$next_x" "$anchor_y" click 1 &&
     xdotool mousemove 1390 890 &&
     await_thread_find_count "$app" "$window" "$prefix-next.png" 'release' '2/2' "$anchor_y"; then
    rm -f -- "$prefix-next-unverified" || return 1
  else
    echo "$app: optional Find Next diagnostic not verified" >&2
  fi

  # Read the live input again, not the earlier 1/2 frame. A failed Next
  # count does not prevent verifying no-match when the input is still there.
  input="135x29+995+$((anchor_y - 14))"
  coords=$(await_project_phrase "$window" "$prefix-before-no-match.png" "$input" 'release' 7) || return 1
  project_literal "$prefix-before-no-match.png" "$input" 'release' 7 || return 1
  read -r x y <<<"$coords"
  (( y >= anchor_y-5 && y <= anchor_y+5 )) || return 1
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 key ctrl+a || return 1
  xdotool type --clearmodifiers 'absent' || return 1
  xdotool mousemove 1390 890 || return 1
  await_thread_find_count "$app" "$window" "$prefix-no-match.png" 'absent' '0/0' "$anchor_y"
}

seed_butler_thread_find() {
  local runtime=$1 profile=$1/state/butler project=${2:-$1/project}
  local reply=${3:-The release opens and shows this thread.}
  local thread='a0142a87-8050-43fc-9d39-038947dff1aa'
  mkdir -p -m 700 "$profile/threads" "$project" || return 1
  printf '%s\n' 'butler-onboarding-complete-v1' >"$profile/onboarding" || return 1
  printf '%s\ntitle\t"Launch Check"\n' "$project" >"$profile/local-projects" || return 1
  python3 - "$profile/threads/$thread.json" "$thread" "$project" "$reply" <<'PY'
import json
import pathlib
import sys

output, thread, project, reply = sys.argv[1:]
pathlib.Path(output).write_text(json.dumps([2, {
    "id": thread,
    "workspace": {"Local": project},
    "prompt": "Does the release open?",
    "reply": reply,
    "follow_ups": [],
}]), encoding="utf-8")
PY
}

capture_native_root_recent() {
  local window=$1 prefix="$out/butler-root-recent" frame tick
  local input='405x39+386+84' results='520x125+365+131'
  xdotool windowfocus "$window" key --clearmodifiers ctrl+k || return 1
  await_project_phrase "$window" "$prefix-open.png" "$input" 'Search commands projects and threads' 7 >/dev/null || return 1
  xdotool type --clearmodifiers 'release open' || return 1
  frame="$prefix-filtered.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if palette_text "$frame" "$input" 'release open' &&
       settings_phrase "$frame" "$results" 'Threads' 11 >/dev/null &&
       ! settings_phrase "$frame" "$results" 'Recent Threads' 11 >/dev/null &&
       settings_phrase "$frame" "$results" 'Does the release open' 11 >/dev/null &&
       settings_phrase "$frame" "$results" 'Launch Check' 11 >/dev/null &&
       ! settings_phrase "$frame" "$results" 'Add project' 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  frame="$prefix-selected.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if thread_find_transcript butler "$frame" &&
       settings_phrase "$frame" '188x38+266+2' 'Launch Check' 11 >/dev/null; then
      return 0
    fi
    sleep 0.4
  done
  return 1
}

capture_native_root_message() {
  local window=$1 name=$2 frame tick
  local prefix="$out/$name" marker="$out/$name-unverified" query='opens and shows'
  local input='405x39+386+84' results='520x125+365+131'
  touch "$marker" || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+k || return 1
  await_project_phrase "$window" "$prefix-open.png" "$input" 'Search commands projects and threads' 7 >/dev/null || return 1
  xdotool type --clearmodifiers "$query" || return 1
  frame="$prefix-filtered.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if palette_text "$frame" "$input" "$query" &&
       settings_phrase "$frame" "$results" 'Threads' 11 >/dev/null &&
       settings_phrase "$frame" "$results" 'Does the release open' 11 >/dev/null &&
       settings_phrase "$frame" "$results" "$query" 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  await_thread_find_count butler "$window" "$prefix-selected.png" "$query" '1/1' 70 || return 1
  rm -f -- "$marker"
}

verify_native_root_recent() {
  local name='butler-root-recent' runtime profile other before after first rc
  local marker="$out/$name-unverified" notes="$out/$name-notes.txt"
  runtime=$(realpath -m "$tmp/$name") || return 1
  profile="$runtime/state/butler"
  other="$runtime/other"
  touch "$marker" || return 1
  printf '%s
' 'Native Ctrl+K switches from the registered Other Project to a saved thread in Launch Check.'     'Find the single Recent Threads result by its title, press Enter, verify both original messages.'     'Registry may change active order; fixture roots and persisted transcript must remain untouched.' >"$notes"
  seed_butler_thread_find "$runtime" || return 1
  mkdir -p -m 700 "$other" || return 1
  printf '%s
title	"Other Project"
%s
title	"Launch Check"
' "$other" "$runtime/project"     >"$profile/local-projects" || return 1
  printf '%s
' 'other fixture must stay untouched' >"$other/fixture.txt" || return 1
  before=$(native_recent_snapshot "$runtime") || return 1
  set +e
  GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 CAPTURE_PROFILE="$name" capture_one "$name" "$butler"
  rc=$?
  set -e
  after=$(native_recent_snapshot "$runtime") || return 1
  read -r first <"$profile/local-projects" || return 1
  if (( rc != 0 )) || [[ "$after" != "$before" || "$first" != "$runtime/project" || -e "$profile/scratch" ]]; then
    echo 'Native recent thread switch did not verify' >&2
    return 1
  fi
  rm -f -- "$marker" || return 1
  echo 'Verified native search and cross-project thread routing with unchanged transcript and fixture files.' | tee -a "$notes"
}

capture_native_root_depth() {
  local window=$1 prefix="$out/butler-root-depth" frame tick
  local input='405x39+386+84' rows='520x125+365+131' query='ivory compass'
  xdotool windowfocus "$window" key --clearmodifiers ctrl+k || return 1
  await_project_phrase "$window" "$prefix-control-open.png" "$input" 'Search commands projects and threads' 7 >/dev/null || return 1
  xdotool type --clearmodifiers "$query" || return 1
  frame="$prefix-control-result.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if palette_text "$frame" "$input" "$query" &&
       settings_phrase "$frame" "$rows" 'Saved thread 50' 11 >/dev/null &&
       settings_phrase "$frame" "$rows" "$query" 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  # Do not open the control; candidate recency ranks stay unchanged.
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  await_thread_draft "$window" "$prefix-before-older-search.png" 'Other Project' || return 1
  capture_native_root_message "$window" butler-root-depth-message
}

short_fixture_file_contents_visible() {
  local frame=$1 path body crop
  path=$(
    "${transform[@]}" "$frame" -crop '275x34+742+36' +repage -resize 400% -colorspace gray png:- |
      tesseract stdin stdout --psm 7 2>/dev/null
  ) || return 1
  [[ "$path" == *'Launch Check'* && "$path" == *'src'* && "$path" == *'project-note.txt'* ]] || return 1
  # Keep the exact ordered text and gutter markers. A second measured
  # crop includes the top of Butler's first glyphs and excludes the empty
  # final row, whose line number distracted OCR in the wider crop.
  for crop in '282x68+742+83' '276x59+746+80'; do
    body=$(
      "${transform[@]}" "$frame" -crop "$crop" +repage -resize 400% -colorspace gray png:- |
        tesseract stdin stdout --psm 6 2>/dev/null |
        tr '\n' ' ' | awk '{$1=$1; print}'
    ) || continue
    if [[ "${body,,}" == '1 pocket compass from the saved file 2 second fixture line'* ]]; then return 0; fi
  done
  return 1
}

capture_reference_file_preview() {
  local window=$1 prefix=${2:-"$out/t3-file-preview"} frame tick
  local input='488x40+386+84' results='516x148+369+133'
  xdotool windowfocus "$window" key --clearmodifiers ctrl+p || return 1
  await_project_phrase "$window" "$prefix-picker.png" "$input" 'Search files' 7 >/dev/null || return 1
  xdotool type --clearmodifiers 'project-note' || return 1
  frame="$prefix-filtered.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if palette_text "$frame" "$input" 'project-note' &&
       settings_phrase "$frame" "$results" 'project-note.txt' 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  frame="$prefix-opened.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if short_fixture_file_contents_visible "$frame"; then return 0; fi
    sleep 0.4
  done
  return 1
}

# This pair uses a fixed 1280px viewport and the same Launch Check
# project, so the measured label-only fallback avoids the adjacent
# Incular chevrons confusing OCR into merging them with the word "src".
breadcrumb_fixture_src_coords() {
  local file=$1
  settings_phrase "$file" '260x29+750+39' src 11 ||
    settings_phrase "$file" '23x20+856+41' src 7
}

capture_native_file_breadcrumb() {
  local window=$1 app=$2 root=$3 prefix="$out/$2-file-breadcrumb" coords x y tick
  local source="$root/src/examples/deep-token.txt" menu_x menu_y menu_crop before
  [[ "$app" == t3 && "$root" == /tmp/t3-launch-check-workspace ||
      "$app" == butler && "$root" == "$tmp/butler-file-preview/project" ]] || return 1
  touch "$prefix-unverified" || return 1
  before=$(sha256sum "$source") || return 1
  local live="$prefix-start.png"
  # The basic Butler preview control intentionally closes its pane before
  # returning. Exercise this route only from a freshly verified live pane.
  if [[ "$app" == butler ]]; then
    capture_media_file "$window" project-note.txt project-note "$prefix-reopen" || return 1
  fi
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$live" || return 1
    if short_fixture_file_contents_visible "$live" &&
       coords=$(breadcrumb_fixture_src_coords "$live"); then break; fi
    sleep 0.25
  done
  (( tick < 12 )) || return 1
  read -r x y <<<"$coords"
  (( x >= 788 && x <= 975 && y >= 44 && y <= 71 )) || return 1
  # The reference's 16px arrow sits immediately after the 12px "src" label.
  menu_x=$((x + 20))
  menu_y=$((y + 11))
  menu_crop="136x125+$((menu_x + 5))+$menu_y"
  xdotool mousemove --window "$window" "$menu_x" "$y" click 1 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-folder.png" || return 1
    if coords=$(settings_phrase "$prefix-folder.png" "$menu_crop" examples 11); then break; fi
    sleep 0.25
  done
  (( tick < 10 )) || { xdotool key Escape; return 1; }
  if [[ "$app" == t3 ]]; then request_reference_file_style breadcrumbMenu; fi
  read -r x y <<<"$coords"
  xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-nested.png" || return 1
    if settings_phrase "$prefix-nested.png" "$menu_crop" 'Back to src' 11 >/dev/null &&
       coords=$(settings_phrase "$prefix-nested.png" "$menu_crop" deep-token.txt 11); then break; fi
    sleep 0.25
  done
  (( tick < 10 )) || { xdotool key Escape; return 1; }
  read -r x y <<<"$coords"
  xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-file.png" || return 1
    if settings_phrase "$prefix-file.png" '275x130+747+76' 'Unchanged nested tree' 11 >/dev/null; then break; fi
    sleep 0.25
  done
  (( tick < 10 )) && [[ "$(sha256sum "$source")" == "$before" ]] || return 1
  printf '%s
' 'Breadcrumb arrow opened src; examples navigated within the menu and opened the exact nested fixture read-only.' >"$prefix-notes.txt" || return 1
  rm -f -- "$prefix-unverified"
}

capture_native_file_breadcrumb_label() {
  local window=$1 app=$2 prefix="$out/$2-file-breadcrumb-label" coords x y tick
  local crumbs='332x27+750+40' marker="$out/$2-file-breadcrumb-label-unverified"
  touch "$marker" || return 1
  coords=$(settings_phrase "$out/$app-file-breadcrumb-file.png" "$crumbs" src 11 ||
    breadcrumb_fixture_src_coords "$out/$app-file-breadcrumb-file.png") || return 1
  read -r x y <<<"$coords"
  (( x >= 780 && x <= 1010 && y >= 43 && y <= 66 )) || return 1
  xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
  for ((tick=0; tick<14; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-folder.png" || return 1
    # The full-width explorer puts its filter at the left of the pane,
    # and the original file remains in the separate tabs row above.
    if settings_phrase "$prefix-folder.png" '158x25+782+87' 'Search files' 7 >/dev/null &&
       settings_phrase "$prefix-folder.png" '286x35+745+0' deep-token.txt 11 >/dev/null &&
       coords=$(settings_phrase "$prefix-folder.png" "$crumbs" deep-token.txt 11); then break; fi
    sleep 0.30
  done
  (( tick < 14 )) || return 1
  read -r x y <<<"$coords"
  xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
  for ((tick=0; tick<14; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-returned.png" || return 1
    if settings_phrase "$prefix-returned.png" '275x130+747+76' 'Unchanged nested tree' 11 >/dev/null; then break; fi
    sleep 0.30
  done
  (( tick < 14 )) || return 1
  printf '%s
' 'Clicked the src label, opened the full-width folder surface, kept the original file tab, and used its descendant breadcrumb to return.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

# The 320px popup wraps; unlike settings labels, this proof may continue
# on the adjacent line, but only at the same left edge and line spacing.
breadcrumb_tooltip_text() {
  local file=$1 expected=$2
  # The current-path bubble sits farther right. Isolate it from the
  # editor row that leaked into this OCR line in the archived Butler frame.
  if [[ "$expected" == */* ]]; then
    # The centered-toolbar frame moves the bubble 3px. Both measured
    # crops keep the same exact text requirement across those positions.
    local crop
    for crop in '330x58+952+61' '330x61+950+63'; do
      if breadcrumb_tooltip_crop "$file" "$expected" "$crop"; then return 0; fi
    done
  fi
  breadcrumb_tooltip_crop "$file" "$expected" '520x60+744+65'
}

breadcrumb_tooltip_crop() {
  local file=$1 expected=$2 crop=$3
  settings_ocr "$file" "$crop" 6 |
    awk -F '\t' -v phrase="$expected" '
      BEGIN { n = split(tolower(phrase), want, " ") }
      $1 == 5 && $11 >= 20 && $12 != "" {
        word = tolower($12)
        gsub(/^[[:punct:]]+|[[:punct:]]+$/, "", word)
        if (word == "") next
        if (matched) {
          # A separate gutter numeral to the left is not popup text.
          if ($7 < left - 8) next
          dy = $8 - line_top
          if (dy >= 25 && dy <= 62 && $7 <= left + 12) {
            line_top = $8
          } else if (dy < -17 || dy > 17 || $7 + $9 > left + 915) {
            matched = 0
          }
          if (matched && word == want[matched+1]) {
            if (++matched == n) found = 1
            next
          }
          matched = 0
        }
        if (word == want[1]) {
          matched = 1
          left = $7
          line_top = $8
          if (n == 1) found = 1
        }
      }
      END { exit !found }
    '
}

breadcrumb_tooltip_anchor() {
  local file=$1 item=$2
  case "$item" in
    ancestor) settings_phrase "$file" '400x30+746+39' 'Wide ancestor' 11 ;;
    current) settings_phrase "$file" '155x26+1031+40' 'Shared breadcrumb' 11 ;;
    *) return 1 ;;
  esac
}

capture_native_breadcrumb_tooltips() {
  local window=$1 app=$2 root=$3 prefix="$out/$2-file-breadcrumb-tooltips"
  local folder='Wide ancestor breadcrumb path with distinct folder suffix'
  local alpha='Shared breadcrumb name with correct sibling Alpha.txt'
  local bravo='Shared breadcrumb name with correct sibling Bravo.txt'
  local marker="$out/$2-file-breadcrumb-tooltips-unverified" before after tick x y coords
  touch "$marker" || return 1
  before=$(cd -- "$root" && sha256sum -- "$folder/$alpha" "$folder/$bravo") || return 1
  capture_media_file "$window" "$alpha" 'sibling Alpha' "$prefix" || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-rest.png" || return 1
    if settings_phrase "$prefix-rest.png" '275x130+747+76' 'First tooltip fixture' 11 >/dev/null &&
       breadcrumb_tooltip_anchor "$prefix-rest.png" ancestor >/dev/null &&
       breadcrumb_tooltip_anchor "$prefix-rest.png" current >/dev/null; then break; fi
    sleep 0.25
  done
  (( tick < 12 )) || return 1
  local item expected
  for item in ancestor current; do
    if [[ "$item" == ancestor ]]; then expected="$folder"
    else expected="$folder/$alpha"; fi
    # The suffix must be absent at rest. Finding it only after hovering
    # identifies the popup, rather than a filename visible in another tab.
    if breadcrumb_tooltip_text "$prefix-rest.png" "$expected" >/dev/null; then return 1; fi
    coords=$(breadcrumb_tooltip_anchor "$prefix-rest.png" "$item") || return 1
    read -r x y <<<"$coords"
    (( x >= 747 && x <= 1146 && y >= 41 && y <= 68 )) || return 1
    xdotool mousemove --window "$window" "$x" "$y" || return 1
    sleep 0.65
    for ((tick=0; tick<8; tick++)); do
      "${capture[@]}" -window "$window" "$prefix-$item.png" || return 1
      if breadcrumb_tooltip_text "$prefix-$item.png" "$expected" >/dev/null; then break; fi
      sleep 0.20
    done
    xdotool mousemove 1390 890 || return 1
    (( tick < 8 )) || return 1
    sleep 0.2
  done
  after=$(cd -- "$root" && sha256sum -- "$folder/$alpha" "$folder/$bravo") || return 1
  [[ "$after" == "$before" ]] || return 1
  printf '%s\n' "$before" >"$prefix-fixture.sha256" || return 1
  printf '%s
' 'Both truncated crumbs reveal their exact, wrapped, otherwise hidden path on hover; fixture bytes unchanged.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

seed_preview_workspace() {
  local root=$1 i
  # Both callers own a disposable root created by this capture runtime.
  [[ "$root" == "$tmp/butler-file-preview/project" || "$root" == "$tmp/butler-file-panel-toggle/project" ||
     "$root" == "$tmp/butler-empty-launcher/project" || "$root" == "$tmp/butler-terminal-panel/project" ||
     "$root" == "$tmp/butler-terminal-drawer/project" ||
     "$root" == /tmp/t3-launch-check-workspace ]] || return 1
  [[ ! -e "$root/src" && ! -L "$root/src" ]] || return 1
  mkdir -p -m 700 "$root/src/examples" || return 1
  local tooltip_folder="$root/Wide ancestor breadcrumb path with distinct folder suffix"
  mkdir -m 700 -- "$tooltip_folder" || return 1
  printf '%s
' 'First tooltip fixture.' >"$tooltip_folder/Shared breadcrumb name with correct sibling Alpha.txt" || return 1
  printf '%s
' 'Second tooltip fixture.' >"$tooltip_folder/Shared breadcrumb name with correct sibling Bravo.txt" || return 1
  printf '%s\n' 'Pocket compass from the saved file' 'Second fixture line' >"$root/src/project-note.txt" || return 1
  printf '%s\n' 'This is a decoy, not a match' >"$root/decoy.txt" || return 1
  printf '%s\n' 'Unchanged nested tree fixture' >"$root/src/examples/deep-token.txt" || return 1
  python3 - "$root/src" <<'PYTHON' || return 1
import pathlib
import sys
path = pathlib.Path(sys.argv[1])
prefix = b"Mercury starts here".ljust(127, b" ") + b"\n" + (b"A" * 127 + b"\n") * 8191
assert len(prefix) == 1048576
(path / "depth-control.txt").write_bytes(b"Amber control inside the short source file\n")
# Keep the marker short enough to recognize even before read-only wrap parity.
(path / "beyond-limit.txt").write_bytes(
    prefix + b"Obsidian needle beyond\n" + b"Ordinary trailing source line\n" * 63 + b"Neptune ends here\n"
)
PYTHON
  for ((i=1; i<=90; i++)); do
    if (( i == 64 )); then printf '%s\n' 'Hidden quartz marks the exact line.'
    else printf 'Ordinary search fixture line %d\n' "$i"; fi
  done >"$root/src/search-notes.txt"
  printf '%s' 'Original editing fixture' >"$root/src/editor-check.txt" || return 1
  printf '%s\r\n' '---' 'hidden: Topazine' '---' '# Plain heading' '' 'Soft' 'line joins.' \
    '' 'Second block.' >"$root/src/prose.md" || return 1
  # Separate editable test: these bytes are verified by its own before/check/
  # undo checks, not by the independent immutable navigation manifest.
  { printf '\357\273\277'; printf '%s\r\n' '---' 'note: café' '---' '' '- [ ] Painted task'; } \
    >"$root/src/taskcase.md" || return 1
  printf '%s\n' '1. Parent maple' '   1. Child cedar' '      1. Leaf birch' \
    '   2. [ ] Next task' '2. Peer maple' >"$root/src/nested-layout.md" || return 1
  printf '%s\n' '| Route | Count |' '| --- | ---: |' '| **Maple** | 12 |' \
    '| Cedar | 3 |' >"$root/src/table-layout.md" || return 1
  printf '%s\n' '| Name | Value |' '| --- | ---: |' '| Alpha | Beta |' \
    '| Gamma | Delta |' '> irrelevant' >"$root/src/table-selection.md" || return 1
  printf '%s\n' 'See [search-notes.txt](./search-notes.txt#L64).' \
    >"$root/src/link-guide.md" || return 1
  printf '%s\n' 'See `src/search-notes.txt:64`.' >"$root/src/token-route.md" || return 1
  printf '%s\n' 'Run `cargo test` with ``a`b``.' >"$root/src/inline-style.md" || return 1
  printf '%s\n' 'Before the alerts.' '' '> [!NOTE]' '> Quartz envelope.' '' '> [!WARNING]' \
    '> Amber transit.' >"$root/src/callout-tone.md" || return 1
  local fixtures
  fixtures="$(dirname -- "${BASH_SOURCE[0]}")/../assets/test-media"
  cp -- "$fixtures/fixture.jpg" "$root/preview-still.jpg" || return 1
  cp -- "$fixtures/fixture-native-motion.webp" "$root/preview-motion.webp" || return 1
  cp -- "$fixtures/fixture-motion.gif" "$root/preview-animation.gif" || return 1
  python3 - "$root/letterbox.png" <<'PYTHON'
import pathlib
import struct
import sys
import zlib
def block(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))
header = block(b"IHDR", struct.pack(">IIBBBBB", 160, 96, 8, 6, 0, 0, 0))
pixels = (bytes((0,)) + bytes((181, 29, 89, 255)) * 160) * 96
pathlib.Path(sys.argv[1]).write_bytes(bytes((137,80,78,71,13,10,26,10)) + header + block(b"IDAT",zlib.compress(pixels)) + block(b"IEND",b""))
PYTHON
}

preview_workspace_manifest() (
  local root=$1 editable=$2
  cd -- "$root" || return 1
  sha256sum -- decoy.txt letterbox.png preview-animation.gif preview-motion.webp preview-still.jpg \
    src/beyond-limit.txt src/depth-control.txt src/examples/deep-token.txt src/project-note.txt src/prose.md src/search-notes.txt || return 1
  if [[ "$editable" == include ]]; then sha256sum -- src/editor-check.txt || return 1; fi
)

# Independent paired Bash marker. Do not change the right-panel Space
# fixture, and do not use marker OCR to decide drawer gesture parity.
seed_terminal_drawer_bash() {
  local home=$1 manifest=$2 shell_hash rc_hash
  [[ -x /bin/bash ]] || return 1
  mkdir -p -m 700 "$home" || return 1
  [[ ! -e "$home/.bashrc" && ! -L "$home/.bashrc" ]] || return 1
  (umask 077; printf '%s\n' "PS1='Bash Fixture> '" >"$home/.bashrc") || return 1
  shell_hash=$(sha256sum -- /bin/bash) || return 1
  rc_hash=$(sha256sum -- "$home/.bashrc") || return 1
  printf 'shell=/bin/bash\nshell_sha256=%s\nbashrc_sha256=%s\n' \
    "${shell_hash%% *}" "${rc_hash%% *}" >"$manifest"
}

verify_reference_file_preview() (
  local name=${1:-t3-file-preview} fixture=${2:-"$out/t3-file-fixture.sha256"}
  local marker="$out/$name-unverified" runtime="$tmp/$name" known_root='/tmp/t3-launch-check-workspace'
  local source="${CAPTURE_THREAD_FIND_DB:-}" code before after
  [[ "$name" == t3-file-preview || "$name" == t3-file-panel-toggle ||
     "$name" == t3-empty-launcher || "$name" == t3-terminal-panel || "$name" == t3-terminal-drawer ]] || return 1
  touch "$marker" || return 1
  [[ -f "$source" && ! -e "$known_root" && ! -L "$known_root" ]] || return 1
  mkdir -p -m 700 "$runtime/t3-code/userdata" "$runtime/home" || return 1
  cp -- "$source" "$runtime/t3-code/userdata/statev2.sqlite" || return 1
  printf '%s  %s
' 'e65f15f89a847a264cf4366cd7bcdc31cef1d5fbfd07707ed497cc0f045357b5'     "$runtime/t3-code/userdata/statev2.sqlite" | sha256sum --check --status || return 1
  mkdir -m 700 -- "$known_root" || return 1
  trap 'rm -rf -- /tmp/t3-launch-check-workspace' EXIT
  seed_preview_workspace "$known_root" || return 1
  before=$(preview_workspace_manifest "$known_root" include) || return 1
  printf '%s\n' "$before" >"$fixture" || return 1
  set +e
  if [[ "$name" == t3-terminal-drawer ]]; then
    seed_terminal_drawer_bash "$runtime/home" "$out/$name-bash.fixture" || return 1
    HOME="$runtime/home" SHELL=/bin/bash T3CODE_TERMINAL_SHELL=/bin/bash BASH_ENV= ENV= \
      T3CODE_HOME="$runtime/t3-code" T3CODE_TELEMETRY_ENABLED=false T3CODE_DISABLE_AUTO_UPDATE=true \
      GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 CAPTURE_PROFILE="$name" capture_one "$name" "$t3/t3code"
    code=$?
  else
    HOME="$runtime/home" T3CODE_HOME="$runtime/t3-code" T3CODE_TELEMETRY_ENABLED=false \
      T3CODE_DISABLE_AUTO_UPDATE=true GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 \
      CAPTURE_PROFILE="$name" capture_one "$name" "$t3/t3code"
    code=$?
  fi
  set -e
  after=$(preview_workspace_manifest "$known_root" include) || return 1
  (( code == 0 )) && [[ "$before" == "$after" ]] || return 1
  rm -f -- "$marker"
)

empty_launcher_files_ready() {
  local frame=$1 entries_roi=${2:-535x350+745+75}
  # Native T3 labels the focused search near y57, above the launcher
  # heading crop. A real root fixture item also has to appear.
  { settings_phrase "$frame" '139x22+786+47' 'Search files' 7 gray 400% >/dev/null ||
    settings_phrase "$frame" '205x28+760+43' 'Search files' 7 gray 400% >/dev/null ||
    settings_phrase "$frame" '235x36+760+80' 'Search files' 11 gray 300% >/dev/null ||
    settings_phrase "$frame" '214x24+1064+87' 'Search files' 11 >/dev/null; } &&
    settings_phrase "$frame" "$entries_roi" 'decoy.txt' 11 >/dev/null &&
    ! settings_phrase "$frame" '675x740+605+60' 'Open a surface' 11 >/dev/null &&
    ! settings_phrase "$frame" '315x36+740+417' 'Could not preview file' 11 >/dev/null
}

files_tab_icon_mask() {
  # Same 16px close slot in the aligned root tab; threshold removes the
  # noninteractive background and isolates dark vector ink.
  "${transform[@]}" "$1" -crop '16x16+755+12' +repage -colorspace gray -alpha off -threshold 60% -depth 8 gray:"$2" || return 1
  [[ "$(wc -c < "$2")" -eq 256 ]] || return 1
  local ink
  ink=$(LC_ALL=C tr -cd '\000' < "$2" | wc -c)
  (( ink >= 4 && ink < 128 ))
}

capture_files_tab_hover_close() {
  local window=$1 app=$2 prefix="$out/$2-empty-launcher" tick
  local saved="$prefix-files-before-hover.png" hover="$prefix-files-hover.png"
  local away="$prefix-files-after-hover.png" closed="$prefix-files-after-close.png"
  local marker="$prefix-files-hover-close-unverified"
  touch "$marker" || return 1
  xdotool mousemove --window "$window" 703 351 || return 1
  sleep 0.3
  "${capture[@]}" -window "$window" "$saved" || return 1
  empty_launcher_files_ready "$saved" || return 1
  files_tab_icon_mask "$saved" "$prefix-files-icon-normal.gray" || return 1
  xdotool mousemove --window "$window" 787 20 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$hover" || return 1
    files_tab_icon_mask "$hover" "$prefix-files-icon-over.gray" || return 1
    if ! cmp -s "$prefix-files-icon-normal.gray" "$prefix-files-icon-over.gray"; then break; fi
    sleep 0.2
  done
  (( tick < 10 )) || return 1
  empty_launcher_files_ready "$hover" || return 1
  xdotool mousemove --window "$window" 703 351 || return 1
  sleep 0.3
  "${capture[@]}" -window "$window" "$away" || return 1
  files_tab_icon_mask "$away" "$prefix-files-icon-away.gray" || return 1
  cmp -s "$prefix-files-icon-normal.gray" "$prefix-files-icon-away.gray" || return 1
  xdotool mousemove --window "$window" 763 20 click 1 || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$closed" || return 1
    if thread_find_transcript "$app" "$closed" &&
       ! empty_launcher_files_ready "$closed" &&
       ! settings_phrase "$closed" '675x740+605+60' 'Open a surface' 11 >/dev/null &&
       ! settings_phrase "$closed" '205x28+760+43' 'Search files' 7 gray 400% >/dev/null &&
       ! settings_phrase "$closed" '535x350+745+75' 'decoy.txt' 11 >/dev/null; then
      break
    fi
    sleep 0.3
  done
  (( tick < 12 )) || return 1
  printf '%s\n' 'Root Files icon changed on title hover, recovered on exit, and the close slot left the original transcript.' >"$prefix-files-hover-close-notes.txt"
  rm -f -- "$marker"
}

# With the explorer open the split makes chat narrower than the full
# width used by thread_find_transcript's original saved-Find fixture.
files_split_transcript() {
  local app=$1 frame=$2 user reply
  case "$app" in
    t3) user='219x38+498+65'; reply='359x36+288+148' ;;
    butler) user='204x38+533+60'; reply='360x38+264+109' ;;
    *) return 1 ;;
  esac
  settings_phrase "$frame" "$user" 'Does the release open' 7 >/dev/null &&
    settings_phrase "$frame" "$reply" 'The release opens and shows this thread' 7 >/dev/null
}

# The fixture has only a root Files tab when this probe begins. Read a
# standalone Files menu row, not the underlying "Search files" placeholder.
files_add_menu_row() {
  settings_ocr "$1" '128x232+845+32' 11 gray 400% |
    awk -F '\t' '
      $1 == 5 && $11 >= 20 {
        k = $2 FS $3 FS $4 FS $5
        word = tolower($12)
        gsub(/^[[:punct:]]+|[[:punct:]]+$/, "", word)
        if (word == "") next
        if (k in words) words[k] = words[k] " " word
        else words[k] = word
      }
      END {
        for (k in words) if (words[k] == "files" || words[k] == "files f") found = 1
        exit !found
      }'
}

capture_files_add_menu() {
  local window=$1 app=$2 prefix="$out/$2-empty-launcher-files-add-menu" tick
  local before="$prefix-before.png" opened="$prefix-open.png" dismissed="$prefix-dismissed.png"
  local marker="$prefix-unverified"
  touch "$marker" || return 1
  "${capture[@]}" -window "$window" "$before" || return 1
  empty_launcher_files_ready "$before" && ! files_add_menu_row "$before" || return 1
  # Plus follows the single 24px root tab in this 1280×800 fixture.
  xdotool mousemove --window "$window" 823 20 click 1 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$opened" || return 1
    if files_add_menu_row "$opened"; then break; fi
    sleep 0.2
  done
  (( tick < 10 )) || return 1
  xdotool key --clearmodifiers Escape || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$dismissed" || return 1
    if ! files_add_menu_row "$dismissed" &&
       empty_launcher_files_ready "$dismissed" &&
       files_split_transcript "$app" "$dismissed"; then break; fi
    sleep 0.2
  done
  (( tick < 10 )) || return 1
  printf '%s\n' 'The root tab plus displayed a separate Files menu row; Escape removed it with the explorer and transcript intact.' >"$prefix-notes.txt"
  rm -f -- "$marker"
}

files_add_trigger_focus_ink() {
  "${transform[@]}" "$1" -crop '24x26+811+7' +repage -alpha off     -fill black +opaque '#1b4ed8' -fill white -opaque '#1b4ed8'     -colorspace gray -format '%[fx:mean*w*h]' info:
}

capture_files_add_return_focus() {
  local window=$1 app=$2 prefix="$out/$2-empty-launcher-files-add-menu" tick ink
  local dismissed="$prefix-dismissed.png" reopened="$prefix-enter-reopened.png"
  local final="$prefix-after-second-escape.png" marker="$prefix-return-focus-unverified"
  touch "$marker" || return 1
  [[ -f "$prefix-notes.txt" && ! -e "$prefix-unverified" ]] || return 1
  ink=$(files_add_trigger_focus_ink "$dismissed") || return 1
  awk -v n="$ink" 'BEGIN { exit !(n >= 50 && n <= 190) }' || return 1
  # No pointer click: Return must reach the newly focused plus itself.
  xdotool key --clearmodifiers Return || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$reopened" || return 1
    if files_add_menu_row "$reopened"; then break; fi
    sleep .2
  done
  (( tick < 10 )) || return 1
  xdotool key --clearmodifiers Escape || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$final" || return 1
    ink=$(files_add_trigger_focus_ink "$final") || return 1
    if awk -v n="$ink" 'BEGIN { exit !(n >= 50 && n <= 190) }' &&
       ! files_add_menu_row "$final" &&
       empty_launcher_files_ready "$final" &&
       files_split_transcript "$app" "$final"; then break; fi
    sleep .2
  done
  (( tick < 10 )) || return 1
  printf '%s\n' 'Escape restored visible focus to the plus. Return reopened the menu without a pointer click. Escape left the explorer and chat intact.' >"$prefix-return-focus-notes.txt"
  rm -f -- "$marker"
}

files_search_focus_ink() {
  # Read the straight solid border, clear of text, corners, and native caret.
  "${transform[@]}" "$1" -crop '250x8+820+42' +repage -alpha off     -fill black +opaque '#1b4ed8' -fill white -opaque '#1b4ed8'     -colorspace gray -format '%[fx:mean*w*h]' info:
}

capture_files_search_focus() {
  local window=$1 app=$2 prefix="$out/$2-empty-launcher-files-search-focus" tick ink
  local focused="$prefix-focused.png" blurred="$prefix-after-escape.png"
  local marker="$prefix-unverified"
  touch "$marker" || return 1
  xdotool mousemove --window "$window" 815 58 click 1 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$focused" || return 1
    ink=$(files_search_focus_ink "$focused") || return 1
    if awk -v n="$ink" 'BEGIN { exit !(n >= 150 && n <= 500) }' &&
       empty_launcher_files_ready "$focused"; then break; fi
    sleep 0.2
  done
  (( tick < 10 )) || return 1
  xdotool key --clearmodifiers Escape || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$blurred" || return 1
    ink=$(files_search_focus_ink "$blurred") || return 1
    if awk -v n="$ink" 'BEGIN { exit !(n <= 10) }' &&
       empty_launcher_files_ready "$blurred" &&
       files_split_transcript "$app" "$blurred"; then break; fi
    sleep 0.2
  done
  (( tick < 10 )) || return 1
  printf '%s\n' 'Clicking the root Files search painted its blue border; Escape removed the border without removing Files or the transcript.' >"$prefix-notes.txt"
  rm -f -- "$marker"
}

capture_files_tab_middle_close() {
  local window=$1 app=$2 prefix="$out/$2-empty-launcher-files-middle-close" tick
  local launcher="$prefix-launcher.png" before="$prefix-before.png" after="$prefix-after.png"
  local marker="$prefix-unverified"
  touch "$marker" || return 1
  [[ -f "$out/$app-empty-launcher-files-hover-close-notes.txt" ]] || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+alt+b || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$launcher" || return 1
    if settings_phrase "$launcher" '675x740+605+60' 'Open a surface' 11 >/dev/null; then break; fi
    sleep .2
  done
  (( tick < 12 )) || return 1
  xdotool key --clearmodifiers f || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$before" || return 1
    if empty_launcher_files_ready "$before" && files_split_transcript "$app" "$before"; then break; fi
    sleep .2
  done
  (( tick < 12 )) || return 1
  xdotool mousemove --window "$window" 785 20 click 2 || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$after" || return 1
    if thread_find_transcript "$app" "$after" &&
       ! empty_launcher_files_ready "$after" &&
       ! settings_phrase "$after" '675x740+605+60' 'Open a surface' 11 >/dev/null &&
       ! settings_phrase "$after" '535x350+745+75' 'decoy.txt' 11 >/dev/null; then break; fi
    sleep .2
  done
  (( tick < 12 )) || return 1
  printf '%s\n' 'Middle-clicked the reopened Files tab title. The explorer closed and the same conversation remained.' >"$prefix-notes.txt"
  rm -f -- "$marker"
}

root_files_context_rows_visible() {
  local frame=$1 crop=$2
  settings_phrase "$frame" "$crop" 'Close others' 11 >/dev/null &&
  settings_phrase "$frame" "$crop" 'Close to the right' 11 >/dev/null &&
  settings_phrase "$frame" "$crop" 'Close all' 11 >/dev/null
}

# Electron Menu.popup is outside the application client. Use the isolated
# X11 root for menu frames and the client for retained Files/chat checks.
capture_root_files_context_menu() {
  local window=$1 app=$2 prefix="$out/$2-empty-launcher-files-context" tick location px py crop opened=0
  local prior="$prefix-client-before.png" before="$prefix-before.png"
  local menu="$prefix-open.png" after="$prefix-dismissed.png" client="$prefix-client-after.png"
  local marker="$prefix-unverified"
  touch "$marker" || return 1
  "${capture[@]}" -window "$window" "$prior" || return 1
  empty_launcher_files_ready "$prior" && files_split_transcript "$app" "$prior" || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 785 20 || return 1
  location=$(xdotool getmouselocation --shell) || return 1
  px=$(awk -F= '$1=="X" {print $2}' <<<"$location")
  py=$(awk -F= '$1=="Y" {print $2}' <<<"$location")
  [[ "$px" =~ ^[0-9]+$ && "$py" =~ ^[0-9]+$ ]] && (( px >= 16 && py >= 10 )) || return 1
  crop="278x205+$((px - 16))+$((py - 10))"
  "${capture[@]}" -window root "$before" || return 1
  if settings_phrase "$before" "$crop" 'Close others' 11 >/dev/null ||
     settings_phrase "$before" "$crop" 'Close all' 11 >/dev/null; then return 1; fi
  xdotool click 3 || return 1
  for ((tick=0; tick<10; tick++)); do
    if "${capture[@]}" -window root "$menu" &&
       root_files_context_rows_visible "$menu" "$crop" &&
       ! settings_phrase "$menu" "$crop" 'Copy path' 11 >/dev/null; then
      opened=1
      break
    fi
    sleep .2
  done
  # Dismiss only; never pick a tab command in this probe.
  xdotool key --clearmodifiers Escape || return 1
  (( opened )) || return 1
  for ((tick=0; tick<10; tick++)); do
    if "${capture[@]}" -window root "$after" &&
       ! settings_phrase "$after" "$crop" 'Close others' 11 >/dev/null &&
       ! settings_phrase "$after" "$crop" 'Close all' 11 >/dev/null &&
       "${capture[@]}" -window "$window" "$client" &&
       empty_launcher_files_ready "$client" &&
       files_split_transcript "$app" "$client"; then break; fi
    sleep .2
  done
  (( tick < 10 )) || return 1
  printf '%s\n' 'Right-clicked the root Files tab. The close actions appeared without Copy path; Escape left Files and the same chat.' >"$prefix-notes.txt"
  rm -f -- "$marker"
}

mixed_file_tab_label() {
  # The long inactive filename and close glyph of the adjacent Files
  # tab can merge into one OCR line. Read their titles in separate ROIs.
  settings_phrase "$1" '117x23+765+10' 'project-note.txt' 7 gray 400%
}

mixed_file_tab_header() {
  local frame=$1 file root fx fy rx ry
  file=$(mixed_file_tab_label "$frame") || return 1
  root=$(settings_phrase "$frame" '54x22+893+10' 'Files' 7 gray 400%) || return 1
  read -r fx fy <<<"$file"
  read -r rx ry <<<"$root"
  (( fx >= 755 && rx >= fx + 42 && rx <= 1080 &&
     fy >= 9 && fy <= 31 && ry >= 9 && ry <= 31 )) || return 1
  printf '%s %s\n' "$fx" "$rx"
}

mixed_files_explorer_ready() {
  # The file preview expanded src and added more than a dozen rows.
  # Require the same root file, but allow it lower in the explorer.
  empty_launcher_files_ready "$1" '450x555+750+80'
}

capture_inactive_file_copy_path() {
  local window=$1 app=$2 prefix="$out/$2-empty-launcher-files-inactive-context"
  local before="$prefix-tabs-before.png" after="$prefix-tabs-after.png"
  local desk="$prefix-root-before.png" menu="$prefix-menu.png" dismissed="$prefix-root-after.png"
  local marker="$prefix-unverified" tick plus order order_after pos fx rx px py crop
  local sentinel="$prefix-sentinel.txt" expected="$prefix-expected.txt" clipboard="$prefix-clipboard.txt"
  touch "$marker" || return 1
  case "$app" in
    t3) capture_reference_file_preview "$window" "$prefix-file" || return 1; plus=885 ;;
    butler) capture_native_file_preview "$window" "$prefix-file" || return 1; plus=893 ;;
    *) return 1 ;;
  esac
  # Measured on the existing paired project-note native fixture. Check that
  # this click really opens the Add menu, not another tab or the editor.
  xdotool mousemove --window "$window" "$plus" 20 click 1 || return 1
  local added="$prefix-add-menu.png" addcrop="128x90+$((plus + 14))+40"
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$added" || return 1
    if settings_phrase "$added" "$addcrop" 'Files' 11 >/dev/null; then break; fi
    sleep .2
  done
  (( tick < 10 )) || return 1
  xdotool key --clearmodifiers f || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$before" || return 1
    if ! settings_phrase "$before" "$addcrop" 'Files' 11 >/dev/null &&
       mixed_files_explorer_ready "$before" &&
       files_split_transcript "$app" "$before" &&
       order=$(mixed_file_tab_header "$before"); then break; fi
    sleep .2
  done
  (( tick < 10 )) || return 1
  read -r fx rx <<<"$order"
  printf '%s' 'inactive file clipboard sentinel' >"$sentinel" || return 1
  printf '%s' 'src/project-note.txt' >"$expected" || return 1
  xclip -selection clipboard -in <"$sentinel" || return 1
  timeout 3s xclip -selection clipboard -out 2>/dev/null | cmp -s -- "$sentinel" - || return 1
  xdotool windowfocus "$window" mousemove --window "$window" "$fx" 20 || return 1
  pos=$(xdotool getmouselocation --shell) || return 1
  px=$(awk -F= '$1=="X" {print $2}' <<<"$pos")
  py=$(awk -F= '$1=="Y" {print $2}' <<<"$pos")
  [[ "$px" =~ ^[0-9]+$ && "$py" =~ ^[0-9]+$ ]] && (( px >= 16 && py >= 10 )) || return 1
  crop="278x205+$((px - 16))+$((py - 10))"
  "${capture[@]}" -window root "$desk" || return 1
  ! settings_phrase "$desk" "$crop" 'Copy path' 11 >/dev/null || return 1
  xdotool click 3 || return 1
  local command
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window root "$menu" || return 1
    if root_files_context_rows_visible "$menu" "$crop" &&
       command=$(settings_phrase "$menu" "$crop" 'Copy path' 11); then break; fi
    sleep .2
  done
  if (( tick == 10 )); then xdotool key --clearmodifiers Escape; return 1; fi
  read -r px py <<<"$command"
  xdotool mousemove "$px" "$py" click 1 || return 1
  for ((tick=0; tick<10; tick++)); do
    if timeout 3s xclip -selection clipboard -out >"$clipboard" 2>/dev/null &&
       cmp -s -- "$expected" "$clipboard"; then break; fi
    sleep .2
  done
  (( tick < 10 )) || return 1
  "${capture[@]}" -window root "$dismissed" || return 1
  ! settings_phrase "$dismissed" "$crop" 'Copy path' 11 >/dev/null || return 1
  "${capture[@]}" -window "$window" "$after" || return 1
  mixed_files_explorer_ready "$after" && files_split_transcript "$app" "$after" || return 1
  order_after=$(mixed_file_tab_header "$after") || return 1
  local fx_after rx_after
  read -r fx_after rx_after <<<"$order_after"
  (( fx_after >= fx - 3 && fx_after <= fx + 3 &&
     rx_after >= rx - 3 && rx_after <= rx + 3 )) || return 1
  printf '%s\n' 'Copied the inactive project-note tab path as exact relative bytes; Files stayed selected, tab order and chat were unchanged.' >"$prefix-notes.txt"
  rm -f -- "$marker"
}

mixed_add_focus_ink() {
  # The mixed strip has a wider file tab before Files, so this plus sits
  # right of the root-only focus crop. Read only its exact reference blue.
  "${transform[@]}" "$1" -crop '34x26+934+7' +repage -alpha off \
    -fill black +opaque '#1b4ed8' -fill white -opaque '#1b4ed8' \
    -colorspace gray -format '%[fx:mean*w*h]' info:
}

record_mixed_files_add_focus() {
  local app=$1 base="$out/$1-empty-launcher-files-inactive-context"
  local marker="$base-add-focus-unverified" prior after dismissed
  touch "$marker" || return 1
  [[ -f "$base-notes.txt" && ! -e "$base-unverified" ]] || return 1
  prior=$(mixed_add_focus_ink "$base-add-menu.png") || return 1
  after=$(mixed_add_focus_ink "$base-tabs-before.png") || return 1
  dismissed=$(mixed_add_focus_ink "$base-tabs-after.png") || return 1
  awk -v a="$prior" -v b="$after" -v c="$dismissed" \
    'BEGIN { exit !(a <= 10 && b >= 50 && b <= 190 && c <= 10) }' || return 1
  printf '%s\n' "Keyboard F returned the visible Add focus ring; the later context-menu click cleared it." >"$base-add-focus-notes.txt" || return 1
  rm -f -- "$marker"
}

regular_inactive_icon_mask() {
  "${transform[@]}" "$1" -crop '16x16+755+12' +repage -colorspace gray -alpha off -threshold 75% -depth 8 gray:"$2" || return 1
  [[ "$(wc -c < "$2")" -eq 256 ]]
}

# Compare to this app's own controls. Allow up to two thresholded edge
# pixels of variation, but require well-separated controls and otherwise
# leave the crop unclassified.
stationary_files_glyph() {
  python3 - "$@" <<'PYMASK'
from pathlib import Path
from sys import argv

try:
    sample, normal, close = [Path(name).read_bytes() for name in argv[1:]]
except OSError:
    raise SystemExit(1)
if not all(len(mask) == 256 and set(mask) == {0, 255} for mask in (sample, normal, close)):
    raise SystemExit(1)

def distance(a, b):
    return sum(left != right for left, right in zip(a, b))

if distance(normal, close) < 8:
    raise SystemExit(1)
if distance(sample, close) <= 2:
    print("close")
elif distance(sample, normal) <= 2:
    print("normal")
else:
    print("unknown")
PYMASK
}

stationary_pointer_xy() {
  local location
  location=$(xdotool getmouselocation --shell) || return 1
  awk -F= '
    $1=="X" && $2~/^-?[0-9]+$/ { x=$2; found_x=1 }
    $1=="Y" && $2~/^-?[0-9]+$/ { y=$2; found_y=1 }
    END { if (!found_x || !found_y) exit 1; print x "," y }
  ' <<<"$location"
}

record_stationary_files_hover() {
  local window=$1 app=$2 origin=$3 delay tick=0 frame glyph all_close=1
  local base="$out/$2-empty-launcher-files" prefix="$out/$2-empty-launcher-files-stationary"
  local marker="$prefix-unverified" observations="$prefix-samples.txt"
  touch "$marker" || return 1
  [[ -n "$origin" && -f "$base-hover-close-notes.txt" && ! -e "$base-hover-close-unverified" ]] || return 1
  printf 'pointer=%s\n' "$origin" >"$observations" || return 1
  # Capture a short sequence after the first confirmed close, without moving
  # the pointer. Check before and after capture, not just once at the end.
  for delay in .25 .5 .75; do
    tick=$((tick + 1))
    frame="$prefix-$tick.png"
    sleep "$delay"
    [[ "$(stationary_pointer_xy)" == "$origin" ]] || return 1
    "${capture[@]}" -window "$window" "$frame" || return 1
    [[ "$(stationary_pointer_xy)" == "$origin" ]] || return 1
    if mixed_file_tab_label "$frame" >/dev/null ||
       ! mixed_files_explorer_ready "$frame" ||
       ! files_split_transcript "$app" "$frame"; then return 1; fi
    files_tab_icon_mask "$frame" "$prefix-$tick.gray" || return 1
    glyph=$(stationary_files_glyph "$prefix-$tick.gray" "$base-icon-normal.gray" "$base-icon-over.gray") || return 1
    printf 'sample=%s delay_since_previous=%s glyph=%s\n' "$tick" "$delay" "$glyph" >>"$observations" || return 1
    [[ "$glyph" == close ]] || all_close=0
  done
  (( all_close )) || return 1
  rm -f -- "$marker"
}

capture_inactive_file_hover_close() {
  local window=$1 app=$2 prefix="$out/$2-empty-launcher-files-inactive-hover" tick order fx rx origin
  local before="$prefix-before.png" hover="$prefix-over.png" away="$prefix-away.png" after="$prefix-after-close.png"
  local marker="$prefix-unverified"
  touch "$marker" || return 1
  [[ -f "$out/$app-empty-launcher-files-inactive-context-notes.txt" ]] || return 1
  xdotool mousemove --window "$window" 703 351 || return 1
  sleep .2
  "${capture[@]}" -window "$window" "$before" || return 1
  order=$(mixed_file_tab_header "$before") || return 1
  read -r fx rx <<<"$order"
  mixed_files_explorer_ready "$before" && files_split_transcript "$app" "$before" || return 1
  regular_inactive_icon_mask "$before" "$prefix-normal.gray" || return 1
  xdotool mousemove --window "$window" "$fx" 20 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$hover" || return 1
    regular_inactive_icon_mask "$hover" "$prefix-over.gray" || return 1
    if ! cmp -s "$prefix-normal.gray" "$prefix-over.gray"; then break; fi
    sleep .2
  done
  (( tick < 10 )) || return 1
  xdotool mousemove --window "$window" 703 351 || return 1
  sleep .2
  "${capture[@]}" -window "$window" "$away" || return 1
  regular_inactive_icon_mask "$away" "$prefix-away.gray" || return 1
  cmp -s "$prefix-normal.gray" "$prefix-away.gray" || return 1
  xdotool mousemove --window "$window" 763 20 || return 1
  origin=$(stationary_pointer_xy) || origin=
  xdotool click 1 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$after" || return 1
    if ! mixed_file_tab_label "$after" >/dev/null &&
       mixed_files_explorer_ready "$after" &&
       files_split_transcript "$app" "$after"; then break; fi
    sleep .2
  done
  (( tick < 10 )) || return 1
  printf '%s\n' 'The inactive file icon changed on title hover and restored on exit. Clicking its close slot removed only that tab, leaving Files and chat.' >"$prefix-notes.txt"
  rm -f -- "$marker" || return 1
  if ! record_stationary_files_hover "$window" "$app" "$origin"; then
    printf '%s\n' "$app: stationary Files close glyph remained unverified." >&2
  fi
}

# T3 moves a tab by the center of its translated box, not by the
# final pointer coordinate. Distinguish the original file-first layout
# from a Files-first strip and require the selected surface separately.
reference_files_first_header() {
  local frame=$1 root file rx ry fx fy
  root=$(settings_phrase "$frame" '60x24+773+8' 'Files' 7 gray 400%) || return 1
  file=$(
    settings_phrase "$frame" '104x23+837+10' 'project-note.txt' 7 gray 400% ||
      settings_phrase "$frame" '102x23+862+10' 'project-note.txt' 7 gray 400%
  ) || return 1
  read -r rx ry <<<"$root"
  read -r fx fy <<<"$file"
  (( rx >= 777 && fx >= rx + 48 && fx <= 1000 &&
     ry >= 9 && ry <= 31 && fy >= 9 && fy <= 31 ))
}

reference_tab_drag_frame() {
  local phase=$1 frame=$2 app=${3:-t3} current previous_file previous_root actual_file actual_root
  files_split_transcript "$app" "$frame" || return 1
  case "$phase" in
    short|before|cancelled)
      if [[ "$phase" == short ]]; then
        short_fixture_file_contents_visible "$frame" || return 1
      else
        mixed_files_explorer_ready "$frame" || return 1
      fi
      current=$(mixed_file_tab_header "$frame") || return 1
      read -r previous_file previous_root <<<"$drag_initial"
      read -r actual_file actual_root <<<"$current"
      (( actual_file >= previous_file - 3 && actual_file <= previous_file + 3 &&
         actual_root >= previous_root - 3 && actual_root <= previous_root + 3 ))
      ;;
    moving|dropped)
      mixed_files_explorer_ready "$frame" &&
        reference_files_first_header "$frame"
      ;;
    *) return 1 ;;
  esac
}

await_reference_tab_drag_frame() {
  local window=$1 phase=$2 frame=$3 app=${4:-t3} tick
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if reference_tab_drag_frame "$phase" "$frame" "$app"; then return 0; fi
    sleep .2
  done
  return 1
}

capture_mixed_tab_drag() (
  local window=$1 app=$2 prefix="$out/$2-empty-launcher-tab-drag" tick drag_initial fx rx plus addcrop
  local base="$out/$app-empty-launcher-files-inactive-hover"
  local pressed=0 held_result=unverified
  trap 'if (( pressed )); then xdotool mouseup 1 >/dev/null 2>&1 || true; fi' EXIT
  touch "$prefix-unverified" || return 1
  [[ -e "$base-notes.txt" && ! -e "$base-unverified" ]] || return 1
  # Start with the verified remaining root tab and close it before
  # rebuilding the two-tab fixture. Neither app's earlier frames change.
  xdotool mousemove --window "$window" 763 20 click 1 || return 1
  case "$app" in
    t3) capture_reference_file_preview "$window" "$prefix-file" || return 1; plus=885 ;;
    butler) capture_native_file_preview "$window" "$prefix-file" || return 1; plus=893 ;;
    *) return 1 ;;
  esac
  addcrop="128x90+$((plus + 14))+40"
  xdotool mousemove --window "$window" "$plus" 20 click 1 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-add-menu.png" || return 1
    if settings_phrase "$prefix-add-menu.png" "$addcrop" 'Files' 11 >/dev/null; then break; fi
    sleep .2
  done
  (( tick < 10 )) || return 1
  xdotool key --clearmodifiers f || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-before.png" || return 1
    if mixed_files_explorer_ready "$prefix-before.png" &&
       files_split_transcript "$app" "$prefix-before.png" &&
       drag_initial=$(mixed_file_tab_header "$prefix-before.png"); then break; fi
    sleep .2
  done
  (( tick < 10 )) || return 1
  read -r fx rx <<<"$drag_initial"

  # A 4 px movement must still click the same file tab, not move it.
  xdotool mousemove --window "$window" "$fx" 20 mousedown 1 || return 1
  pressed=1
  sleep .15
  xdotool mousemove --window "$window" "$((fx + 4))" 20 || return 1
  sleep .15
  xdotool mouseup 1 || return 1
  pressed=0
  await_reference_tab_drag_frame "$window" short "$prefix-short.png" "$app" || return 1
  printf '%s\n' '4 px movement selected the file without changing either tab position.' >"$prefix-short-notes.txt" || return 1
  xdotool mousemove --window "$window" "$rx" 20 click 1 || return 1
  await_reference_tab_drag_frame "$window" before "$prefix-before-cancel.png" "$app" || return 1

  # Focus the native window before establishing pointer capture. Changing
  # focus during the held drag can route Escape away from its client.
  xdotool windowfocus --sync "$window" || return 1
  # See a real reorder preview while the pointer is down, then cancel.
  xdotool mousemove --window "$window" "$fx" 20 mousedown 1 || return 1
  pressed=1
  sleep .15
  xdotool mousemove --window "$window" "$((fx + 12))" 20 || return 1
  sleep .15
  xdotool mousemove --window "$window" "$rx" 20 || return 1
  await_reference_tab_drag_frame "$window" moving "$prefix-moving.png" "$app" || return 1
  printf '%s\n' 'Both tabs visibly shifted under a held pointer and the original Files panel stayed selected.' >"$prefix-moving-notes.txt" || return 1
  # Retain an independent result for the held phase instead of abandoning
  # the mouse-up observation when the transform does not reset in time.
  touch "$prefix-held-cancel-unverified" || return 1
  local escape_focus=unmatched
  if [[ $(xdotool getwindowfocus) == "$window" ]]; then escape_focus=matched; fi
  printf 'X11 focus before Escape: %s.\n' "$escape_focus" >"$prefix-key-focus.txt" || return 1
  # Keep the pointer physically down. Use XTEST keydown/up, not a
  # window-targeted synthetic keyboard event or Playwright key injection.
  xdotool keydown Escape || return 1
  sleep .12
  xdotool keyup Escape || return 1
  if await_reference_tab_drag_frame "$window" cancelled "$prefix-cancelled-held.png" "$app"; then
    held_result=verified
    rm -f -- "$prefix-held-cancel-unverified" || return 1
  fi
  xdotool mouseup 1 || return 1
  pressed=0
  await_reference_tab_drag_frame "$window" cancelled "$prefix-cancelled.png" "$app" || return 1
  printf 'Held reset: %s. After release, order and selected Files panel match before drag.\n' "$held_result" >"$prefix-cancelled-notes.txt" || return 1

  # Repeat the large motion and release. Files stays selected; the
  # inactive file moves without opening or closing either tab.
  xdotool mousemove --window "$window" "$fx" 20 mousedown 1 || return 1
  pressed=1
  sleep .15
  xdotool mousemove --window "$window" "$((fx + 12))" 20 || return 1
  sleep .15
  xdotool mousemove --window "$window" "$rx" 20 || return 1
  sleep .3
  xdotool mouseup 1 || return 1
  pressed=0
  await_reference_tab_drag_frame "$window" dropped "$prefix-dropped.png" "$app" || return 1
  xdotool mousemove --window "$window" 703 351 || return 1
  # Do not mistake a transient drag transform for a committed tab order.
  sleep .6
  await_reference_tab_drag_frame "$window" dropped "$prefix-settled.png" "$app" || return 1
  printf '%s\n' 'After settling, a normal drop reordered the inactive file without changing the selected Files panel.' >"$prefix-drop-notes.txt" || return 1
  [[ "$held_result" == verified ]] || return 1
  printf '%s\n' "$app: a 4 px title motion still selected the file; Escape cancelled a visible drag while held; a later drop reordered the inactive file without selecting it." >"$prefix-notes.txt" || return 1
  rm -f -- "$prefix-unverified"
)

# Independent disposable shell fixture. Refuse to type unless the native
# saved transcript and terminal header both prove the expected surface.
capture_terminal_panel() {
  local window=$1 app=$2 prefix="$out/$2-terminal-panel" tick
  # Read only the tab label. Including Add and window controls in a
  # single OCR line merges the trailing 1 into "Terminal1".
  local launcher_roi='535x690+742+50' header_roi='93x24+747+7' output_roi='520x280+741+42'
  local gate="$prefix-gates.txt"
  printf '%s\n' 'Beginning saved-thread terminal probe.' >"$gate" || return 1
  touch "$prefix-content-unverified" || return 1
  "${capture[@]}" -window "$window" "$prefix-before.png" || return 1
  thread_find_transcript "$app" "$prefix-before.png" || return 1
  printf '%s\n' 'Saved transcript verified.' >>"$gate" || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+alt+b || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-launcher.png" || return 1
    if settings_phrase "$prefix-launcher.png" "$launcher_roi" 'Open a surface' 11 >/dev/null &&
       settings_phrase "$prefix-launcher.png" "$launcher_roi" 'Terminal' 11 >/dev/null; then break; fi
    sleep .25
  done
  (( tick < 12 )) || return 1
  printf '%s\n' 'Launcher and Terminal entry verified.' >>"$gate" || return 1
  xdotool key --clearmodifiers t || return 1
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-ready.png" || return 1
    if settings_phrase "$prefix-ready.png" "$header_roi" 'Terminal 1' 7 gray 400% >/dev/null &&
       files_split_transcript "$app" "$prefix-ready.png"; then break; fi
    sleep .25
  done
  (( tick < 16 )) || return 1
  printf '%s\n' 'Terminal tab and original transcript verified.' >>"$gate" || return 1
  # Put focus explicitly inside the validated terminal canvas, separated
  # from the chat pane, and verify the expected X window before typing.
  [[ $(xdotool getwindowfocus) == "$window" ]] || return 1
  xdotool mousemove --window "$window" 980 110 click 1 || return 1
  [[ $(xdotool getwindowfocus) == "$window" ]] || return 1
  printf '%s\n' 'Validated native window focused after terminal click.' >>"$gate" || return 1
  # Use a fixed shell builtin. The terminal echo contains octal escapes,
  # so it cannot satisfy the standalone rendered-result line.
  xdotool type --clearmodifiers --delay 35 -- "printf 'BUTLER\040TERMINAL\040OK\n'" || return 1
  xdotool key --clearmodifiers Return || return 1
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-output.png" || return 1
    local observed
    observed=$("${transform[@]}" "$prefix-output.png" -crop "$output_roi" +repage -resize 300% -colorspace gray png:- |
      tesseract stdin stdout --psm 6 2>/dev/null) || return 1
    if grep -Fxq -- 'BUTLER TERMINAL OK' <<<"$observed" &&
       settings_phrase "$prefix-output.png" "$header_roi" 'Terminal 1' 7 gray 400% >/dev/null &&
       files_split_transcript "$app" "$prefix-output.png"; then
      printf '%s\n' 'Terminal opened through T; native keystrokes produced a distinct rendered shell reply.' >"$prefix-notes.txt" || return 1
      rm -f -- "$prefix-content-unverified"
      return 0
    fi
    sleep .25
  done
  return 1
}

drawer_sidebar_phrase() {
  # settings_phrase maps coordinates only for its supported 300%/400% crops.
  settings_phrase "$1" '158x300+1122+409' "$2" 11 gray 400%
}

drawer_terminal_labels() {
  local frame=$1 first second x y x2 y2
  first=$(drawer_sidebar_phrase "$frame" 'Terminal 1') || return 1
  second=$(drawer_sidebar_phrase "$frame" 'Terminal 2') || return 1
  drawer_sidebar_phrase "$frame" 'Stacked' >/dev/null || return 1
  read -r x y <<<"$first"
  read -r x2 y2 <<<"$second"
  [[ "$x" =~ ^[0-9]+$ && "$y" =~ ^[0-9]+$ && "$x2" =~ ^[0-9]+$ && "$y2" =~ ^[0-9]+$ ]] || return 1
  (( y2 - y >= 18 && y2 - y <= 36 && x2 - x >= -20 && x2 - x <= 20 )) || return 1
  printf '%s\n' "$y"
}

drawer_terminal_labels_absent() {
  ! drawer_sidebar_phrase "$1" 'Terminal 1' >/dev/null &&
    ! drawer_sidebar_phrase "$1" 'Terminal 2' >/dev/null
}

# The light fixture renders a one-pixel divider spanning the middle of the
# transcript. Require matching flat bands above/below a darker center line.
# Match the row across two distant samples, so a shell prompt or local
# antialiasing in just one sample cannot masquerade as another divider.
# Search close to the expected geometry, independently of sidebar OCR.
drawer_divider_y() {
  local frame=$1 expected=$2 rows="" top x sample
  top=$((expected - 9))
  for x in 620 850; do
    sample=$("${transform[@]}" "$frame" -crop "60x19+$x+$top" +repage \
      -colorspace gray -scale '1x19!' -depth 8 gray:- | od -An -v -tu1) || return 2
    rows+=" $sample"
  done
  awk -v top="$top" '
    function edge(i) {
      return line[i-2] >= 245 && line[i-1] >= 245 &&
             line[i+1] >= 245 && line[i+2] >= 245 &&
             line[i-1] - line[i] >= 12 && line[i+1] - line[i] >= 12
    }
    {for (i=1; i<=NF; i++) {
      if ($i !~ /^[0-9]+$/ || $i > 255) bad=1
      line[n++]=$i
    }}
    END {
      if (bad || n != 38) exit 2
      for (i=4; i<=14; i++) {
        if (!edge(i) || !edge(i+19)) continue
        y=top+i
        count++
      }
      if (count > 1) exit 2
      if (!count) exit 1
      print y
    }' <<<"$rows"
}

drawer_divider_absent() {
  local rc=0
  drawer_divider_y "$@" >/dev/null || rc=$?
  # A malformed or ambiguous capture must not count as a hidden divider.
  (( rc == 1 ))
}

drawer_prompt_pair_in_frame() {
  local frame=$1 divider=$2 second
  second=$((divider + (800 - divider) / 2))
  settings_phrase "$frame" "215x34+250+$((divider + 2))" 'Bash Fixture' 7 gray 400% >/dev/null &&
    settings_phrase "$frame" "215x34+250+$((second - 1))" 'Bash Fixture' 7 gray 400% >/dev/null
}

capture_drawer_bash_prompts() {
  local window=$1 prefix=$2 divider=$3 i
  touch "$prefix-bash-prompts-unverified" || return 1
  for ((i=0; i<5; i++)); do
    "${capture[@]}" -window "$window" "$prefix-bash-prompts.png" || return 1
    if drawer_prompt_pair_in_frame "$prefix-bash-prompts.png" "$divider"; then
      printf '%s\n' 'Observed the isolated Bash startup marker in both panes without typing.' \
        >"$prefix-bash-prompts-notes.txt" || return 1
      rm -f -- "$prefix-bash-prompts-unverified"
      return
    fi
    sleep .25
  done
  return 1
}

capture_terminal_drawer() {
  local window=$1 app=$2 prefix="$out/$2-terminal-drawer" initial resized reopened tick
  local divider resized_divider reopened_divider expected_resize
  local gate="$prefix-gates.txt"
  printf '%s\n' 'Beginning command-free saved-thread drawer probe.' >"$gate" || return 1
  touch "$prefix-content-unverified" || return 1
  "${capture[@]}" -window "$window" "$prefix-before.png" || return 1
  thread_find_transcript "$app" "$prefix-before.png" || return 1
  drawer_terminal_labels_absent "$prefix-before.png" || return 1
  printf '%s\n' 'Saved transcript verified; no terminal labels before open.' >>"$gate" || return 1

  xdotool windowfocus "$window" key --clearmodifiers ctrl+j || return 1
  sleep .5
  [[ $(xdotool getwindowfocus) == "$window" ]] || return 1
  xdotool mousemove --window "$window" 620 640 click 1 key --clearmodifiers ctrl+shift+d || return 1
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-split.png" || return 1
    if initial=$(drawer_terminal_labels "$prefix-split.png") &&
       divider=$(drawer_divider_y "$prefix-split.png" 520); then break; fi
    sleep .25
  done
  (( tick < 16 && initial >= 530 && initial <= 640 )) || return 1
  printf 'Split: first row y=%s divider y=%s.\n' "$initial" "$divider" >>"$gate" || return 1
  if [[ -s "$prefix-bash.fixture" ]]; then
    capture_drawer_bash_prompts "$window" "$prefix" "$divider" ||
      printf '%s\n' 'Matched Bash marker not established; geometry remains independent.' >>"$gate"
  fi

  # Both native fixtures paint the divider two pixels above the grip point.
  # Use the actual position rather than trusting a fixed screen coordinate.
  expected_resize=$((divider - 80))
  xdotool mousemove --window "$window" 650 "$((divider + 2))" mousedown 1 || return 1
  sleep .15
  if ! xdotool mousemove --window "$window" 650 "$((expected_resize + 2))"; then
    xdotool mouseup 1
    return 1
  fi
  sleep .15
  xdotool mouseup 1 || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-resized.png" || return 1
    if resized=$(drawer_terminal_labels "$prefix-resized.png") &&
       resized_divider=$(drawer_divider_y "$prefix-resized.png" "$expected_resize") &&
       (( initial - resized >= 72 && initial - resized <= 88 &&
          divider - resized_divider >= 72 && divider - resized_divider <= 88 )); then break; fi
    sleep .25
  done
  (( tick < 12 )) || return 1
  printf 'Resize: first row y=%s divider y=%s.\n' "$resized" "$resized_divider" >>"$gate" || return 1

  xdotool key --clearmodifiers ctrl+j || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-hidden.png" || return 1
    if drawer_terminal_labels_absent "$prefix-hidden.png" &&
       drawer_divider_absent "$prefix-before.png" "$resized_divider" &&
       drawer_divider_absent "$prefix-hidden.png" "$resized_divider" &&
       drawer_divider_absent "$prefix-hidden.png" "$divider" &&
       thread_find_transcript "$app" "$prefix-hidden.png"; then break; fi
    sleep .25
  done
  (( tick < 12 )) || return 1
  printf '%s\n' 'Hide: original transcript present; labels and divider gone.' >>"$gate" || return 1
  xdotool key --clearmodifiers ctrl+j || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-reopened.png" || return 1
    if reopened=$(drawer_terminal_labels "$prefix-reopened.png") &&
       reopened_divider=$(drawer_divider_y "$prefix-reopened.png" "$resized_divider") &&
       (( reopened - resized >= -4 && reopened - resized <= 4 &&
          reopened_divider - resized_divider >= -2 && reopened_divider - resized_divider <= 2 )); then break; fi
    sleep .25
  done
  (( tick < 12 )) || return 1
  printf 'Reopen: first row y=%s divider y=%s.\n' "$reopened" "$reopened_divider" >>"$gate" || return 1
  printf 'Verified two terminal rows, native drag (%spx), divider disappearance on hide, and re-open at the resized position. No shell commands typed.\n' \
    "$((initial - resized))" >"$prefix-notes.txt" || return 1
  rm -f -- "$prefix-content-unverified"
}

capture_empty_launcher() {
  local window=$1 app=$2 prefix="$out/$2-empty-launcher" tick
  local right='675x740+605+60'
  "${capture[@]}" -window "$window" "$prefix-closed.png" || return 1
  thread_find_transcript "$app" "$prefix-closed.png" || return 1
  if settings_phrase "$prefix-closed.png" "$right" 'Open a surface' 11 >/dev/null; then return 1; fi
  xdotool windowfocus "$window" key --clearmodifiers ctrl+alt+b || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-open.png" || return 1
    if settings_phrase "$prefix-open.png" "$right" 'Open a surface' 11 >/dev/null &&
       settings_phrase "$prefix-open.png" "$right" 'Files' 11 >/dev/null; then break; fi
    sleep 0.3
  done
  (( tick < 12 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers f || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-files.png" || return 1
    if empty_launcher_files_ready "$prefix-files.png"; then break; fi
    sleep 0.3
  done
  (( tick < 12 )) || return 1
  printf '%s\n' 'Native input opened the empty launcher and its Files route from the saved thread.' > "$prefix-notes.txt"
  if ! capture_files_add_menu "$window" "$app"; then
    printf '%s\n' 'Root Files Add surface menu probe remained unverified.' >&2
    # Do not let a partially opened menu leak into the separate hover check.
    xdotool key --clearmodifiers Escape || true
  fi
  if ! capture_files_add_return_focus "$window" "$app"; then
    printf '%s\n' 'Root Files Add surface return-focus probe remained unverified.' >&2
    xdotool key --clearmodifiers Escape || true
  fi
  if ! capture_files_search_focus "$window" "$app"; then
    printf '%s\n' 'Root Files search focus probe remained unverified.' >&2
    xdotool key --clearmodifiers Escape || true
  fi
  if ! capture_root_files_context_menu "$window" "$app"; then
    printf '%s\n' 'Root Files tab context-menu probe remained unverified.' >&2
    xdotool key --clearmodifiers Escape || true
  fi
  # Preserve the verified opening comparison even if a new close test fails.
  if ! capture_files_tab_hover_close "$window" "$app"; then
    printf '%s\n' 'Root Files hover-close probe remained unverified.' >&2
  fi
  if ! capture_files_tab_middle_close "$window" "$app"; then
    printf '%s\n' 'Root Files middle-click close probe remained unverified.' >&2
  fi
  if ! capture_inactive_file_copy_path "$window" "$app"; then
    printf '%s\n' 'Inactive file Copy path probe remained unverified.' >&2
    xdotool key --clearmodifiers Escape || true
  fi
  if ! record_mixed_files_add_focus "$app"; then
    printf '%s\n' 'Mixed Files Add keyboard focus ring remained unverified.' >&2
  fi
  if ! capture_inactive_file_hover_close "$window" "$app"; then
    printf '%s\n' 'Inactive file hover-close probe remained unverified.' >&2
  fi
  if [[ "$app" == t3 ]] && ! capture_mixed_tab_drag "$window" t3; then
    printf '%s\n' 'Reference-only mixed tab drag probe remained unverified.' >&2
  fi
}

native_root_files_restored() {
  local frame=$1
  mixed_files_explorer_ready "$frame" &&
    files_split_transcript butler "$frame" &&
    ! mixed_file_tab_label "$frame" >/dev/null
}

capture_native_restored_files() {
  local window=$1 runtime=$2 pid=$3 prefix="$out/butler-right-panel-restart" original row x y tick
  [[ "$runtime" == "$tmp/butler-empty-launcher" && -s "$runtime/first-butler-pid" ]] || return 1
  read -r original <"$runtime/first-butler-pid" || return 1
  [[ "$original" =~ ^[1-9][0-9]*$ && "$pid" != "$original" ]] || return 1
  ! kill -0 "$original" 2>/dev/null || return 1
  row=$(settings_phrase "$prefix-startup.png" "$(thread_find_row_crop butler)" 'Does the release open' 11) || return 1
  # Only select the saved thread. Do not press F, Add, or toggle Files
  # open; the post-click frame must reflect the new process's saved state.
  read -r x y <<<"$row"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-restored.png" || return 1
    if native_root_files_restored "$prefix-restored.png"; then
      # Preserve the cold frame and its independent verification. This
      # optional probe uses only the already restarted disposable process.
      if ! capture_mixed_tab_drag "$window" butler; then
        printf '%s\n' 'Native Butler mixed tab drag remained unverified.' >&2
      fi
      return 0
    fi
    sleep .3
  done
  return 1
}

capture_file_panel_toggle() {
  local window=$1 app=$2 prefix="$out/$2-file-panel-toggle" tick
  touch "$prefix-unverified" || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-visible.png" || return 1
    if short_fixture_file_contents_visible "$prefix-visible.png"; then break; fi
    sleep 0.3
  done
  (( tick < 12 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+alt+b || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-hidden.png" || return 1
    if thread_find_transcript "$app" "$prefix-hidden.png" &&
       ! short_fixture_file_contents_visible "$prefix-hidden.png" &&
       ! settings_phrase "$prefix-hidden.png" '540x128+740+36' 'project-note.txt' 11 >/dev/null &&
       ! settings_phrase "$prefix-hidden.png" '540x128+740+36' 'Pocket compass' 11 >/dev/null; then break; fi
    sleep 0.3
  done
  (( tick < 12 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+alt+b || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-reopened.png" || return 1
    if short_fixture_file_contents_visible "$prefix-reopened.png"; then break; fi
    sleep 0.3
  done
  (( tick < 12 )) || return 1
  printf '%s\n' 'Native input hid the saved-thread panel and reopened the same file at the ordinary split.' > "$prefix-notes.txt"
}

capture_native_file_preview() {
  local window=$1 prefix=${2:-"$out/butler-file-preview"} frame tick
  local input='488x40+386+84' results='516x132+369+133' right='282x122+742+80'
  xdotool windowfocus "$window" key --clearmodifiers ctrl+p || return 1
  await_project_phrase "$window" "$prefix-picker.png" "$input" 'Search files' 7 >/dev/null || return 1
  xdotool type --clearmodifiers 'project-note' || return 1
  frame="$prefix-filtered.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if palette_text "$frame" "$input" 'project-note' &&
       settings_phrase "$frame" "$results" 'project-note.txt' 11 >/dev/null &&
       ! settings_phrase "$frame" "$results" 'decoy.txt' 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-opened.png" || return 1
    if short_fixture_file_contents_visible "$prefix-opened.png"; then break; fi
    sleep 0.35
  done
  (( tick < 15 )) || return 1
  settings_phrase "$prefix-opened.png" '249x168+1028+78' 'Search files' 11 >/dev/null || return 1
  settings_phrase "$prefix-opened.png" '249x300+1028+78' 'project-note.txt' 11 >/dev/null || return 1
  [[ "$prefix" == "$out/butler-file-preview" ]] || return 0
  # Preview tab's close control is 28px wide, with six pixels following it.
  xdotool windowfocus "$window" mousemove --window "$window" 1260 20 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  await_thread_draft "$window" "$prefix-closed.png" 'Launch Check' || return 1
  ! settings_phrase "$prefix-closed.png" "$right" 'Pocket compass' 11 >/dev/null
}

butler_file_breadcrumb() {
  local frame=$1 path=$2 crop='450x33+742+37'
  settings_phrase "$frame" "$crop" "${path##*/}" 11 >/dev/null || return 1
  if [[ "$path" == */* ]]; then
    local parent="${path%/*}"
    settings_phrase "$frame" "$crop" "${parent##*/}" 11 >/dev/null || return 1
  fi
}

file_line_revealed() {
  local frame=$1 path=$2 line=$3 phrase=$4 coords= x y first second actual band dy
  butler_file_breadcrumb "$frame" "$path" || return 1
  read -r first second _ <<<"$phrase"
  # sparse OCR loses contrast on broad windows with few lines. Scan
  # overlapping bands within the actual editor, not the explorer.
  for band in '280x150+742+80' '280x241+742+184' '280x241+742+388' '280x207+742+573'; do
    if coords=$(settings_phrase "$frame" "$band" "$first $second" 11); then break; fi
  done
  [[ -n "$coords" ]] || return 1
  read -r x y <<<"$coords"
  (( y >= 85 && y <= 760 )) || return 1
  # The explorer leaves 284px for text, so one logical line can use two
  # visual rows. Require its number and words in order across both.
  # An OCR bbox may include the insertion caret and move the band down a
  # few pixels, making the following row bleed into the wrapped line.
  for dy in 0 -3 3; do
    actual=$(
      "${transform[@]}" "$frame" -crop "280x49+742+$((y - 10 + dy))" +repage -resize 400% -colorspace gray png:- |
        tesseract stdin stdout --psm 6 2>/dev/null |
        tr '\n' ' ' | awk '{$1=$1; print}'
    ) || return 1
    actual=${actual,,}
    local wanted="$line ${phrase,,}"
    if [[ "$actual" == "$wanted" || "$actual" == "$wanted "* || "$actual" == "$wanted." || "$actual" == "$wanted. "* ]]; then return 0; fi
  done
  return 1
}

await_file_line_reveal() {
  local window=$1 frame=$2 path=$3 line=$4 phrase=$5 tick
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if file_line_revealed "$frame" "$path" "$line" "$phrase"; then return 0; fi
    sleep 0.4
  done
  printf 'Could not verify %s:%s in the live right pane
' "$path" "$line" >&2
  return 1
}

capture_native_content_search() {
  local window=$1 prefix="$out/butler-content-search" frame tick
  local input='398x36+386+87' results='518x121+370+130' right='390x190+857+45'
  local marker="$out/butler-content-search-unverified" wanted='hidden quartz'
  touch "$marker" || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+shift+f || return 1
  await_project_phrase "$window" "$prefix-open.png" "$input" 'Search project contents' 7 >/dev/null || return 1
  xdotool type --clearmodifiers "$wanted" || return 1
  frame="$prefix-result.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if palette_text "$frame" "$input" "$wanted" &&
       settings_phrase "$frame" "$results" 'src/search-notes.txt' 11 >/dev/null &&
       settings_phrase "$frame" "$results" "$wanted" 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  await_file_line_reveal "$window" "$prefix-opened.png" 'src/search-notes.txt' 64 'Hidden quartz marks the exact line' || return 1
  rm -f -- "$marker"
}

capture_native_file_tabs() {
  local window=$1 prefix="$out/butler-file-tabs" frame tick
  local input='488x40+386+84' results='516x132+369+133'
  local header='510x34+742+2' marker="$out/butler-file-tabs-unverified"
  touch "$marker" || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+p || return 1
  await_project_phrase "$window" "$prefix-picker.png" "$input" 'Search files' 7 >/dev/null || return 1
  xdotool type --clearmodifiers 'project-note' || return 1
  frame="$prefix-filtered.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if palette_text "$frame" "$input" 'project-note' &&
       settings_phrase "$frame" "$results" 'project-note.txt' 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  await_file_line_reveal "$window" "$prefix-two.png" 'src/project-note.txt' 1 'Pocket compass from the saved file' || return 1
  settings_phrase "$prefix-two.png" "$header" 'project-note.txt' 11 >/dev/null || return 1
  click_project_control "$window" "$prefix-switch.png" "$header" 'search-notes.txt' 11 || return 1
  await_file_line_reveal "$window" "$prefix-restored-line.png" 'src/search-notes.txt' 64 'Hidden quartz marks the exact line' || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 1260 20 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  await_file_line_reveal "$window" "$prefix-remaining.png" 'src/project-note.txt' 1 'Pocket compass from the saved file' || return 1
  ! settings_phrase "$prefix-remaining.png" "$header" 'search-notes.txt' 11 >/dev/null || return 1
  rm -f -- "$marker"
}

png_fixture_color_bounds() {
  local frame=$1
  # Bounding box of the fixture's exact solid interior, not the toolbar label.
  "${transform[@]}" "$frame" -crop '500x480+740+220' +repage -alpha off \
    -fill black +opaque '#B51D59' -fill white -opaque '#B51D59' \
    -trim -format '%wx%h' info:
}

capture_native_png_preview() {
  local window=$1 prefix="$out/butler-png-preview" frame tick
  local input='488x40+386+84' rows='516x140+369+130' toolbar='104x40+741+75'
  local marker="$out/butler-png-preview-unverified"
  touch "$marker" || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+p || return 1
  await_project_phrase "$window" "$prefix-picker.png" "$input" 'Search files' 7 >/dev/null || return 1
  xdotool type --clearmodifiers 'letterbox' || return 1
  frame="$prefix-filtered.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if palette_text "$frame" "$input" letterbox &&
       settings_phrase "$frame" "$rows" 'letterbox.png' 11 >/dev/null; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  frame="$prefix-fit.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if "${transform[@]}" "$frame" -crop "$toolbar" +repage -resize 400% -colorspace gray png:- |
         tesseract stdin stdout --psm 7 2>/dev/null | grep -qE '160[[:space:]]*[x×X][[:space:]]*96' &&
       [[ "$(png_fixture_color_bounds "$frame")" == '160x96' ]]; then
      break
    fi
    sleep 0.4
  done
  (( tick < 15 )) || return 1
  # Native 1280px fixture: 540px pane minus the 256px explorer;
  # the plus and Fit centers are x=934 and 966.
  xdotool windowfocus "$window" mousemove --window "$window" 934 99 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  await_text "$window" "$prefix-zoom.png" '125[[:space:]]*%' '63x33+861+85' || return 1
  [[ "$(png_fixture_color_bounds "$prefix-zoom.png")" == '200x120' ]] || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 966 99 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  await_text "$window" "$prefix-fitted-again.png" '100[[:space:]]*%' '63x33+861+85' || return 1
  [[ "$(png_fixture_color_bounds "$prefix-fitted-again.png")" == '160x96' ]] || return 1
  rm -f -- "$marker"
}

live_file_search_excerpt() {
  local file=$1 app=$2 expected=$3 row
  # The pinned layouts space the first matching excerpt differently.
  # Verify a complete single line with its logical number and exact words.
  if [[ "$app" == t3 ]]; then row='470x38+350+198'; else row='535x29+356+158'; fi
  local observed
  observed=$(
    "${transform[@]}" "$file" -crop "$row" +repage -resize 200% -colorspace gray png:- |
      tesseract stdin stdout --psm 7 2>/dev/null |
      awk '{$1=$1; print}'
  ) || return 1
  [[ "$observed" == "$expected" ]]
}

capture_native_large_copy() {
  local window=$1 runtime=$2 source="$2/project/src/beyond-limit.txt" tick
  local prefix="$out/butler-large-file-copy" marker="$out/butler-large-file-copy-unverified"
  touch "$marker" || return 1
  [[ "$runtime" == "$tmp/butler-file-preview" && -f "$source" && ! -L "$source" ]] || return 1
  (( $(wc -c <"$source") > 1048576 )) || return 1
  # Only in the isolated file fixture, and only after successful deep reveal.
  # The Full file header is in the data pane immediately above the hit; its
  # final button is the 24px Copy contents control, inset 12px on the right.
  await_project_phrase "$window" "$prefix-ready.png" '250x43+742+76' 'Full file' 11 >/dev/null || return 1
  butler_file_breadcrumb "$prefix-ready.png" 'src/beyond-limit.txt' || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 1000 96 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<12; tick++)); do
    if timeout 3s xclip -selection clipboard -out 2>/dev/null | cmp -s -- "$source" -; then
      "${capture[@]}" -window "$window" "$prefix.png" || return 1
      printf '%s\n' 'Real X11 Copy contents matched the entire disposable file, including bytes after 1 MiB.' >"$prefix-notes.txt" || return 1
      rm -f -- "$marker"
      return 0
    fi
    sleep 0.25
  done
  return 1
}

large_file_keyboard_row_visible() {
  local frame=$1 region=$2 line=$3 phrase=$4 observed
  butler_file_breadcrumb "$frame" src/beyond-limit.txt || return 1
  observed=$(
    "${transform[@]}" "$frame" -crop "$region" +repage -resize 350% -colorspace gray png:- |
      tesseract stdin stdout --psm 6 2>/dev/null
  ) || return 1
  # Both the gutter row and its unique sentinel must be visible together.
  grep -Eq "^[[:blank:]]*$line[[:blank:]]+$phrase[[:blank:]]*$" <<<"$observed"
}

capture_native_large_keyboard() {
  local window=$1 prefix="$out/butler-large-file-keyboard" frame tick
  local marker="$out/butler-large-file-keyboard-unverified"
  touch "$marker" || return 1
  "${capture[@]}" -window "$window" "$prefix-before.png" || return 1
  butler_file_breadcrumb "$prefix-before.png" src/beyond-limit.txt || return 1
  if large_file_keyboard_row_visible "$prefix-before.png" '280x300+742+110' 1 'Mercury starts here' ||
     large_file_keyboard_row_visible "$prefix-before.png" '280x235+742+565' 8257 'Neptune ends here'; then
    return 1
  fi
  # Click the isolated preview viewport to give it real keyboard focus.
  xdotool windowfocus "$window" mousemove --window "$window" 890 283 click 1 key --clearmodifiers End || return 1
  xdotool mousemove 1390 890 || return 1
  frame="$prefix-end.png"
  for ((tick=0; tick<18; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if large_file_keyboard_row_visible "$frame" '280x235+742+565' 8257 'Neptune ends here'; then break; fi
    sleep 0.3
  done
  (( tick < 18 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Home || return 1
  frame="$prefix-home.png"
  for ((tick=0; tick<18; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if large_file_keyboard_row_visible "$frame" '280x300+742+110' 1 'Mercury starts here'; then break; fi
    sleep 0.3
  done
  (( tick < 18 )) || return 1
  printf '%s\n' 'Actual focused X11 End and Home reveal the unique indexed final row and first row, respectively.'     >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

capture_large_file_search() {
  local window=$1 app=$2 runtime=${3:-} prefix="$out/$2-large-file-search" tick found=no reveal=no
  local marker="$out/$app-large-file-search-unverified"
  local prompt='Search project contents' input='310x29+385+89' result='550x250+363+123'
  # The current reference labels its real content search after the project;
  # Butler uses the explicit action label. Keep the query crop separated
  # from the search icon, which OCR can read as a leading underscore.
  if [[ "$app" == t3 ]]; then prompt='Search in Launch Check'; fi
  touch "$marker" || return 1
  if [[ "$app" == butler ]]; then
    touch "$out/butler-large-file-copy-unverified" "$out/butler-large-file-keyboard-unverified" || return 1
  fi
  xdotool windowfocus "$window" key --clearmodifiers Escape ctrl+shift+f || return 1
  await_project_phrase "$window" "$prefix-control-picker.png" '410x37+383+85' "$prompt" 7 >/dev/null || return 1
  xdotool type --clearmodifiers 'Amber control' || return 1
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-control.png" || return 1
    if palette_text "$prefix-control.png" "$input" 'Amber control' &&
       live_file_search_excerpt "$prefix-control.png" "$app" '1 Amber control inside the short source file'; then break; fi
    sleep 0.35
  done
  (( tick < 16 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers ctrl+a || return 1
  xdotool type --clearmodifiers 'Obsidian needle' || return 1
  local confirmed=no
  for ((tick=0; tick<24; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-deep-result.png" || return 1
    if palette_text "$prefix-deep-result.png" "$input" 'Obsidian needle'; then
      confirmed=yes
      if live_file_search_excerpt "$prefix-deep-result.png" "$app" '8193 Obsidian needle beyond' &&
         { settings_phrase "$prefix-deep-result.png" "$result" beyond-limit.txt 11 >/dev/null ||
           settings_phrase "$prefix-deep-result.png" "$result" src/beyond-limit.txt 11 >/dev/null; }; then
        found=yes
        break
      fi
    fi
    sleep 0.35
  done
  [[ "$confirmed" == yes ]] || return 1
  if [[ "$found" == yes ]]; then
    xdotool windowfocus "$window" key --clearmodifiers Return || return 1
    if await_file_line_reveal "$window" "$prefix-deep-preview.png" 'src/beyond-limit.txt' 8193 \
        'Obsidian needle beyond'; then
      reveal=yes
      if [[ "$app" == butler ]]; then
        if ! capture_native_large_copy "$window" "$runtime"; then
          echo 'Optional native full-file copy did not verify' >&2
        fi
        if ! capture_native_large_keyboard "$window"; then
          echo 'Optional native large-file keyboard route did not verify' >&2
        fi
      fi
    fi
  fi
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  printf 'control=observed\nlong_file_marker_byte_offset=1048576\nlong_file_logical_line=8193\nsearch_hit_observed=%s\nexact_preview_reveal_observed=%s\n' \
    "$found" "$reveal" >"$prefix-observations.txt" || return 1
  rm -f -- "$marker"
}

native_file_tree_src() {
  local file=$1 tree=$2 observed
  if settings_phrase "$file" "$tree" src 11; then return 0; fi
  # Sparse OCR conflates the tiny fixture's folder label with the icon.
  # Isolate only the exact text; separate checks still require both
  # descendants to disappear and project-note.txt to return after reopening.
  observed=$(
    "${transform[@]}" "$file" -crop '32x19+1062+124' +repage -resize 500% \
      -colorspace gray -bordercolor white -border 10 png:- |
      tesseract stdin stdout --psm 7 -c tessedit_char_whitelist=abcdefghijklmnopqrstuvwxyz 2>/dev/null |
      awk '{$1=$1; print}'
  ) || return 1
  if [[ "$observed" == src ]]; then printf '1078 133\n'; else return 1; fi
}

capture_native_file_tree_bulk() {
  local window=$1 prefix="$out/butler-file-tree-bulk" tick coords x y
  local marker="$out/butler-file-tree-bulk-unverified" tree='246x320+1030+115'
  touch "$marker" || return 1
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  await_project_phrase "$window" "$prefix-before.png" "$tree" examples 11 >/dev/null || return 1
  if settings_phrase "$prefix-before.png" "$tree" deep-token.txt 11 >/dev/null; then
    # A previously verified breadcrumb route may already have expanded
    # examples. Fold only that folder to establish the independent
    # negative state; keep the source root and other rows untouched.
    click_project_control "$window" "$prefix-prepare.png" "$tree" examples 11 || return 1
    for ((tick=0; tick<12; tick++)); do
      "${capture[@]}" -window "$window" "$prefix-before.png" || return 1
      if settings_phrase "$prefix-before.png" "$tree" examples 11 >/dev/null &&
         ! settings_phrase "$prefix-before.png" "$tree" deep-token.txt 11 >/dev/null; then break; fi
      sleep 0.32
    done
    (( tick < 12 )) || return 1
  fi
  xdotool windowfocus "$window" mousemove --window "$window" 1260 98 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  await_project_phrase "$window" "$prefix-expanded.png" "$tree" deep-token.txt 11 >/dev/null || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 1260 98 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-collapsed.png" || return 1
    if coords=$(native_file_tree_src "$prefix-collapsed.png" "$tree") &&
       ! settings_phrase "$prefix-collapsed.png" "$tree" deep-token.txt 11 >/dev/null &&
       ! settings_phrase "$prefix-collapsed.png" "$tree" project-note.txt 11 >/dev/null; then break; fi
    sleep 0.32
  done
  (( tick < 12 )) || return 1
  # Restore the initially open source folder for the separate clipboard probe.
  "${capture[@]}" -window "$window" "$prefix-reopen.png" || return 1
  coords=$(native_file_tree_src "$prefix-reopen.png" "$tree") || return 1
  read -r x y <<<"$coords"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  await_project_phrase "$window" "$prefix-restored.png" "$tree" project-note.txt 11 >/dev/null || return 1
  printf '%s\n' 'Verified real indexed descendant appears on Expand all, disappears on Collapse all, and the original folder can reopen.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

capture_native_file_mention() {
  local window=$1 prefix="$out/butler-file-mention" coords x y tick
  local marker="$out/butler-file-mention-unverified"
  local tree='249x300+1029+117' menu
  touch "$marker" || return 1
  xdotool windowfocus "$window" key --clearmodifiers Escape || return 1
  for ((tick=0; tick<12; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-tree.png" || return 1
    if coords=$(settings_phrase "$prefix-tree.png" "$tree" project-note.txt 11); then break; fi
    sleep 0.25
  done
  (( tick < 12 )) || return 1
  read -r x y <<<"$coords"
  (( y >= 117 && y <= 416 )) || return 1
  menu="260x89+1010+$((y - 6))"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 3 || return 1
  xdotool mousemove 1390 890 || return 1
  await_project_phrase "$window" "$prefix-menu.png" "$menu" 'Copy mention' 11 >/dev/null || return 1
  settings_phrase "$prefix-menu.png" "$menu" 'Add to chat' 11 >/dev/null || return 1
  click_project_control "$window" "$prefix-copy.png" "$menu" 'Copy mention' 11 || return 1
  # Read only the isolated CI display's clipboard. Exact transfer bytes are
  # stronger proof than OCR of a Markdown string pasted into a clipped textbox.
  local expected='[project-note.txt](src/project-note.txt)'
  for ((tick=0; tick<12; tick++)); do
    if timeout 3s xclip -selection clipboard -out 2>/dev/null |
       cmp -s - <(printf '%s' "$expected"); then
      printf '%s\n' 'Verified X11 right-click, explicit Copy mention, and exact clipboard bytes for the anchored workspace-relative mention.' >"$prefix-notes.txt" || return 1
      rm -f -- "$marker"
      return 0
    fi
    sleep 0.25
  done
  return 1
}

capture_media_file() {
  local window=$1 file=$2 name=$3 prefix=$4 tick
  local input='488x40+386+84' rows='516x140+369+130'
  xdotool windowfocus "$window" key --clearmodifiers Escape ctrl+p || return 1
  await_project_phrase "$window" "$prefix-picker.png" "$input" 'Search files' 7 >/dev/null || return 1
  xdotool type --clearmodifiers "$name" || return 1
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-filtered.png" || return 1
    # Native OCR occasionally detects the visible hyphen as a word gap.
    # The exact file leaf is still required independently from the full query.
    if { palette_text "$prefix-filtered.png" "$input" "$name" ||
         palette_text "$prefix-filtered.png" "$input" "${name//-/ }"; } &&
       settings_phrase "$prefix-filtered.png" "$rows" "$file" 11 >/dev/null; then break; fi
    sleep 0.35
  done
  (( tick < 15 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
}

file_markdown_fixture_visible() {
  local frame=$1 mode=$2 raw
  # Use the content pane only, not the tab, breadcrumb, or search results.
  raw=$(
    "${transform[@]}" "$frame" -crop '270x292+746+76' +repage -resize 300% -colorspace gray png:- |
      tesseract stdin stdout --psm 6 2>/dev/null |
      tr -s '[:blank:]' ' '
  ) || return 1
  grep -qiE 'Plain[[:space:]]+heading' <<<"$raw" &&
    grep -qiE 'Second[[:space:]]+block' <<<"$raw" || return 1
  if [[ "$mode" == source ]]; then
    grep -qi 'Topazine' <<<"$raw" && ! grep -qiE 'Soft[[:blank:]]+line[[:blank:]]+joins' <<<"$raw"
  else
    grep -qiE '^[[:blank:]]*Soft[[:blank:]]+line[[:blank:]]+joins\.' <<<"$raw" &&
      ! grep -qi 'Topazine' <<<"$raw"
  fi
}

request_reference_file_style() {
  local phase=$1 tick marker
  [[ "${CAPTURE_PROFILE:-}" == t3-file-preview && -n "${ready:-}" ]] || return 0
  case "$phase" in
    prose|nested|table|tableMenu|code|alert|fileChip|fileReveal|breadcrumbMenu) ;;
    *) return 1 ;;
  esac
  # Exact sizes are supplementary evidence from the same live reference
  # window. Do not change focus or navigation and never substitute them
  # for the independent native X11 screenshot checks.
  marker="$out/t3-file-style-$phase-unverified"
  touch "$marker" || return 0
  : >"$ready.style-$phase" || return 0
  for ((tick=0; tick<12; tick++)); do
    if [[ -e "$ready.style-$phase.done" ]]; then
      rm -f -- "$marker"
      return 0
    fi
    sleep 0.06
  done
  rm -f -- "$ready.style-$phase"
  return 0
}

capture_native_file_markdown() {
  local window=$1 prefix="$out/$2-file-markdown" tick
  local marker="$out/$2-file-markdown-unverified" header='280x31+743+38'
  touch "$marker" "$out/$2-file-markdown-clipboard-unverified" \
    "$out/$2-file-markdown-clipboard-html-unverified" "$out/$2-file-markdown-task-unverified" \
    "$out/$2-file-markdown-nested-unverified" "$out/$2-file-markdown-table-unverified" \
    "$out/$2-file-markdown-table-menu-unverified" "$out/$2-file-markdown-table-keyboard-unverified" \
    "$out/$2-file-markdown-table-feedback-unverified" "$out/$2-file-markdown-table-selection-unverified" "$out/$2-file-markdown-link-unverified" \
    "$out/$2-file-markdown-inline-code-unverified" "$out/$2-file-markdown-code-link-unverified" \
    "$out/$2-file-markdown-alert-unverified" "$out/$2-file-markdown-table-multirow-unverified" || return 1
  capture_media_file "$window" prose.md prose "$prefix" || return 1
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-source.png" || return 1
    if settings_phrase "$prefix-source.png" "$header" prose.md 11 >/dev/null &&
       file_markdown_fixture_visible "$prefix-source.png" source; then break; fi
    sleep 0.3
  done
  (( tick < 16 )) || return 1
  # Raw breadcrumb: preview comes immediately before wrap and explorer in
  # both fixed 1280px fixture toolbars. Rendered state removes the wrap slot.
  xdotool windowfocus "$window" mousemove --window "$window" 1182 54 click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-rendered.png" || return 1
    if settings_phrase "$prefix-rendered.png" "$header" prose.md 11 >/dev/null &&
       file_markdown_fixture_visible "$prefix-rendered.png" rendered; then break; fi
    sleep 0.3
  done
  (( tick < 16 )) || return 1
  request_reference_file_style prose
  printf 'Verified fresh source, rendered heading and paragraphs, folded soft break, and hidden frontmatter for the same fixture file.\n' \
    >"$prefix-notes.txt" || return 1
  rm -f -- "$marker" || return 1
  if ! capture_native_file_markdown_clipboard "$window" "$2"; then
    echo "Optional $2 rendered file clipboard did not match expected document bytes" >&2
  fi
  if ! capture_native_file_markdown_task "$window" "$2" "$3"; then
    echo "Optional $2 Markdown task checkbox did not verify pointer, keyboard and disk bytes" >&2
  fi
  if ! capture_native_file_markdown_nested "$window" "$2" "$3"; then
    echo "Optional $2 nested Markdown pane did not verify its indentation" >&2
  fi
  if capture_native_file_markdown_table "$window" "$2" "$3"; then
    if capture_native_file_markdown_table_menu "$window" "$2" "$3"; then
      if ! capture_native_file_markdown_table_keyboard "$window" "$2"; then
        echo "Optional $2 table menu keyboard focus or copy did not verify" >&2
      fi
    else
      echo "Optional $2 table menu did not verify both actual clipboard payloads" >&2
    fi
  else
    echo "Optional $2 Markdown table pane did not verify" >&2
  fi
  if capture_native_markdown_table_selection "$window" "$2" "$3"; then
    if ! capture_native_markdown_table_multirow "$window" "$2" "$3"; then
      echo "Optional $2 multi-row selection did not capture both live table rows" >&2
    fi
  else
    echo "Optional $2 cross-cell selection did not capture both live table cells" >&2
  fi
  if ! capture_native_markdown_inline_code "$window" "$2" "$3"; then
    echo "Optional $2 plain inline code did not verify both clipboard flavors" >&2
  fi
  if ! capture_native_markdown_alert "$window" "$2" "$3"; then
    echo "Optional $2 Markdown alerts did not verify both rendered labels and original markers" >&2
  fi
  if ! capture_native_markdown_file_link "$window" "$2" "$3"; then
    echo "Optional $2 Markdown file link did not verify its exact line reveal" >&2
  fi
  if ! capture_native_markdown_file_link "$window" "$2" "$3" implicit; then
    echo "Optional $2 implicit code link did not verify its authored copy and exact line" >&2
  fi
}

capture_native_file_markdown_clipboard() {
  local window=$1 coords x y tick prefix="$out/$2-file-markdown"
  local marker="$out/$2-file-markdown-clipboard-unverified"
  local rendered="$prefix-rendered.png" clipboard="$prefix-clipboard.txt"
  local expected=$'# Plain heading\n\nSoft\r\nline joins.\n\nSecond block.'
  coords=$(settings_phrase "$rendered" '270x200+746+76' 'Soft line joins' 11) || return 1
  read -r x y <<<"$coords"
  (( x >= 746 && x <= 1016 && y >= 76 && y <= 276 )) || return 1
  # Only the disposable native display is involved. Verify this action
  # changed its clipboard, not merely a stale value left by another stage.
  if timeout 3s xclip -selection clipboard -out 2>/dev/null |
     cmp -s - <(printf '%s' "$expected"); then return 1; fi
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 \
    key --clearmodifiers ctrl+a ctrl+c || return 1
  for ((tick=0; tick<10; tick++)); do
    if timeout 3s xclip -selection clipboard -out >"$clipboard" 2>/dev/null &&
       cmp -s -- "$clipboard" <(printf '%s' "$expected"); then
      printf '%s\n' 'Exact rendered Markdown serialization with heading marker, authored CRLF soft break, and no YAML or page chrome.' \
        >"$prefix-clipboard-notes.txt" || return 1
      rm -f -- "$marker" || return 1
      if capture_native_markdown_html "$prefix"; then
        rm -f -- "$out/$2-file-markdown-clipboard-html-unverified" || return 1
      else
        echo "Optional $2 rendered file HTML clipboard flavor did not verify" >&2
      fi
      return 0
    fi
    sleep 0.3
  done
  return 1
}

capture_native_markdown_html() {
  local prefix=$1 file="$1-clipboard.html"
  timeout 3s xclip -selection clipboard -target text/html -out >"$file" 2>/dev/null || return 1
  python3 - "$file" <<'PYTHON' || return 1
from html.parser import HTMLParser
from pathlib import Path
import re
import sys

class ClipboardFragment(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.stack = []
        self.blocks = []
    def handle_starttag(self, tag, attrs):
        if tag in ("h1", "p"):
            self.stack.append([tag, ""])
    def handle_data(self, value):
        if self.stack:
            self.stack[-1][1] += value
    def handle_endtag(self, tag):
        if self.stack and self.stack[-1][0] == tag:
            name, value = self.stack.pop()
            self.blocks.append((name, re.sub(r"\s+", " ", value).strip()))

source = Path(sys.argv[1]).read_bytes().decode("utf-8")
assert "Topazine" not in source
fragment = ClipboardFragment()
fragment.feed(source)
assert fragment.blocks == [
    ("h1", "Plain heading"), ("p", "Soft line joins."), ("p", "Second block.")
], fragment.blocks
PYTHON
  printf '%s\n' 'Native text/html contains the same heading and paragraphs, without frontmatter or page chrome.' \
    >"$prefix-clipboard-html-notes.txt"
}

capture_native_file_markdown_task() {
  local window=$1 app=$2 root=$3 prefix="$out/$2-file-markdown-task" coords x y tick
  local marker="$out/$2-file-markdown-task-unverified"
  local file="$root/src/taskcase.md" before="$prefix-before.txt" checked="$prefix-checked.txt"
  if [[ "$app" == t3 ]]; then
    [[ "$root" == /tmp/t3-launch-check-workspace ]] || return 1
  else
    [[ "$root" == "$tmp/butler-file-preview/project" ]] || return 1
  fi
  [[ -f "$file" && ! -L "$file" ]] || return 1
  cp -- "$file" "$before" || return 1
  python3 - "$before" "$checked" <<'PYTHON' || return 1
import pathlib
import sys
source = pathlib.Path(sys.argv[1]).read_bytes()
assert source.startswith(b"\xef\xbb\xbf---\r\n")
assert source.endswith(b"- [ ] Painted task\r\n")
assert source.count(b"[ ]") == 1
pathlib.Path(sys.argv[2]).write_bytes(source.replace(b"[ ]", b"[x]", 1))
PYTHON
  capture_media_file "$window" taskcase.md taskcase "$prefix" || return 1
  coords=
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-open.png" || return 1
    if settings_phrase "$prefix-open.png" '280x31+743+38' taskcase.md 11 >/dev/null &&
       coords=$(settings_phrase "$prefix-open.png" '270x85+746+76' 'Painted task' 11) &&
       ! settings_phrase "$prefix-open.png" '270x85+746+76' 'note' 11 >/dev/null; then break; fi
    sleep 0.3
  done
  (( tick < 15 )) && [[ -n "$coords" ]] || return 1
  read -r x y <<<"$coords"
  (( x >= 770 && x <= 980 && y >= 92 && y <= 145 )) || return 1
  cmp -s -- "$before" "$file" || return 1
  # Both panes start at 740 px in this isolated fixture, with 24 px Markdown
  # inset. The 13 px checkbox occupies the beginning of the task's visual row.
  xdotool windowfocus "$window" mousemove --window "$window" 770 "$y" click 1 || return 1
  for ((tick=0; tick<18; tick++)); do
    if cmp -s -- "$checked" "$file"; then break; fi
    sleep 0.25
  done
  (( tick < 18 )) || return 1
  "${capture[@]}" -window "$window" "$prefix-checked.png" || return 1
  xdotool windowfocus "$window" key --clearmodifiers space || return 1
  for ((tick=0; tick<18; tick++)); do
    if cmp -s -- "$before" "$file"; then break; fi
    sleep 0.25
  done
  (( tick < 18 )) || return 1
  "${capture[@]}" -window "$window" "$prefix-restored.png" || return 1
  printf '%s\n' 'Pointer and focused Space toggled only the marker and restored every original byte, including BOM and CRLF.' \
    >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

capture_native_file_markdown_nested() {
  local window=$1 app=$2 root=$3 prefix="$out/$2-file-markdown-nested" tick parent child leaf x1 y1 x2 y2 x3 y3
  local file="$root/src/nested-layout.md" pane='270x330+746+76'
  local marker="$out/$2-file-markdown-nested-unverified"
  if [[ "$app" == t3 ]]; then
    [[ "$root" == /tmp/t3-launch-check-workspace ]] || return 1
  else
    [[ "$root" == "$tmp/butler-file-preview/project" ]] || return 1
  fi
  [[ -f "$file" && ! -L "$file" ]] || return 1
  sha256sum "$file" | cut -d' ' -f1 >"$prefix-source.sha256" || return 1
  capture_media_file "$window" nested-layout.md nested-layout "$prefix" || return 1
  for ((tick=0; tick<18; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-open.png" || return 1
    if settings_phrase "$prefix-open.png" '280x31+743+38' nested-layout.md 11 >/dev/null &&
       parent=$(settings_phrase "$prefix-open.png" "$pane" 'Parent maple' 11) &&
       child=$(settings_phrase "$prefix-open.png" "$pane" 'Child cedar' 11) &&
       leaf=$(settings_phrase "$prefix-open.png" "$pane" 'Leaf birch' 11) &&
       settings_phrase "$prefix-open.png" "$pane" 'Next task' 11 >/dev/null; then
      read -r x1 y1 <<<"$parent"
      read -r x2 y2 <<<"$child"
      read -r x3 y3 <<<"$leaf"
      # Phrase centers vary with glyph widths, so require a meaningful
      # increasing inset at each level rather than comparing OCR box centers.
      if (( x2 - x1 >= 8 && x3 - x2 >= 8 && y1 < y2 && y2 < y3 )); then break; fi
    fi
    sleep 0.35
  done
  (( tick < 18 )) || return 1
  request_reference_file_style nested
  [[ "$(sha256sum "$file" | cut -d' ' -f1)" == "$(cat "$prefix-source.sha256")" ]] || return 1
  printf '%s\n' 'Rendered the three actual nested ordered levels with increasing native indentation and visible task content; fixture bytes unchanged.' \
    >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

capture_native_file_markdown_table() {
  local window=$1 app=$2 root=$3 prefix="$out/$2-file-markdown-table" tick
  local file="$root/src/table-layout.md" pane='270x275+746+76'
  local marker="$out/$2-file-markdown-table-unverified" route count maple cedar x1 y1 x2 y2 x3 y3 x4 y4
  if [[ "$app" == t3 ]]; then
    [[ "$root" == /tmp/t3-launch-check-workspace ]] || return 1
  else
    [[ "$root" == "$tmp/butler-file-preview/project" ]] || return 1
  fi
  [[ -f "$file" && ! -L "$file" ]] || return 1
  sha256sum "$file" | cut -d' ' -f1 >"$prefix-source.sha256" || return 1
  capture_media_file "$window" table-layout.md table-layout "$prefix" || return 1
  for ((tick=0; tick<18; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-open.png" || return 1
    if settings_phrase "$prefix-open.png" '280x31+743+38' table-layout.md 11 >/dev/null &&
       route=$(settings_phrase "$prefix-open.png" "$pane" Route 11) &&
       count=$(settings_phrase "$prefix-open.png" "$pane" Count 11) &&
       maple=$(settings_phrase "$prefix-open.png" "$pane" Maple 11) &&
       cedar=$(settings_phrase "$prefix-open.png" "$pane" Cedar 11); then
      read -r x1 y1 <<<"$route"
      read -r x2 y2 <<<"$count"
      read -r x3 y3 <<<"$maple"
      read -r x4 y4 <<<"$cedar"
      if (( x2 - x1 >= 65 && y2 - y1 >= -4 && y2 - y1 <= 4 && y1 < y3 && y3 < y4 )); then break; fi
    fi
    sleep 0.35
  done
  (( tick < 18 )) || return 1
  request_reference_file_style table
  [[ "$(sha256sum "$file" | cut -d' ' -f1)" == "$(cat "$prefix-source.sha256")" ]] || return 1
  printf '%s\n' 'The rendered table uses two distinct header columns on one visual row, with the two data rows visible below; source bytes unchanged.'     >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

capture_native_file_markdown_table_menu() {
  local window=$1 app=$2 root=$3 prefix="$out/$2-file-markdown-table"
  local file="$root/src/table-layout.md" cedar x y tick format choice coords option_x option_y
  local marker="$prefix-menu-unverified"
  if [[ "$app" == t3 ]]; then
    [[ "$root" == /tmp/t3-launch-check-workspace ]] || return 1
  else
    [[ "$root" == "$tmp/butler-file-preview/project" ]] || return 1
  fi
  [[ -f "$file" && ! -L "$file" ]] || return 1
  cedar=$(settings_phrase "$prefix-open.png" '270x275+746+76' Cedar 11) || return 1
  read -r x y <<<"$cedar"
  # A 24px icon button follows the last bordered row by 2px. Find the final
  # row in each live frame rather than silently relying on a fixed y-offset.
  (( x >= 760 && x <= 850 && y >= 130 && y <= 275 )) || return 1
  y=$((y + 34))
  for format in markdown csv; do
    if [[ "$format" == markdown ]]; then choice='Copy as Markdown'; else choice='Copy as CSV'; fi
    xdotool windowfocus "$window" mousemove --window "$window" 990 "$y" click 1 || return 1
    for ((tick=0; tick<14; tick++)); do
      "${capture[@]}" -window "$window" "$prefix-menu-$format.png" || return 1
      if settings_phrase "$prefix-menu-$format.png" '314x164+711+180' 'Copy as Markdown' 11 >/dev/null &&
         settings_phrase "$prefix-menu-$format.png" '314x164+711+180' 'Copy as CSV' 11 >/dev/null &&
         coords=$(settings_phrase "$prefix-menu-$format.png" '314x164+711+180' "$choice" 11); then break; fi
      sleep 0.22
    done
    (( tick < 14 )) || return 1
    if [[ "$format" == markdown ]]; then request_reference_file_style tableMenu; fi
    read -r option_x option_y <<<"$coords"
    xdotool mousemove --window "$window" "$option_x" "$option_y" click 1 || return 1
    for ((tick=0; tick<12; tick++)); do
      timeout 3s xclip -selection clipboard -out >"$prefix-menu-$format.txt" 2>/dev/null || true
      if [[ "$format" == markdown ]]; then
        if printf '%s' $'| Route | Count |\n| --- | ---: |\n| **Maple** | 12 |\n| Cedar | 3 |' |
           cmp -s -- "$prefix-menu-$format.txt" -; then break; fi
      elif printf '%s' $'Route,Count\nMaple,12\nCedar,3' |
           cmp -s -- "$prefix-menu-$format.txt" -; then
        break
      fi
      sleep 0.2
    done
    (( tick < 12 )) || return 1
  done
  [[ "$(sha256sum "$file" | cut -d' ' -f1)" == "$(cat "$prefix-source.sha256")" ]] || return 1
  printf '%s\n' 'Both displayed Copy table menu choices copied the exact native fixture bytes; original source unchanged.' >"$prefix-menu-notes.txt" || return 1
  rm -f -- "$marker"
}

capture_native_file_markdown_table_keyboard() {
  local window=$1 prefix="$out/$2-file-markdown-table" coords x y tick
  local marker="$prefix-keyboard-unverified" frame="$prefix-keyboard-open.png"
  local copy="$prefix-keyboard-clipboard.txt" target="$prefix-menu-markdown.txt"
  coords=$(settings_phrase "$prefix-open.png" '270x275+746+76' Cedar 11) || return 1
  read -r x y <<<"$coords"
  (( x >= 760 && x <= 850 && y >= 130 && y <= 275 )) || return 1
  [[ -f "$target" ]] || return 1
  # CSV was just copied by a different route. This keyboard action must
  # replace it with Markdown rather than observing a stale clipboard value.
  if timeout 3s xclip -selection clipboard -out 2>/dev/null | cmp -s -- "$target" -; then return 1; fi
  xdotool windowfocus "$window" mousemove --window "$window" 990 "$((y + 34))" click 1 || return 1
  sleep 0.35
  xdotool key --clearmodifiers Escape Down || return 1
  for ((tick=0; tick<14; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if settings_phrase "$frame" '314x164+711+180' 'Copy as Markdown' 11 >/dev/null &&
       settings_phrase "$frame" '314x164+711+180' 'Copy as CSV' 11 >/dev/null; then break; fi
    sleep 0.22
  done
  (( tick < 14 )) || return 1
  # Start the hover from outside the trigger. A keyboard selection may
  # replace the icon while the pointer is over it, which is not a new enter.
  xdotool mousemove 1390 890 || return 1
  xdotool key --clearmodifiers End Home Return || return 1
  for ((tick=0; tick<12; tick++)); do
    if timeout 3s xclip -selection clipboard -out >"$copy" 2>/dev/null && cmp -s -- "$target" "$copy"; then break; fi
    sleep 0.2
  done
  (( tick < 12 )) || return 1
  printf '%s\n' 'Escape restored anchor focus; Down reopened the popup and End/Home/Return copied exact Markdown.' >"$prefix-keyboard-notes.txt" || return 1
  rm -f -- "$marker" || return 1
  if ! capture_native_file_markdown_table_feedback "$window" "$2" "$((y + 34))"; then
    echo "Optional $2 table copy hover feedback did not verify" >&2
  fi
}

capture_native_file_markdown_table_feedback() {
  local window=$1 prefix="$out/$2-file-markdown-table" y=$3 tick
  local marker="$prefix-feedback-unverified" capture_rect='314x156+711+136'
  xdotool mousemove --window "$window" 990 "$y" || return 1
  # Tooltip hover delay is 600ms; the successful clipboard state lasts 1200ms.
  sleep 0.68
  "${capture[@]}" -window "$window" "$prefix-copied-tooltip.png" || return 1
  settings_phrase "$prefix-copied-tooltip.png" "$capture_rect" Copied 11 >/dev/null || return 1
  xdotool mousemove 1390 890 || return 1
  sleep 0.65
  xdotool mousemove --window "$window" 990 "$y" || return 1
  for ((tick=0; tick<8; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-copy-table-tooltip.png" || return 1
    if settings_phrase "$prefix-copy-table-tooltip.png" "$capture_rect" 'Copy table' 11 >/dev/null; then break; fi
    sleep 0.16
  done
  (( tick < 8 )) || return 1
  xdotool mousemove 1390 890 || return 1
  rm -f -- "$marker"
}

markdown_table_word_bounds() {
  local frame=$1 word=$2
  "${transform[@]}" "$frame" -crop '270x236+746+76' +repage -resize 300% -colorspace gray png:- |
    tesseract stdin stdout --psm 11 tsv 2>/dev/null |
    awk -v word="$word" 'tolower($12) == tolower(word) && $1 == 5 {
      printf "%d %d %d %d\n", 746+$7/3, 76+$8/3, $9/3, $10/3; exit
    }'
}

capture_native_markdown_table_selection() {
  local window=$1 app=$2 root=$3 prefix="$out/$2-file-markdown-table-selection"
  local marker="$out/$2-file-markdown-table-selection-unverified"
  local file="$root/src/table-selection.md" tick alpha beta x1 y1 w1 h1 x2 y2 w2 h2 start end
  if [[ "$app" == t3 ]]; then
    [[ "$root" == /tmp/t3-launch-check-workspace ]] || return 1
  else
    [[ "$root" == "$tmp/butler-file-preview/project" ]] || return 1
  fi
  [[ -f "$file" && ! -L "$file" ]] || return 1
  sha256sum "$file" | cut -d' ' -f1 >"$prefix-source.sha256" || return 1
  capture_media_file "$window" table-selection.md table-selection "$prefix" || return 1
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-before.png" || return 1
    alpha=$(markdown_table_word_bounds "$prefix-before.png" Alpha) || return 1
    beta=$(markdown_table_word_bounds "$prefix-before.png" Beta) || return 1
    if [[ -n "$alpha" && -n "$beta" ]] &&
       settings_phrase "$prefix-before.png" '280x31+743+38' table-selection.md 11 >/dev/null; then
      read -r x1 y1 w1 h1 <<<"$alpha"
      read -r x2 y2 w2 h2 <<<"$beta"
      if (( x2 - x1 >= 60 && y2 - y1 >= -4 && y2 - y1 <= 4 && w1 >= 15 && w2 >= 15 )); then break; fi
    fi
    sleep 0.35
  done
  (( tick < 16 )) || return 1
  start=$((x1 + w1 * 2 / 5)); end=$((x2 + w2 / 2))
  xdotool windowfocus "$window" mousemove --window "$window" "$start" "$((y1 + h1 / 2))" mousedown 1 || return 1
  xdotool mousemove --window "$window" "$((start + 8))" "$((y1 + h1 / 2))" || return 1
  sleep 0.1
  xdotool mousemove --window "$window" "$end" "$((y2 + h2 / 2))" || return 1
  sleep 0.1
  xdotool mouseup 1 key --clearmodifiers ctrl+c || return 1
  "${capture[@]}" -window "$window" "$prefix-selected.png" || return 1
  timeout 3s xclip -selection clipboard -out >"$prefix.txt" 2>/dev/null || return 1
  timeout 3s xclip -selection clipboard -target text/html -out >"$prefix.html" 2>/dev/null || return 1
  python3 - "$prefix.txt" "$prefix.html" >"$prefix-observations.json" <<'PYTHON' || return 1
import json
import pathlib
import re
import sys
text, html = (pathlib.Path(filename).read_bytes().decode("utf-8") for filename in sys.argv[1:])
assert text == "phaBe", repr(text)
assert "<td>pha</td>" in html and "text-align: right;" in html and ">Be</td>" in html, repr(html)
assert not re.search(r"<(?:table|thead|tbody|tr)[\s>]", html, re.I), repr(html)
print(json.dumps({"raw_selection": text, "markdown_separator": False, "html_table_wrapper": False}))
PYTHON
  [[ "$(sha256sum "$file" | cut -d' ' -f1)" == "$(cat "$prefix-source.sha256")" ]] || return 1
  rm -f -- "$marker"
}

capture_native_markdown_table_multirow() {
  local window=$1 app=$2 root=$3 prefix="$out/$2-file-markdown-table-multirow"
  local file="$root/src/table-selection.md" marker="$prefix-unverified"
  local frame="$out/$2-file-markdown-table-selection-before.png" alpha delta x1 y1 w1 h1 x2 y2 w2 h2 clear cx cy
  if [[ "$app" == t3 ]]; then
    [[ "$root" == /tmp/t3-launch-check-workspace ]] || return 1
  else
    [[ "$root" == "$tmp/butler-file-preview/project" ]] || return 1
  fi
  [[ -f "$file" && ! -L "$file" ]] || return 1
  sha256sum "$file" | cut -d' ' -f1 >"$prefix-source.sha256" || return 1
  alpha=$(markdown_table_word_bounds "$frame" Alpha) || return 1
  delta=$(markdown_table_word_bounds "$frame" Delta) || return 1
  [[ -n "$alpha" && -n "$delta" ]] || return 1
  read -r x1 y1 w1 h1 <<<"$alpha"
  read -r x2 y2 w2 h2 <<<"$delta"
  (( x2 - x1 >= 65 && y2 - y1 >= 20 && w1 >= 15 && w2 >= 15 )) || return 1
  local start=$((x1 + w1 * 2 / 5)) end=$((x2 + w2 / 2))
  # The previous control selected part of Alpha. Chromium drags that
  # selection as content if the new mousedown lands inside it.
  clear=$(settings_phrase "$frame" '270x220+746+76' irrelevant 11) || return 1
  read -r cx cy <<<"$clear"
  (( cy > y2 + h2 )) || return 1
  xdotool windowfocus "$window" mousemove --window "$window" "$cx" "$cy" click 1 || return 1
  printf '%s' 'multirow clipboard detection sentinel' | xclip -selection clipboard -in || return 1
  sleep 0.35
  xdotool windowfocus "$window" mousemove --window "$window" "$start" "$((y1 + h1 / 2))" mousedown 1 || return 1
  xdotool mousemove --window "$window" "$((start + 8))" "$((y1 + h1 / 2))" || return 1
  sleep 0.1
  xdotool mousemove --window "$window" "$end" "$((y2 + h2 / 2))" || return 1
  sleep 0.1
  xdotool mouseup 1 key --clearmodifiers ctrl+c || return 1
  "${capture[@]}" -window "$window" "$prefix-selected.png" || return 1
  timeout 3s xclip -selection clipboard -out >"$prefix.txt" 2>/dev/null || return 1
  timeout 3s xclip -selection clipboard -target text/html -out >"$prefix.html" 2>/dev/null || return 1
  python3 - "$prefix.txt" "$prefix.html" >"$prefix-observations.json" <<'PYTHON' || return 1
import json
from pathlib import Path
import re
import sys
text, html = (Path(p).read_bytes().decode("utf-8") for p in sys.argv[1:])
assert re.search(r"pha.*Beta.*Gamma.*De", text, re.S), repr(text)
assert len(re.findall(r"<tr[\s>]", html, re.I)) == 2, repr(html)
print(json.dumps({"raw_selection":text, "table_wrapper":bool(re.search(r"<table[\s>]",html,re.I)),
                  "body_wrapper":bool(re.search(r"<tbody[\s>]",html,re.I)),
                  "heading_wrapper":bool(re.search(r"<thead[\s>]",html,re.I))}))
PYTHON
  [[ "$(sha256sum "$file" | cut -d' ' -f1)" == "$(cat "$prefix-source.sha256")" ]] || return 1
  rm -f -- "$marker"
}

capture_native_markdown_inline_code() {
  local window=$1 app=$2 root=$3 prefix="$out/$2-file-markdown-inline-code"
  local file="$root/src/inline-style.md" marker="$prefix-unverified" tick coords x y
  local expected='Run `cargo test` with ``a`b``.'
  if [[ "$app" == t3 ]]; then
    [[ "$root" == /tmp/t3-launch-check-workspace ]] || return 1
  else
    [[ "$root" == "$tmp/butler-file-preview/project" ]] || return 1
  fi
  [[ -f "$file" && ! -L "$file" ]] || return 1
  sha256sum "$file" | cut -d' ' -f1 >"$prefix-source.sha256" || return 1
  capture_media_file "$window" inline-style.md inline-style "$prefix" || return 1
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-rendered.png" || return 1
    if settings_phrase "$prefix-rendered.png" '280x31+743+38' inline-style.md 11 >/dev/null &&
       coords=$(settings_phrase "$prefix-rendered.png" '270x155+746+76' Run 11); then break; fi
    sleep 0.35
  done
  (( tick < 16 )) || return 1
  request_reference_file_style code
  read -r x y <<<"$coords"
  (( x >= 746 && x <= 1016 && y >= 76 && y <= 231 )) || return 1
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 \
    key --clearmodifiers ctrl+a ctrl+c || return 1
  for ((tick=0; tick<10; tick++)); do
    if timeout 3s xclip -selection clipboard -out >"$prefix-clipboard.txt" 2>/dev/null &&
       cmp -s -- "$prefix-clipboard.txt" <(printf '%s' "$expected"); then break; fi
    sleep 0.25
  done
  (( tick < 10 )) || return 1
  timeout 3s xclip -selection clipboard -target text/html -out >"$prefix-clipboard.html" 2>/dev/null || return 1
  python3 - "$prefix-clipboard.html" <<'PYTHON' || return 1
from html.parser import HTMLParser
from pathlib import Path
import sys

class Codes(HTMLParser):
    active = False
    def __init__(self):
        super().__init__()
        self.values = []
    def handle_starttag(self, tag, attrs):
        if tag == "code":
            self.active = True
            self.values.append("")
    def handle_endtag(self, tag):
        if tag == "code":
            self.active = False
    def handle_data(self, data):
        if self.active:
            self.values[-1] += data

parser = Codes()
parser.feed(Path(sys.argv[1]).read_text())
assert parser.values == ["cargo test", "a`b"], parser.values
PYTHON
  [[ "$(sha256sum "$file" | cut -d' ' -f1)" == "$(cat "$prefix-source.sha256")" ]] || return 1
  printf '%s\n' 'Copied complete rendered Markdown and two actual HTML code elements; original source unchanged.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

capture_native_markdown_alert() {
  local window=$1 app=$2 root=$3 prefix="$out/$2-file-markdown-alert"
  local file="$root/src/callout-tone.md" pane='270x295+746+76' tick coords x y
  local marker="$prefix-unverified" expected=$'Before the alerts.\n\n> [!NOTE]\n> Quartz envelope.\n\n> [!WARNING]\n> Amber transit.'
  if [[ "$app" == t3 ]]; then
    [[ "$root" == /tmp/t3-launch-check-workspace ]] || return 1
  else
    [[ "$root" == "$tmp/butler-file-preview/project" ]] || return 1
  fi
  [[ -f "$file" && ! -L "$file" ]] || return 1
  sha256sum "$file" | cut -d' ' -f1 >"$prefix-source.sha256" || return 1
  capture_media_file "$window" callout-tone.md callout-tone "$prefix" || return 1
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-rendered.png" || return 1
    if settings_phrase "$prefix-rendered.png" '280x31+743+38' callout-tone.md 11 >/dev/null &&
       settings_phrase "$prefix-rendered.png" "$pane" Note 11 >/dev/null &&
       settings_phrase "$prefix-rendered.png" "$pane" Warning 11 >/dev/null &&
       settings_phrase "$prefix-rendered.png" "$pane" 'Quartz envelope' 11 >/dev/null &&
       settings_phrase "$prefix-rendered.png" "$pane" 'Amber transit' 11 >/dev/null &&
       coords=$(settings_phrase "$prefix-rendered.png" "$pane" 'Before the alerts' 11); then break; fi
    sleep 0.3
  done
  (( tick < 16 )) || return 1
  request_reference_file_style alert
  read -r x y <<<"$coords"
  (( x >= 746 && x <= 1016 && y >= 76 && y <= 371 )) || return 1
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 \
    key --clearmodifiers ctrl+a ctrl+c || return 1
  for ((tick=0; tick<10; tick++)); do
    if timeout 3s xclip -selection clipboard -out >"$prefix-clipboard.txt" 2>/dev/null &&
       cmp -s -- "$prefix-clipboard.txt" <(printf '%s' "$expected"); then break; fi
    sleep 0.25
  done
  (( tick < 10 )) || return 1
  timeout 3s xclip -selection clipboard -target text/html -out >"$prefix-clipboard.html" 2>/dev/null || return 1
  grep -q 'data-markdown-alert="note"' "$prefix-clipboard.html" || return 1
  grep -q 'data-markdown-alert="warning"' "$prefix-clipboard.html" || return 1
  [[ "$(sha256sum "$file" | cut -d' ' -f1)" == "$(cat "$prefix-source.sha256")" ]] || return 1
  printf '%s\n' 'Both callouts render labeled bodies and copy their original Markdown markers and HTML alert structure.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

capture_native_markdown_file_link() {
  local window=$1 app=$2 root=$3 mode=${4:-explicit} tick coords prose x y
  local name=link-guide.md prefix="$out/$2-file-markdown-link" expected
  if [[ "$mode" == implicit ]]; then
    name=token-route.md
    prefix="$out/$2-file-markdown-code-link"
  fi
  local file="$root/src/$name" marker="$prefix-unverified"
  if [[ "$app" == t3 ]]; then
    [[ "$root" == /tmp/t3-launch-check-workspace ]] || return 1
  else
    [[ "$root" == "$tmp/butler-file-preview/project" ]] || return 1
  fi
  [[ -f "$file" && ! -L "$file" ]] || return 1
  sha256sum "$file" | cut -d' ' -f1 >"$prefix-source.sha256" || return 1
  capture_media_file "$window" "$name" "${name%.md}" "$prefix" || return 1
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-chip.png" || return 1
    if settings_phrase "$prefix-chip.png" '280x31+743+38' "$name" 11 >/dev/null &&
       prose=$(settings_phrase "$prefix-chip.png" '270x155+746+76' See 11) &&
       coords=$(settings_phrase "$prefix-chip.png" '270x155+746+76' search-notes.txt 11); then break; fi
    sleep 0.35
  done
  (( tick < 16 )) || return 1
  if [[ "$mode" == explicit ]]; then
    # Keep both states to determine whether a pixel delta really belongs
    # to the chip or came from a different pointer left by a prior fixture.
    xdotool mousemove 1390 890 || return 1
    sleep 0.23
    "${capture[@]}" -window "$window" "$prefix-chip-rest.png" || return 1
    read -r x y <<<"$coords"
    (( x >= 746 && x <= 1016 && y >= 76 && y <= 231 )) || return 1
    xdotool mousemove --window "$window" "$x" "$y" || return 1
    sleep 0.23
    "${capture[@]}" -window "$window" "$prefix-chip.png" || return 1
    request_reference_file_style fileChip
  fi
  if [[ "$mode" == implicit ]]; then
    read -r x y <<<"$prose"
    expected='See `src/search-notes.txt:64`.'
    xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 \
      key --clearmodifiers ctrl+a ctrl+c || return 1
    for ((tick=0; tick<10; tick++)); do
      if timeout 3s xclip -selection clipboard -out >"$prefix-clipboard.txt" 2>/dev/null &&
         cmp -s -- "$prefix-clipboard.txt" <(printf '%s' "$expected"); then break; fi
      sleep 0.25
    done
    (( tick < 10 )) || return 1
  fi
  read -r x y <<<"$coords"
  (( x >= 746 && x <= 1016 && y >= 76 && y <= 231 )) || return 1
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  await_file_line_reveal "$window" "$prefix-revealed.png" src/search-notes.txt 64 'Hidden quartz marks the exact line' || return 1
  if [[ "$mode" == explicit ]]; then request_reference_file_style fileReveal; fi
  [[ "$(sha256sum "$file" | cut -d' ' -f1)" == "$(cat "$prefix-source.sha256")" ]] || return 1
  printf '%s\n' 'The actual rendered relative file chip opens the existing workspace file at line 64.' >"$prefix-notes.txt" || return 1
  if [[ "$mode" == implicit ]]; then
    printf '%s\n' 'Copy retains the inline backticks and authored workspace-root path exactly.' >>"$prefix-notes.txt" || return 1
  fi
  rm -f -- "$marker"
}

media_color_bounds() {
  local frame=$1 color=$2 tolerance=${3:-0%}
  "${transform[@]}" "$frame" -crop '280x510+742+220' +repage -alpha off \
    -fuzz "$tolerance" -fill black +opaque "$color" -fill white -opaque "$color" \
    -fuzz 0% -trim -format '%wx%h' info:
}

native_gif_frame_has_patch() {
  local frame=$1 color=$2 size fraction
  # The fixed-DPI fit path does not upscale. Check both the number and
  # bounds of the unique frame color within the shared right preview lane.
  local -a mask=( "$frame" -crop '510x630+752+105' +repage -alpha off
    -fuzz 0% -fill black +opaque "$color" -fill white -opaque "$color" )
  size=$("${transform[@]}" "${mask[@]}" -trim -format '%wx%h' info: 2>/dev/null) || return 1
  [[ "$size" == 12x8 ]] || return 1
  fraction=$("${transform[@]}" "${mask[@]}" -format '%[fx:mean]' info:) || return 1
  awk -v mean="$fraction" 'BEGIN { pixels=mean*510*630; exit !(pixels > 95.9 && pixels < 96.1) }'
}

capture_native_gif_preview() {
  local window=$1 app=$2 tick frame seen_a=0 seen_b=0
  [[ "$app" == butler || "$app" == t3 ]] || return 1
  local prefix="$out/$app-file-gif" file=preview-animation.gif marker="$out/$app-file-gif-unverified"
  touch "$marker" || return 1
  capture_media_file "$window" "$file" preview-animation "$prefix" || return 1
  frame="$prefix-sample.png"
  for ((tick=0; tick<24; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if ((!seen_a)) && native_gif_frame_has_patch "$frame" '#B4205A' &&
       { settings_phrase "$frame" '450x33+742+37' "$file" 11 >/dev/null ||
         settings_phrase "$frame" '515x38+750+34' "$file" 11 >/dev/null; }; then
      cp -- "$frame" "$prefix-frame-a.png" || return 1
      seen_a=1
    fi
    if ((!seen_b)) && native_gif_frame_has_patch "$frame" '#2876D2' &&
       { settings_phrase "$frame" '450x33+742+37' "$file" 11 >/dev/null ||
         settings_phrase "$frame" '515x38+750+34' "$file" 11 >/dev/null; }; then
      cp -- "$frame" "$prefix-frame-b.png" || return 1
      seen_b=1
    fi
    if ((seen_a && seen_b)); then
      printf '%s\n' 'The same opened GIF painted both independently detected original-size frames.' >"$prefix-notes.txt" || return 1
      rm -f -- "$marker"
      return 0
    fi
    sleep 0.12
  done
  return 1
}

compare_native_gif_preview_pair() {
  local marker="$out/file-gif-pair-unverified"
  touch "$marker" || return 1
  [[ ! -e "$out/t3-file-gif-unverified" && ! -e "$out/butler-file-gif-unverified" &&
     -s "$out/t3-file-gif-notes.txt" && -s "$out/butler-file-gif-notes.txt" ]] || return 1
  grep -Eq '^[a-f0-9]{64}  preview-animation\.gif$' "$out/t3-file-fixture.sha256" || return 1
  cmp -s -- "$out/t3-file-fixture.sha256" "$out/butler-file-fixture.sha256" || return 1
  # A receipt can outlive the image it described. Recheck all four saved
  # captures before comparing anything or marking the pair verified.
  local app
  for app in t3 butler; do
    native_gif_frame_has_patch "$out/$app-file-gif-frame-a.png" '#B4205A' || return 1
    native_gif_frame_has_patch "$out/$app-file-gif-frame-b.png" '#2876D2' || return 1
  done
  compare_frames t3-file-gif-frame-a butler-file-gif-frame-a file-gif-frame-a '520x670+746+85' || return 1
  compare_frames t3-file-gif-frame-b butler-file-gif-frame-b file-gif-frame-b '520x670+746+85' || return 1
  rm -f -- "$marker"
}

capture_native_jpeg_webp() {
  local window=$1 prefix="$out/butler-file-media" frame tick seen_a=0 seen_b=0
  local marker="$out/butler-file-media-unverified"
  touch "$marker" || return 1
  capture_media_file "$window" preview-still.jpg preview-still "$prefix-jpeg" || return 1
  frame="$prefix-jpeg-opened.png"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if butler_file_breadcrumb "$frame" preview-still.jpg &&
       [[ "$(media_color_bounds "$frame" '#B4205A' '2%')" == '12x8' ]]; then break; fi
    sleep 0.35
  done
  (( tick < 15 )) || return 1

  capture_media_file "$window" preview-motion.webp preview-motion "$prefix-webp" || return 1
  frame="$prefix-webp-latest.png"
  for ((tick=0; tick<24; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if butler_file_breadcrumb "$frame" preview-motion.webp; then
      if (( !seen_a )) && [[ "$(media_color_bounds "$frame" '#B4205A')" == '112x84' ]]; then
        cp -- "$frame" "$prefix-webp-frame-a.png" || return 1
        seen_a=1
      fi
      if (( !seen_b )) && [[ "$(media_color_bounds "$frame" '#2876D2')" == '112x84' ]]; then
        cp -- "$frame" "$prefix-webp-frame-b.png" || return 1
        seen_b=1
      fi
      (( seen_a && seen_b )) && break
    fi
    sleep 0.16
  done
  (( seen_a && seen_b )) || return 1
  printf '%s\n' 'Saved JPEG drew the expected pixels; the same live WebP file drew two distinct 112x84 animation frames.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

capture_native_file_editor() {
  local window=$1 runtime=$2 prefix="$out/butler-file-editor" tick
  local marker="$out/butler-file-editor-unverified" notes="$out/butler-file-editor-notes.txt"
  local path="$runtime/project/src/editor-check.txt" input='488x40+386+84'
  local rows='516x140+369+130' right='274x140+746+80'
  local original='Original editing fixture' expected='Saved from Butler editor'
  touch "$marker" || return 1
  # Only a disposable file can receive typed edits. This target is outside
  # the checksum list used to prove that navigation is read-only.
  [[ "$runtime" == "$tmp/butler-file-preview" && -f "$path" && ! -L "$path" ]] || return 1
  cmp -s -- "$path" <(printf '%s' "$original") || return 1
  xdotool windowfocus "$window" key --clearmodifiers Escape ctrl+p || return 1
  await_project_phrase "$window" "$prefix-picker.png" "$input" 'Search files' 7 >/dev/null || return 1
  xdotool type --clearmodifiers 'editor-check' || return 1
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-filtered.png" || return 1
    if palette_text "$prefix-filtered.png" "$input" editor-check &&
       settings_phrase "$prefix-filtered.png" "$rows" 'editor-check.txt' 11 >/dev/null; then
      break
    fi
    sleep 0.35
  done
  (( tick < 15 )) || return 1
  xdotool windowfocus "$window" key --clearmodifiers Return || return 1
  await_project_phrase "$window" "$prefix-before.png" "$right" "$original" 11 >/dev/null || return 1
  butler_file_breadcrumb "$prefix-before.png" 'src/editor-check.txt'  || return 1
  cmp -s -- "$path" <(printf '%s' "$original") || return 1
  # No click: the palette selection itself must focus the real editor.
  # Check the sampled T3 active-line color only in the content region.
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-focus.png" || return 1
    if "${transform[@]}" "$prefix-focus.png" -crop '274x56+746+79' +repage -alpha off \
         -fuzz 0% -fill black +opaque '#e6f0ff' -fill white -opaque '#e6f0ff' \
         -format '%[fx:mean]' info: | awk '$1 >= 0.08 { positive=1 } END { exit !positive }'; then
      break
    fi
    sleep 0.25
  done
  (( tick < 15 )) || return 1
  xdotool key --clearmodifiers ctrl+a || return 1
  xdotool type --clearmodifiers "$expected" || return 1
  for ((tick=0; tick<20; tick++)); do
    if cmp -s -- "$path" <(printf '%s' "$expected"); then break; fi
    sleep 0.25
  done
  (( tick < 20 )) || return 1
  xdotool mousemove 1390 890 || return 1
  await_project_phrase "$window" "$prefix-saved.png" "$right" "$expected" 11 >/dev/null || return 1
  butler_file_breadcrumb "$prefix-saved.png" 'src/editor-check.txt'  || return 1
  printf '%s\n' 'Verified the palette gave the editor its active line without a click. Real X11 typing and autosave then matched the named disposable file bytes.' >"$notes" || return 1
  rm -f -- "$marker"
}

file_panel_settings_match() {
  local settings=$1 root=$2 outer=$3
  python3 - "$settings" "$root" "$outer" <<'PYTHON'
import json
import pathlib
import sys
path = pathlib.Path(sys.argv[1])
try:
    values = json.loads(path.read_text(encoding="utf-8"))
except (OSError, json.JSONDecodeError):
    sys.exit(1)
expected = [] if sys.argv[3] == "none" else [
    {"root": sys.argv[2], "thread": None, "width": float(sys.argv[3])},
]
sys.exit(0 if values == {"explorer": 272.0, "panels": expected} else 1)
PYTHON
}

capture_native_file_resize() {
  local window=$1 runtime=$2 tick prefix="$out/butler-file-resize"
  local marker="$out/butler-file-resize-unverified" root="$runtime/project"
  local prefs="$runtime/state/butler/file-pane-widths.json"
  touch "$marker" || return 1
  [[ "$runtime" == "$tmp/butler-file-preview" && ! -e "$prefs" && ! -L "$prefs" ]] || return 1
  butler_file_breadcrumb "$out/butler-file-editor-saved.png" 'src/editor-check.txt' || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 1026 320 click 1 key --clearmodifiers Left || return 1
  for ((tick=0; tick<15; tick++)); do
    if file_panel_settings_match "$prefs" "$root" none; then break; fi
    sleep 0.2
  done
  (( tick < 15 )) || return 1
  xdotool mousemove 1390 890 || return 1
  "${capture[@]}" -window "$window" "$prefix-keyboard.png" || return 1
  # The outer edge has not changed, so drag the real four-pixel target.
  xdotool windowfocus "$window" mousemove --window "$window" 742 320 mousedown 1 || return 1
  xdotool mousemove --window "$window" 725 320 || return 1
  sleep 0.15
  xdotool mousemove --window "$window" 710 320 || return 1
  sleep 0.15
  if ! file_panel_settings_match "$prefs" "$root" none; then
    xdotool mouseup 1 || true
    return 1
  fi
  xdotool mouseup 1 || return 1
  for ((tick=0; tick<15; tick++)); do
    if file_panel_settings_match "$prefs" "$root" 572; then break; fi
    sleep 0.2
  done
  (( tick < 15 )) || return 1
  xdotool mousemove 1390 890 || return 1
  "${capture[@]}" -window "$window" "$prefix-drag.png" || return 1
  printf '%s\n' 'Verified native keyboard resize to 272px and independent pointer resize to 572px. Outer width is saved only on release.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

verify_native_saved_file_fixture() {
  local name=${1:-butler-file-panel-toggle} runtime root before after
  [[ "$name" == butler-file-panel-toggle || "$name" == butler-empty-launcher ||
     "$name" == butler-terminal-panel || "$name" == butler-terminal-drawer ]] || return 1
  runtime=$(realpath -m "$tmp/$name") || return 1
  root="$runtime/project"
  touch "$out/$name-unverified" || return 1
  seed_butler_thread_find "$runtime" "$root" || return 1
  seed_preview_workspace "$root" || return 1
  before=$(preview_workspace_manifest "$root" include) || return 1
  printf '%s
' "$before" > "$out/$name-fixture.sha256" || return 1
  if [[ "$name" == butler-terminal-drawer ]]; then
    seed_terminal_drawer_bash "$runtime/home" "$out/$name-bash.fixture" || return 1
    HOME="$runtime/home" SHELL=/bin/bash BASH_ENV= ENV= GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 \
      CAPTURE_PROFILE="$name" capture_one "$name" "$butler" || return 1
  elif [[ "$name" == butler-terminal-panel ]]; then
    mkdir -p -m 700 "$runtime/home" || return 1
    HOME="$runtime/home" SHELL=/bin/sh GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 CAPTURE_PROFILE="$name" \
      capture_one "$name" "$butler" || return 1
  else
    GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 CAPTURE_PROFILE="$name" capture_one "$name" "$butler" || return 1
  fi
  after=$(preview_workspace_manifest "$root" include) || return 1
  [[ "$before" == "$after" ]] || return 1
  rm -f -- "$out/$name-unverified"
}

verify_native_right_panel_restart() {
  local prefix="$out/butler-right-panel-restart" base="$out/butler-empty-launcher"
  local runtime="$tmp/butler-empty-launcher" before after
  touch "$prefix-unverified" || return 1
  [[ ! -e "$base-unverified" && -f "$base-files-inactive-hover-notes.txt" &&
     ! -e "$base-files-inactive-hover-unverified" ]] || return 1
  native_root_files_restored "$base-files-inactive-hover-after-close.png" || return 1
  # Do not re-seed the fixture or fabricate a right-panels profile file.
  before=$(preview_workspace_manifest "$runtime/project" include) || return 1
  cmp -s -- "$base-fixture.sha256" <(printf '%s\n' "$before") || return 1
  cp -- "$base-files-inactive-hover-after-close.png" "$prefix-before.png" || return 1
  GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 CAPTURE_PROFILE=butler-empty-launcher \
    capture_one butler-right-panel-restart "$butler" || return 1
  after=$(preview_workspace_manifest "$runtime/project" include) || return 1
  [[ "$before" == "$after" ]] || return 1
  printf '%s\n' 'A fresh Butler process restored Files and the same local conversation by selecting its thread, without opening Files again. The previously closed file stayed closed and the workspace manifest matched.' >"$prefix-notes.txt" || return 1
  rm -f -- "$prefix-unverified"
}

verify_native_file_preview() {
  local name='butler-file-preview' runtime profile root before after rc i
  local marker="$out/$name-unverified" notes="$out/$name-notes.txt"
  runtime=$(realpath -m "$tmp/$name") || return 1
  profile="$runtime/state/butler"
  root="$runtime/project"
  touch "$marker" || return 1
  printf '%s
' 'Disposable local file picker fixture: Ctrl+P, exact path match, Enter to preview, close without writing.' >"$notes" || return 1
  mkdir -p -m 700 "$profile" || return 1
  seed_preview_workspace "$root" || return 1
  printf '%s\n' 'butler-onboarding-complete-v1' >"$profile/onboarding" || return 1
  printf '%s\ntitle\t"Launch Check"\n' "$root" >"$profile/local-projects" || return 1
  preview_workspace_manifest "$root" include >"$out/butler-file-fixture.sha256" || return 1
  before=$(preview_workspace_manifest "$root" exclude && sha256sum -- "$profile/local-projects") || return 1
  set +e
  GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 CAPTURE_PROFILE="$name" capture_one "$name" "$butler"
  rc=$?
  set -e
  after=$(preview_workspace_manifest "$root" exclude && sha256sum -- "$profile/local-projects") || return 1
  (( rc == 0 )) && [[ "$before" == "$after" && ! -e "$profile/scratch" ]] || return 1
  rm -f -- "$marker" || return 1
  echo 'Verified native file filtering, text preview and close with unchanged navigation fixture files.' | tee -a "$notes"
}

verify_native_root_depth() {
  local name='butler-root-depth' runtime profile other before after first rc
  local marker="$out/$name-unverified" notes="$out/$name-notes.txt"
  runtime=$(realpath -m "$tmp/$name") || return 1
  profile="$runtime/state/butler"
  other="$runtime/other"
  touch "$marker" || return 1
  printf '%s\n' 'The rank-50 control is not opened. Rank 51 stays older until its unique reply is opened with Find.' >"$notes"
  seed_butler_thread_find "$runtime" || return 1
  mkdir -p -m 700 "$other" || return 1
  printf '%s\ntitle\t"Other Project"\n%s\ntitle\t"Launch Check"\n' "$other" "$runtime/project" >"$profile/local-projects" || return 1
  printf '%s\n' 'other fixture must stay untouched' >"$other/fixture.txt" || return 1
  python3 - "$profile" "$other" <<'PYTHON'
import json
import os
import pathlib
import sys
import uuid

threads = pathlib.Path(sys.argv[1]) / "threads"
other = sys.argv[2]
existing, = threads.glob("*.json")
os.utime(existing, (9_999, 9_999))
for row in range(1, 51):
    thread = str(uuid.UUID(int=20_000 + row))
    path = threads / f"{thread}.json"
    reply = "The ivory compass points east." if row == 50 else "An ordinary disposable reply."
    path.write_text(json.dumps([2, {
        "id": thread, "workspace": {"Local": other},
        "prompt": f"Saved thread {row}", "reply": reply, "follow_ups": [],
    }]), encoding="utf-8")
    stamp = 10_100 - row
    os.utime(path, (stamp, stamp))
ordered = sorted(threads.glob("*.json"), key=lambda path: path.stat().st_mtime_ns, reverse=True)
assert len(ordered) == 51 and ordered[-1] == existing
PYTHON
  before=$(native_recent_snapshot "$runtime") || return 1
  set +e
  GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 CAPTURE_PROFILE="$name" capture_one "$name" "$butler"
  rc=$?
  set -e
  after=$(native_recent_snapshot "$runtime") || return 1
  read -r first <"$profile/local-projects" || return 1
  (( rc == 0 )) || return 1
  [[ "$before" == "$after" && "$first" == "$runtime/project" && ! -e "$profile/scratch" ]] || return 1
  rm -f -- "$marker" || return 1
  echo 'Verified rank-50 positive control and cross-project rank-51 Find hit.' | tee -a "$notes"
}

native_recent_snapshot() (
  cd -- "$1" || return 1
  sha256sum -- state/butler/threads/*.json other/fixture.txt || return 1
  find project other state/butler/threads -printf '%p	%y	%m	%s	%T@	%C@
' | LC_ALL=C sort
)

butler_thread_find_snapshot() (
  cd -- "$1" || return 1
  sha256sum -- state/butler/local-projects state/butler/threads/*.json || return 1
  find project state/butler/threads -printf '%p\t%y\t%m\t%s\t%T@\t%C@\n' | LC_ALL=C sort
)

t3_find_diagnostic() {
  local home=$1 summary="$out/t3-thread-find-backend-diagnostic.txt"
  local log="$home/userdata/logs/server-child.log"
  python3 - "$home/userdata/statev2.sqlite" >"$summary" <<'PY'
import pathlib
import sqlite3
import sys

path = pathlib.Path(sys.argv[1])
thread = "launch-check-thread"
try:
    with sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True) as db:
        for label, query in (
            ("thread rows", "select count(*) from orchestration_v2_projection_threads where thread_id=?"),
            ("message rows", "select count(*) from orchestration_v2_projection_messages where thread_id=?"),
            ("message turn items", "select count(*) from orchestration_v2_projection_turn_items where thread_id=? and type in ('user_message', 'assistant_message')"),
        ):
            try:
                print(f"{label}: {db.execute(query, (thread,)).fetchone()[0]}")
            except sqlite3.Error as error:
                print(f"{label}: {type(error).__name__}")
except sqlite3.Error as error:
    print(f"Could not inspect disposable reference fixture: {type(error).__name__}")
PY
  if [[ -f "$log" ]]; then
    # Count evidence, not raw log lines: loopback authorization values or
    # runtime configuration may appear in server logs even with a fresh home.
    local pattern n
    for pattern in 'timeline' 'SqliteError|SQLITE_' 'SchemaError|ParseError' 'launch-check-thread'; do
      n=$(grep -Eic "$pattern" "$log") || true
      printf 'Backend log matching /%s/: %s\n' "$pattern" "${n:-0}" >>"$summary"
    done
  else
    printf '%s\n' 'Packaged backend did not emit a server-child.log.' >>"$summary"
  fi
}

verify_native_thread_find() {
  local source=$1 app name runtime binary before after state rc
  local fixture_sha='e65f15f89a847a264cf4366cd7bcdc31cef1d5fbfd07707ed497cc0f045357b5'
  local notes="$out/thread-find-capture-notes.txt"
  touch "$out/t3-thread-find-unverified" "$out/butler-thread-find-unverified" \
    "$out/t3-thread-find-next-unverified" "$out/butler-thread-find-next-unverified" \
    "$out/thread-find-match-pair-unverified" "$out/thread-find-next-pair-unverified" \
    "$out/thread-find-no-match-pair-unverified" || return 1
  printf '%s\n' \
    'Paired native X11 Find diagnostic using two identical synthetic saved messages; sidebar titles differ by app.' \
    'T3 Code v0.1.11 (59651c1761f6c63e9b6056839067066968e6a406), official scripts/fixtures/desktop-launch/statev2.sqlite (MIT, T3 Tools Inc.).' \
    "Reference fixture SHA256: $fixture_sha" \
    'See provenance.txt for Butler commit. No provider setup, prompt submission, or Return key is used.' \
    'T3 opens the seeded thread with its bundled Playwright; both apps use real X11 pixels for verification and capture.' \
    'When shown, the T3 provider status alert is closed with its normal per-session dismiss button.' \
    'Each verified frame shows the existing transcript and the matching query/count. Raw diffs are diagnostic, not pixel parity.' \
    >"$notes" || return 1
  for app in t3 butler; do
    name="$app-thread-find"
    runtime=$(realpath -m -- "$tmp/$name") || return 1
    mkdir -p -m 700 "$runtime/home" || return 1
    if [[ "$app" == t3 ]]; then
      # Upstream release smoke uses a disposable copy, because startup runs
      # migrations. Its persisted project path must not target an existing user folder.
      if [[ ! -f "$source" || -e /tmp/t3-launch-check-workspace || -L /tmp/t3-launch-check-workspace ]] ||
         ! mkdir -p -m 700 "$runtime/t3-code/userdata" ||
         ! cp -- "$source" "$runtime/t3-code/userdata/statev2.sqlite" ||
         ! printf '%s  %s\n' "$fixture_sha" "$runtime/t3-code/userdata/statev2.sqlite" | sha256sum --check --status; then
        echo 'T3 Find fixture missing, checksum mismatched, or fixture workspace already exists; T3 not launched.' | tee -a "$notes" >&2
        continue
      fi
      binary="$t3/t3code"
    else
      binary="$butler"
      seed_butler_thread_find "$runtime" || continue
      before=$(butler_thread_find_snapshot "$runtime") || continue
    fi
    HOME="$runtime/home" T3CODE_HOME="$runtime/t3-code" T3CODE_TELEMETRY_ENABLED=false \
      T3CODE_DISABLE_AUTO_UPDATE=true GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 \
      CAPTURE_PROFILE="$name" capture_one "$name" "$binary"
    rc=$?
    if [[ "$app" == t3 ]]; then t3_find_diagnostic "$runtime/t3-code"; fi
    if (( rc != 0 )); then
      printf '%s: native Find diagnostic incomplete; see its unverified marker\n' "$app" | tee -a "$notes" >&2
      continue
    fi
    if [[ "$app" == butler ]]; then
      after=$(butler_thread_find_snapshot "$runtime") || continue
      if [[ "$before" != "$after" || -e "$runtime/state/butler/scratch" ]]; then
        echo 'Butler Find fixture changed unexpectedly; do not use its frames as verified' | tee -a "$notes" >&2
        touch "$out/$name-next-unverified" || return 1
        continue
      fi
    fi
    rm -f -- "$out/$name-unverified" || return 1
    printf '%s: verified transcript, release 1/2, and absent 0/0\n' "$app" | tee -a "$notes"
    if [[ ! -e "$out/$name-next-unverified" ]]; then
      printf '%s: verified the native Next button advanced to 2/2\n' "$app" | tee -a "$notes"
    fi
  done
  for state in match next no-match; do
    if [[ ! -e "$out/t3-thread-find-unverified" && ! -e "$out/butler-thread-find-unverified" ]] &&
       { [[ "$state" != next ]] ||
         [[ ! -e "$out/t3-thread-find-next-unverified" && ! -e "$out/butler-thread-find-next-unverified" ]]; } &&
       compare_frames "t3-thread-find-$state" "butler-thread-find-$state" "thread-find-$state"; then
      rm -f -- "$out/thread-find-$state-pair-unverified" || return 1
      printf 'Thread Find %s: verified route pair (raw diagnostic diff)\n' "$state" | tee -a "$notes"
    else
      printf 'Thread Find %s: optional pair not verified\n' "$state" | tee -a "$notes" >&2
    fi
  done
}

compact_details_panel() {
  local app=$1 file=$2 expect=$3
  if [[ "$app" == butler ]]; then
    if [[ "$expect" == open ]]; then
      settings_phrase "$file" '222x41+735+53' 'Compact Fixture' 11 >/dev/null
    else
      ! settings_phrase "$file" '222x41+735+53' 'Compact Fixture' 11 >/dev/null
    fi
    return
  fi
  local crop='278x184+709+48'
  if [[ "$expect" == open ]]; then
    settings_phrase "$file" "$crop" 'Open in editor' 11 >/dev/null &&
      settings_phrase "$file" "$crop" 'Add project script' 11 >/dev/null
  else
    ! settings_phrase "$file" "$crop" 'Open in editor' 11 >/dev/null &&
      ! settings_phrase "$file" "$crop" 'Add project script' 11 >/dev/null
  fi
}

compact_details_pixels() {
  # Compare only the popup lane, not the focused header or blinking editor.
  "${transform[@]}" "$1" -crop 280x184+708+48 +repage -alpha off -depth 8 rgb:"$2"
}

await_compact_details_frame() {
  local window=$1 app=$2 title=$3 state=$4 file=$5 reference=$6 pixels=$7 tick
  local popup_pixels="$pixels/$state.raw"
  for ((tick=0; tick<15; tick++)); do
    "${capture[@]}" -window "$window" "$file" || return 1
    if [[ $("${identify[@]}" -format '%wx%h' "$file") == '1000x800' ]] &&
       settings_phrase "$file" '228x29+406+5' "$title" 7 >/dev/null &&
       settings_phrase "$file" '360x139+291+105' 'The release opens and shows this thread' 11 >/dev/null &&
       compact_details_panel "$app" "$file" "$state" &&
       compact_details_pixels "$file" "$popup_pixels"; then
      if [[ "$state" == open ]]; then
        # The genuine compact popup may cover the prompt on the right.
        [[ -s "$reference" ]] && ! cmp -s -- "$reference" "$popup_pixels" && return 0
      elif settings_phrase "$file" '226x79+742+46' 'Does the release open' 11 >/dev/null &&
           { [[ -z "$reference" ]] || cmp -s -- "$reference" "$popup_pixels"; }; then
        return 0
      fi
    fi
    sleep 0.25
  done
  printf '%s: native compact details did not verify %s on the selected fixture\n' "$app" "$state" >&2
  return 1
}

capture_native_compact_details() {
  local window=$1 app=$2 title=$3 prefix="$out/$2-compact-details"
  # Temporary pixel buffers are strictly internal; the originals are the
  # untouched native frames. Remove buffers on success or a failed gate.
  local pixels
  pixels=$(mktemp -d "$tmp/compact-pixels.XXXXXX") || return 1
  if [[ "$app" == butler ]]; then
    local title_crop
    title_crop=$(thread_find_row_crop "$app") || return 1
    click_project_control "$window" "$prefix-thread-row.png" "$title_crop" "$title" 11 || return 1
  fi
  await_compact_details_frame "$window" "$app" "$title" closed "$prefix-closed.png" "" "$pixels" || return 1
  if [[ "$app" == t3 ]]; then
    # Exact default shortcut from shared/keybindings.ts. By now the scoped,
    # checksum-pinned Electron worker confirmed the compact header control.
    xdotool windowfocus "$window" key ctrl+shift+b || return 1
  else
    # The sole right-aligned saved header control is 28px wide, inset 12.
    xdotool windowfocus "$window" mousemove --window "$window" 974 20 click 1 || return 1
  fi
  xdotool mousemove 1390 890 || return 1
  await_compact_details_frame "$window" "$app" "$title" open "$prefix-open.png" "$pixels/closed.raw" "$pixels" || return 1
  xdotool windowfocus "$window" key Escape || return 1
  await_compact_details_frame "$window" "$app" "$title" dismissed "$prefix-dismissed.png" "$pixels/closed.raw" "$pixels"
}

verify_native_compact_details() {
  local width=1000 height=800 source=$1 app name runtime binary before after state rc
  local fixture_sha='e65f15f89a847a264cf4366cd7bcdc31cef1d5fbfd07707ed497cc0f045357b5'
  local notes="$out/compact-details-capture-notes.txt"
  touch "$out/t3-compact-details-unverified" "$out/butler-compact-details-unverified" \
    "$out/compact-details-pair-unverified" || return 1
  printf '%s\n' \
    'Optional native compact details at 1000×800, on the same synthetic saved transcript as Thread Find.' \
    "Pinned T3 v0.1.11 reference database SHA256: $fixture_sha. See provenance.txt for app versions." \
    'Closed, opened, and Escape-dismissed are raw X11 pixels of the unchanged selected fixture. No provider or project action is used.' \
    'Butler uses the synthetic local machine label Compact Fixture. The T3 runner machine label is not used in verification.' \
    >"$notes" || return 1
  for app in t3 butler; do
    name="$app-compact-details"
    runtime=$(realpath -m -- "$tmp/$name") || return 1
    mkdir -p -m 700 "$runtime/home" || return 1
    if [[ "$app" == t3 ]]; then
      if [[ ! -f "$source" || -e /tmp/t3-launch-check-workspace || -L /tmp/t3-launch-check-workspace ]] ||
         ! mkdir -p -m 700 "$runtime/t3-code/userdata" ||
         ! cp -- "$source" "$runtime/t3-code/userdata/statev2.sqlite" ||
         ! printf '%s  %s\n' "$fixture_sha" "$runtime/t3-code/userdata/statev2.sqlite" | sha256sum --check --status; then
        echo 'Pinned compact details fixture absent/invalid or its workspace already exists; T3 not launched.' | tee -a "$notes" >&2
        continue
      fi
      binary="$t3/t3code"
    else
      binary="$butler"
      seed_butler_thread_find "$runtime" || continue
      before=$(butler_thread_find_snapshot "$runtime") || continue
    fi
    HOME="$runtime/home" T3CODE_HOME="$runtime/t3-code" T3CODE_TELEMETRY_ENABLED=false \
      T3CODE_DISABLE_AUTO_UPDATE=true GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 \
      CAPTURE_PROFILE="$name" capture_one "$name" "$binary"
    rc=$?
    if (( rc != 0 )); then
      printf '%s: optional compact details incomplete; see its unverified marker\n' "$app" | tee -a "$notes" >&2
      continue
    fi
    if [[ "$app" == butler ]]; then
      after=$(butler_thread_find_snapshot "$runtime") || continue
      if [[ "$before" != "$after" || -e "$runtime/state/butler/scratch" ]] ||
         compgen -G "$runtime/state/butler/thread-details-inline-closed-*" >/dev/null; then
        echo 'Butler compact details changed persistent fixture state; frames remain unverified.' | tee -a "$notes" >&2
        continue
      fi
    fi
    rm -f -- "$out/$name-unverified" || return 1
    printf '%s: verified closed → opened from the header/shortcut → Escape dismissed\n' "$app" | tee -a "$notes"
  done
  [[ ! -e "$out/t3-compact-details-unverified" && ! -e "$out/butler-compact-details-unverified" ]] || return 1
  for state in closed open dismissed; do
    compare_frames "t3-compact-details-$state" "butler-compact-details-$state" "compact-details-$state" || return 1
  done
  rm -f -- "$out/compact-details-pair-unverified" || return 1
  printf '%s\n' 'Compact details: verified route pairs for all three states (raw diagnostic diffs).' | tee -a "$notes"
}

branch_fixture_git() {
  local home=$1; shift
  env -i PATH=/usr/bin:/bin HOME="$home" XDG_CONFIG_HOME="$home" LC_ALL=C \
    GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_ALLOW_PROTOCOL= \
    GIT_TERMINAL_PROMPT=0 GIT_OPTIONAL_LOCKS=0 GIT_NO_LAZY_FETCH=1 \
    git --no-pager -c core.hooksPath=/dev/null -c core.fsmonitor=false \
    -c gc.auto=0 -c maintenance.auto=false "$@"
}

branch_fixture_snapshot() {
  local home=$1 repo=$2 branch=$3 top ref commit status remotes
  top=$(branch_fixture_git "$home" -C "$repo" rev-parse --show-toplevel) || return 1
  ref=$(branch_fixture_git "$home" -C "$repo" symbolic-ref --quiet HEAD) || return 1
  commit=$(branch_fixture_git "$home" -C "$repo" rev-parse --verify 'HEAD^{commit}') || return 1
  status=$(branch_fixture_git "$home" -C "$repo" status --porcelain=v1 --untracked-files=all) || return 1
  remotes=$(branch_fixture_git "$home" -C "$repo" remote) || return 1
  [[ "$top" == "$repo" && "$ref" == "refs/heads/$branch" &&
      "$status" == $'?? working-review.txt\n?? zz-review-file.txt' && -z "$remotes" ]] || return 1
  [[ $(cat -- "$repo/working-review.txt") == 'Golden working draft' ]] || return 1
  [[ $(cat -- "$repo/zz-review-file.txt") == 'Cobalt second review line' ]] || return 1
  # A missing upstream is expected; nothing should query a remote.
  if branch_fixture_git "$home" -C "$repo" rev-parse --verify '@{upstream}' >/dev/null 2>&1; then return 1; fi
  printf '%s\n' "$commit"
  (cd -- "$repo" && sha256sum -- working-review.txt zz-review-file.txt) || return 1
}

point_t3_branch_fixture_at_repo() {
  python3 - "$1" "$2" <<'PY'
from pathlib import Path
import sqlite3
import sys

database, repo = map(Path, sys.argv[1:])
if repo.resolve(strict=True) != repo or not (repo / ".git").is_dir():
    raise SystemExit("Branch seed requires a canonical local Git directory")
with sqlite3.connect(database.resolve(strict=True).as_uri() + "?mode=rw", uri=True) as db:
    # The pinned seed has exactly one project path and no saved ref on
    # the selected thread. The screenshot must read the actual local HEAD.
    if db.execute("""
        SELECT branch, worktree_path FROM projection_threads
        WHERE thread_id = 'launch-check-thread' AND project_id = 'launch-check-project'
    """).fetchall() != [(None, None)] or db.execute("""
        SELECT json_type(payload_json, '$.branch'), json_type(payload_json, '$.worktreePath')
        FROM orchestration_v2_projection_threads
        WHERE thread_id = 'launch-check-thread' AND project_id = 'launch-check-project'
    """).fetchall() != [("null", "null")]:
        raise SystemExit("Pinned selected thread has an unexpected saved branch")
    updated = db.execute("""
        UPDATE projection_projects SET workspace_root = ? WHERE project_id = 'launch-check-project'
        AND workspace_root = '/tmp/t3-launch-check-workspace' AND deleted_at IS NULL AND auto_pull = 0
    """, (str(repo),))
    if updated.rowcount != 1:
        raise SystemExit("Pinned project root was not updated exactly once")
PY
}

branch_details_ref() {
  local file=$1 branch=$2
  # The 1280-wide pane's real inline card occupies x988..1267.
  # Match the complete case-sensitive, punctuation-free fixture ref token
  # inside that card only; a footer selector or title cannot satisfy this.
  settings_ocr "$file" '268x258+996+52' 11 |
    awk -F '\t' -v ref="$branch" '$1 == 5 && $11 >= 20 && $12 == ref { found = 1 } END { exit !found }'
}

capture_native_branch_details() {
  local window=$1 app=$2 title=$3 branch=$4 tick crop prefix="$out/$2-branch-details"
  if [[ "$app" == butler ]]; then
    crop=$(thread_find_row_crop butler) || return 1
    click_project_control "$window" "$prefix-thread-row.png" "$crop" "$title" 11 || return 1
  fi
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-open.png" || return 1
    if [[ $("${identify[@]}" -format '%wx%h' "$prefix-open.png") == '1280x800' ]] &&
       settings_phrase "$prefix-open.png" '228x29+406+5' "$title" 7 >/dev/null &&
       thread_find_transcript "$app" "$prefix-open.png" &&
       branch_details_ref "$prefix-open.png" "$branch" &&
       ! branch_details_ref "$prefix-open.png" 'plumstone'; then
      if [[ "$app" == t3 ]]; then
        settings_phrase "$prefix-open.png" '268x258+996+52' 'Add project script' 11 >/dev/null && return 0
      else
        settings_phrase "$prefix-open.png" '222x41+1015+57' 'Branch Fixture' 11 >/dev/null && return 0
      fi
    fi
    sleep 0.25
  done
  printf '%s: exact native branch details label not verified\n' "$app" >&2
  return 1
}

# Verify file texts and signed counts in separate rows anchored to the title.
# The paired 340816c screenshots establish the layout-independent offsets;
# the older Butler frame has +1 per untracked file and must not pass.
commit_preview_rows_in_frame() {
  local file=$1 coords x y labelled count item
  local -a paths=('working-review.txt' 'zz-review-file.txt') offsets=(154 186)
  coords=$(settings_phrase "$file" '250x260+391+22' 'Commit changes' 11) || return 1
  read -r x y <<<"$coords"
  (( x >= 445 && x <= 545 && y >= 30 && y <= 250 )) || return 1
  for item in 0 1; do
    local row_top=$((y + offsets[item]))
    labelled=$("${transform[@]}" "$file" -crop "310x24+425+$row_top" +repage \
      -resize 600% -colorspace gray -contrast-stretch 0.5%x0.5% png:- | \
      tesseract stdin stdout --psm 7 2>/dev/null | tr -d '[:space:]') || return 1
    [[ "$labelled" == "${paths[item]}" ]] || return 1
    count=$("${transform[@]}" "$file" -crop "77x24+780+$row_top" +repage \
      -resize 600% -colorspace gray -contrast-stretch 0.5%x0.5% png:- | \
      tesseract stdin stdout --psm 11 -c 'tessedit_char_whitelist=+-/0123456789' 2>/dev/null | tr -d '[:space:]') || return 1
    [[ "$count" == '+0/-0' ]] || return 1
  done
}

commit_preview_fields_in_frame() {
  local frame=$1 app=$2 heading x y
  heading=$(settings_phrase "$frame" '250x260+391+22' 'Commit changes' 11) || return 1
  read -r x y <<<"$heading"
  # Both genuine captures show the label and Butler's safety notice. A
  # whole-modal sparse pass missed the two short lines against the glass.
  settings_phrase "$frame" "325x45+399+$((y + 369))" 'Commit message optional' 7 >/dev/null || return 1
  if [[ "$app" == butler ]]; then
    settings_phrase "$frame" "465x36+398+$((y + 516))" 'Preview only no Git changes will be made' 7 >/dev/null || return 1
  fi
}

capture_native_commit_preview() {
  local window=$1 app=$2 prefix="$out/$2-commit-preview"
  local marker="$out/$2-commit-preview-unverified" details='253x250+1000+85'
  local modal='520x772+380+14' coords x y tick menu
  touch "$marker" || return 1
  coords=$(await_project_phrase "$window" "$prefix-before.png" "$details" 'Commit' 11) || return 1
  read -r x y <<<"$coords"
  (( x >= 1020 && x <= 1110 && y >= 133 && y <= 303 )) || return 1
  ! settings_phrase "$prefix-before.png" "$modal" 'Commit changes' 11 >/dev/null || return 1
  # Open the split button's options arrow, never the quick Commit action.
  xdotool windowfocus "$window" mousemove --window "$window" 1242 "$y" click 1 || return 1
  menu="253x140+1000+$((y + 15))"
  coords=$(await_project_phrase "$window" "$prefix-menu.png" "$menu" 'Commit' 11) || return 1
  read -r x y <<<"$coords"
  (( x >= 1010 && x <= 1220 && y >= 155 && y <= 388 )) || return 1
  xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<10; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-open.png" || return 1
    if commit_preview_rows_in_frame "$prefix-open.png" &&
       commit_preview_fields_in_frame "$prefix-open.png" "$app"; then break; fi
    sleep 0.25
  done
  (( tick < 10 )) || return 1
  xdotool key --clearmodifiers Escape || return 1
  for ((tick=0; tick<9; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-closed.png" || return 1
    if ! settings_phrase "$prefix-closed.png" "$modal" 'Commit changes' 11 >/dev/null &&
       settings_phrase "$prefix-closed.png" "$details" 'Changes' 11 >/dev/null; then break; fi
    sleep 0.23
  done
  (( tick < 9 )) || return 1
  printf '%s\n' 'The real Git menu opened Commit changes with both exact untracked fixture paths and +0/-0 per row, plus the message field. Closed without executing. This does not certify the dialog layout.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

branch_totals_in_frame() {
  local frame=$1 label base x y bx by tokens crop='253x260+1001+84'
  label=$(settings_phrase "$frame" "$crop" 'Changes' 11) || return 1
  base=$(settings_phrase "$frame" "$crop" 'vs main' 11) || return 1
  read -r x y <<<"$label"; read -r bx by <<<"$base"
  (( x >= 1018 && x <= 1110 && bx > x && bx <= 1180 && y >= 105 && y <= 342 &&
     by >= y - 4 && by <= y + 4 )) || return 1
  tokens=$("${transform[@]}" "$frame" -crop "75x24+1185+$((y - 12))" +repage \
    -filter point -resize 600% -colorspace gray png:- | \
    tesseract stdin stdout --psm 7 -c 'tessedit_char_whitelist=+0123456789-' 2>/dev/null | tr -d '[:space:]')
  [[ "$tokens" == '+3-1' ]]
}

capture_native_branch_totals() {
  local window=$1 app=$2 frame="$out/$2-branch-totals.png" tick
  for ((tick=0; tick<8; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if branch_totals_in_frame "$frame"; then
      printf '%s\n' 'Exact Details row: Changes vs main, +3 and -1.' >"$out/$app-branch-totals-notes.txt" || return 1
      rm -f -- "$out/$app-branch-totals-unverified"
      return
    fi
    sleep 0.28
  done
  return 1
}

breakdown_counts_in_frame() {
  local frame=$1 pane=$2 anchor_y=$3 docs total dx dy tx ty x w n digits
  docs=$(settings_phrase "$frame" "$pane" 'Docs' 11) || return 1
  total=$(settings_phrase "$frame" "$pane" 'Total' 11) || return 1
  read -r dx dy <<<"$docs"; read -r tx ty <<<"$total"
  # The paired archived reference places Docs 33 px below the ink center
  # of Changes. The old Butler popup started at the row center (+18 to
  # the Docs line), so opening alone did not establish placement parity.
  (( dx >= 1007 && dx <= 1190 && tx >= dx - 7 && tx <= dx + 7 &&
     dy >= anchor_y + 27 && dy <= anchor_y + 43 &&
     ty >= dy + 19 && ty <= dy + 32 )) || return 1
  for n in "$dy" "$ty"; do
    x=$((dx + 15)); w=$((1268 - x))
    (( w <= 88 )) || w=88
    digits=$("${transform[@]}" "$frame" -crop "${w}x19+${x}+$((n - 9))" +repage \
      -resize 800% -colorspace gray -contrast-stretch 0.5%x0.5% png:- | \
      tesseract stdin stdout --psm 7 -c 'tessedit_char_whitelist=+0123456789-' 2>/dev/null | tr -d '[:space:]') || return 1
    [[ "$digits" == '+3-1' ]] || return 1
  done
}

capture_native_branch_breakdown() {
  local window=$1 app=$2 prefix="$out/$2-branch-breakdown"
  local marker="$out/$2-branch-breakdown-unverified" origin coords x y pane tick
  touch "$marker" || return 1
  origin="$out/$app-branch-totals.png"
  coords=$(settings_phrase "$origin" '253x260+1001+84' 'Changes' 11) || return 1
  read -r x y <<<"$coords"
  (( x >= 1018 && x <= 1110 && y >= 105 && y <= 342 )) || return 1
  pane="280x114+987+$((y + 16))"
  ! settings_phrase "$origin" "$pane" 'Docs' 11 >/dev/null &&
    ! settings_phrase "$origin" "$pane" 'Total' 11 >/dev/null || return 1
  xdotool windowfocus "$window" mousemove --window "$window" 1238 "$y" || return 1
  for ((tick=0; tick<11; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-open.png" || return 1
    if breakdown_counts_in_frame "$prefix-open.png" "$pane" "$y" &&
       ! settings_phrase "$prefix-open.png" "$pane" 'Code' 11 >/dev/null &&
       ! settings_phrase "$prefix-open.png" "$pane" 'Tests' 11 >/dev/null &&
       ! settings_phrase "$prefix-open.png" "$pane" 'Mocks' 11 >/dev/null &&
       ! settings_phrase "$prefix-open.png" "$pane" 'Generated' 11 >/dev/null; then break; fi
    sleep 0.30
  done
  (( tick < 11 )) || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<9; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-closed.png" || return 1
    if ! settings_phrase "$prefix-closed.png" "$pane" 'Docs' 11 >/dev/null &&
       ! settings_phrase "$prefix-closed.png" "$pane" 'Total' 11 >/dev/null &&
       branch_totals_in_frame "$prefix-closed.png"; then break; fi
    sleep 0.25
  done
  (( tick < 9 )) || return 1
  printf '%s\n' 'Hover placed Docs +3/-1 and Total +3/-1 below the trigger edge, then dismissed while preserving the Details total.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

# Read the two exact fixture lines in order, in separate line-height crops.
# Both archived review panes in run 46232953481 paint them at y112 and
# y132, but whole-pane OCR loses Butler's text against saturated diff colors.
committed_review_lines() {
  local frame=$1 row_y=$2 pane=$3 offset delta y
  if settings_phrase "$frame" "$pane" 'Vermilion before review' 11 >/dev/null &&
     settings_phrase "$frame" "$pane" 'Turquoise after review' 11 >/dev/null; then
    return 0
  fi
  for delta in 0 -2 2 -4 4; do
    offset=$((row_y + delta))
    (( offset >= 68 && offset <= 196 )) || continue
    y=$((offset + 17))
    if settings_phrase "$frame" "220x19+774+$y" 'Vermilion before review' 7 red 400% >/dev/null &&
       settings_phrase "$frame" "220x19+774+$((y + 20))" 'Turquoise after review' 7 red 400% >/dev/null; then
      return 0
    fi
  done
  return 1
}

# A short, disposable commit is the only data source. A successful native
# proof requires actual commit content in the expanded diff, not a header.
request_reference_review_styles() {
  local bridge=$1 kind=$2 pass request
  [[ -n "$bridge" && -f "$bridge" && ( "$kind" == committed || "$kind" == working ||
       "$kind" == scopeMenu || "$kind" == commitMenu ) ]] || return 0
  request="$bridge.review-style-$kind"
  : >"$request" || return 0
  for ((pass=0; pass<10; pass++)); do
    [[ ! -f "$request.done" ]] || break
    sleep 0.12
  done
  rm -f -- "$request"
}

capture_native_committed_review() {
  local window=$1 app=$2 prefix="$out/$2-committed-review" marker="$out/$2-committed-review-unverified"
  local bridge=${3:-}
  local header='520x100+740+0' pane='534x280+742+32'
  local coords x y tick
  touch "$marker" || return 1
  click_project_control "$window" "$prefix-details.png" '265x290+994+54' 'Changes' 11 || return 1
  click_project_control "$window" "$prefix-scope.png" '290x30+742+40' 'Changes' 11 || return 1
  coords=$(await_project_phrase "$window" "$prefix-commits.png" "$pane" 'Commits' 11) || return 1
  if [[ "$app" == t3 ]]; then request_reference_review_styles "$bridge" scopeMenu || true; fi
  read -r x y <<<"$coords"
  xdotool mousemove --window "$window" "$x" "$y" || return 1
  local hover_marker="$out/$app-committed-hover-unverified" activation=hover
  # The 350px commit list may flip to the left of the scope menu. Search
  # both possible sides in the same captured frame, never a transcript row.
  local left=$((x - 365)) top=$((y - 22)) menu_pane
  (( left >= 8 && top >= 32 && x >= 750 && x <= 1080 )) || return 1
  menu_pane="$((1276 - left))x238+$left+$top"
  ! settings_phrase "$prefix-commits.png" "$menu_pane" 'Amber review checkpoint' 11 >/dev/null || return 1
  touch "$hover_marker" || return 1
  if coords=$(await_project_phrase "$window" "$prefix-list.png" "$menu_pane" 'Amber review checkpoint' 11); then
    rm -f -- "$hover_marker" || return 1
  else
    # Both applications support explicitly activating Commits too. Preserve
    # the unanswered hover result while independently testing the click.
    cp -- "$prefix-list.png" "$prefix-hover.png" || return 1
    coords=$(settings_phrase "$prefix-hover.png" '175x40+743+181' 'Commits' 11) || return 1
    read -r x y <<<"$coords"
    (( x >= 750 && x <= 880 && y >= 185 && y <= 220 )) || return 1
    xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
    coords=$(await_project_phrase "$window" "$prefix-list.png" "$menu_pane" 'Amber review checkpoint' 11) || return 1
    activation=click
  fi
  printf 'commit_submenu_activation=%s\n' "$activation" >"$prefix-menu-activation.txt" || return 1
  if [[ "$app" == t3 ]]; then request_reference_review_styles "$bridge" commitMenu || true; fi
  read -r x y <<<"$coords"
  xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
  for ((tick=0; tick<14; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-commit.png" || return 1
    if settings_phrase "$prefix-commit.png" "$header" 'Amber review checkpoint' 11 >/dev/null &&
       coords=$(settings_phrase "$prefix-commit.png" "$pane" 'review-note.txt' 11); then break; fi
    sleep 0.30
  done
  (( tick < 14 )) || return 1
  read -r x y <<<"$coords"
  # The narrow caret is the leading affordance; the filename button opens
  # the working file. Scope the click to the first row of the fixture.
  ((x >= 770 && x <= 1095)) || return 1
  if [[ "$app" == t3 ]]; then
    (( y >= 70 && y <= 196 )) || return 1
    x=758
  else
    # Commit 1391503 archived the first Butler file row at y57. Keep
    # the fixture exact while the reference's two-row chrome is ported.
    (( y >= 44 && y <= 196 )) || return 1
    x=764
  fi
  xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
  for ((tick=0; tick<14; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-expanded.png" || return 1
    if committed_review_lines "$prefix-expanded.png" "$y" "$pane"; then break; fi
    sleep 0.30
  done
  (( tick < 14 )) || return 1
  # StyledDiffCodeView fades a newly mounted diff over 200 ms. Move off
  # the file's collapse control, then prove the settled, unhovered frame.
  xdotool mousemove --window "$window" 1200 470 || return 1
  sleep 0.30
  "${capture[@]}" -window "$window" "$prefix-expanded.png" || return 1
  committed_review_lines "$prefix-expanded.png" "$y" "$pane" || return 1
  printf '%s\n' 'Opened the named commit, expanded its exact file and read both committed line versions.' > "$prefix-notes.txt" || return 1
  rm -f -- "$marker" || return 1
  if [[ "$app" == t3 ]]; then request_reference_review_styles "$bridge" committed || true; fi
  return 0
}

review_find_count() {
  local frame=$1 expected=$2 count query
  # Both pieces must be on the one measured toolbar row. Whole-pane OCR
  # split the small counter even when the two applications got the count right.
  count=$("${transform[@]}" "$frame" -crop '54x24+1148+126' +repage -filter point -resize 600% -colorspace gray png:- |
    tesseract stdin stdout --psm 7 -c 'tessedit_char_whitelist=0123456789of' 2>/dev/null | tr -d '[:space:]')
  [[ "$count" == "${expected}of2" ]] || return 1
  query=$("${transform[@]}" "$frame" -crop '75x24+951+126' +repage -filter point -resize 600% -colorspace gray png:- |
    tesseract stdin stdout --psm 7 -c 'tessedit_char_whitelist=reviw' 2>/dev/null | tr -d '[:space:]')
  [[ "$query" == review ]]
}

review_find_highlights() {
  local frame=$1 expected=$2
  "${transform[@]}" "$frame" -crop '36x37+904+113' +repage -alpha off -depth 8 RGB:- |
    python3 -c '
import sys
b = sys.stdin.buffer.read()
if len(b) != 36 * 37 * 3:
    sys.exit(1)
def counts(x0, y0, y1):
    blue, orange = 0, 0
    for y in range(y0, y1):
        for x in range(x0, 35):
            i = (y * 36 + x) * 3
            r, g, c = b[i:i+3]
            blue += 110 <= r <= 180 and 175 <= g <= 228 and c >= 225 and c-g >= 12
            orange += r >= 213 and 155 <= g <= 220 and 95 <= c <= 175 and r-g > 20 and g-c > 25
    return blue, orange
a, d = counts(12, 0, 17), counts(6, 19, 37)
expected = sys.argv[1]
ok = (a[0] >= 60 and a[1] < 12 and d[0] < 12 and d[1] >= 60) if expected == "1" else (
    a[0] < 12 and a[1] >= 60 and d[0] >= 60 and d[1] < 12) if expected == "2" else max(a + d) < 12
sys.exit(0 if ok else 1)
' "$expected"
}

await_review_find_state() {
  local window=$1 frame=$2 expected=$3 tick
  for ((tick=0; tick<8; tick++)); do
    "${capture[@]}" -window "$window" "$frame" || return 1
    if review_find_count "$frame" "$expected" && review_find_highlights "$frame" "$expected"; then
      return 0
    fi
    sleep 0.23
  done
  return 1
}

capture_native_diff_find() {
  local window=$1 app=$2 prefix="$out/$2-committed-find"
  local marker="$out/$2-committed-find-unverified" body='260x165+774+93'
  local coords x y tick
  touch "$marker" || return 1
  cp -- "$out/$app-committed-review-expanded.png" "$prefix-before.png" || return 1
  ! review_find_count "$prefix-before.png" 1 && review_find_highlights "$prefix-before.png" closed || return 1
  coords=$(settings_phrase "$prefix-before.png" "$body" 'Vermilion before review' 11) ||
    coords=$(settings_phrase "$prefix-before.png" "$body" 'Vermilion before review' 6 red 400%) || return 1
  read -r x y <<<"$coords"
  (( x > 779 && x <= 1040 && y > 100 && y < 220 )) || return 1
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 key --clearmodifiers ctrl+f || return 1
  sleep 0.25
  xdotool type --clearmodifiers --delay 40 'review' || return 1
  xdotool mousemove 1390 890 || return 1
  await_review_find_state "$window" "$prefix-first.png" 1 || return 1
  xdotool key --clearmodifiers Return || return 1
  await_review_find_state "$window" "$prefix-next.png" 2 || return 1
  xdotool key --clearmodifiers Return || return 1
  await_review_find_state "$window" "$prefix-wrap.png" 1 || return 1
  xdotool key --clearmodifiers Escape || return 1
  for ((tick=0; tick<9; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-closed.png" || return 1
    if ! review_find_count "$prefix-closed.png" 1 &&
       review_find_highlights "$prefix-closed.png" closed &&
       committed_review_lines "$prefix-closed.png" 94 "$body"; then break; fi
    sleep 0.23
  done
  (( tick < 9 )) || return 1
  printf '%s\n' 'Real Diff Find verified the exact input, counter, first and second highlight, wrap and Escape.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

capture_native_review_context() {
  local window=$1 app=$2 prefix="$out/$2-committed-context"
  local marker="$out/$2-committed-context-unverified"
  local pane='530x390+744+89' controls='370x177+744+134' coordinates x y tick
  local first='Quartz context sentinel' second='Slate context ending'
  touch "$marker" || return 1
  cp -- "$out/$app-committed-review-expanded.png" "$prefix-before.png" || return 1
  ! settings_phrase "$prefix-before.png" "$pane" "$first" 6 >/dev/null &&
    ! settings_phrase "$prefix-before.png" "$pane" "$second" 6 >/dev/null || return 1
  coordinates=$(settings_phrase "$prefix-before.png" "$controls" 'More unchanged context may be available' 11) ||
    coordinates=$(settings_phrase "$prefix-before.png" "$controls" 'More unchanged context may be available' 6) || return 1
  read -r x y <<<"$coordinates"
  (( x >= 782 && x <= 1030 && y >= 150 && y <= 245 )) || return 1
  # The text is deliberately not clicked; the real expand glyph sits in the
  # separate lane immediately to its left, inside the measured file pane.
  xdotool windowfocus "$window" mousemove --window "$window" 764 "$y" click 1 || return 1
  xdotool mousemove 1390 890 || return 1
  for ((tick=0; tick<14; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-after.png" || return 1
    if settings_phrase "$prefix-after.png" "$pane" "$first" 6 >/dev/null &&
       settings_phrase "$prefix-after.png" "$pane" "$second" 6 >/dev/null &&
       ! settings_phrase "$prefix-after.png" "$controls" 'More unchanged context may be available' 6 >/dev/null; then break; fi
    sleep 0.30
  done
  (( tick < 14 )) || return 1
  printf '%s\n' 'Expanded the real trailing context control; both exact previously hidden lines appeared.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

working_review_line() {
  local frame=$1 pane=$2 row_y=$3 phrase=${4:-Golden working draft} delta y
  if settings_phrase "$frame" "$pane" "$phrase" 11 >/dev/null; then return 0; fi
  for delta in 0 -2 2 -4 4; do
    y=$((row_y + 17 + delta))
    (( y >= 85 && y <= 217 )) || continue
    if settings_phrase "$frame" "220x19+774+$y" "$phrase" 7 red 400% >/dev/null; then return 0; fi
  done
  return 1
}

capture_native_worktree_review() {
  local window=$1 app=$2 prefix="$out/$2-working-review" marker="$out/$2-working-review-unverified"
  local bridge=${3:-}
  local header='520x100+740+0' pane='534x280+742+32' coords x y tick
  touch "$marker" || return 1
  # The committed line proof is independent: use either this fixture's
  # exact selected commit or the unmodified Changes scope control.
  "${capture[@]}" -window "$window" "$prefix-scope.png" || return 1
  if ! coords=$(settings_phrase "$prefix-scope.png" '290x30+742+40' 'Amber review checkpoint' 11) &&
     ! coords=$(settings_phrase "$prefix-scope.png" '290x30+742+40' 'Changes' 11); then
    click_project_control "$window" "$prefix-details.png" '265x290+994+54' 'Changes' 11 || return 1
    coords=$(await_project_phrase "$window" "$prefix-scope.png" '290x30+742+40' 'Changes' 11) || return 1
  fi
  read -r x y <<<"$coords"
  (( x >= 744 && x <= 1032 && y >= 40 && y <= 70 )) || return 1
  # An earlier optional commit probe can stop with the popup still open.
  # Do not toggle that known-open popup shut before trying Uncommitted.
  local awake_scope="320x150+$((x - 26))+70"
  if ! settings_phrase "$prefix-scope.png" "$awake_scope" 'Uncommitted' 11 >/dev/null; then
    xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
  fi
  click_project_control "$window" "$prefix-select.png" "$pane" 'Uncommitted' 11 || return 1
  for ((tick=0; tick<14; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-listed.png" || return 1
    if settings_phrase "$prefix-listed.png" "$header" 'Uncommitted' 11 >/dev/null &&
       coords=$(settings_phrase "$prefix-listed.png" "$pane" 'working-review.txt' 11); then break; fi
    sleep 0.30
  done
  ((tick < 14)) || return 1
  read -r x y <<<"$coords"
  ((x >= 770 && x <= 1095 && y >= 70 && y <= 196)) || return 1
  if [[ "$app" == t3 ]]; then x=758; else x=764; fi
  xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
  for ((tick=0; tick<14; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-expanded.png" || return 1
    if working_review_line "$prefix-expanded.png" "$pane" "$y"; then break; fi
    sleep 0.30
  done
  ((tick < 14)) || return 1
  xdotool mousemove --window "$window" 1200 470 || return 1
  sleep 0.30
  "${capture[@]}" -window "$window" "$prefix-expanded.png" || return 1
  working_review_line "$prefix-expanded.png" "$pane" "$y" || return 1
  printf '%s\n' 'Uncommitted listed and expanded the exact untracked fixture against HEAD.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker" || return 1
  if [[ "$app" == t3 ]]; then request_reference_review_styles "$bridge" working || true; fi
}

capture_native_multiple_review_files() {
  local window=$1 app=$2 prefix="$out/$2-working-multiple" marker="$out/$2-working-multiple-unverified"
  local pane='534x280+742+32' coordinates x y first_y tick
  touch "$marker" || return 1
  "${capture[@]}" -window "$window" "$prefix-one.png" || return 1
  coordinates=$(settings_phrase "$prefix-one.png" "$pane" 'working-review.txt' 11) || return 1
  read -r x first_y <<<"$coordinates"
  working_review_line "$prefix-one.png" "$pane" "$first_y" || return 1
  coordinates=$(settings_phrase "$prefix-one.png" "$pane" 'zz-review-file.txt' 11) ||
    coordinates=$(settings_phrase "$prefix-one.png" "$pane" 'zz-review-file.txt' 6) || return 1
  read -r x y <<<"$coordinates"
  (( x >= 770 && x <= 1095 && y > first_y && y <= 196 )) || return 1
  # The collapsed state is the negative. Never accept a second body
  # already present before activating its own file's leading caret.
  ! working_review_line "$prefix-one.png" "$pane" "$y" 'Cobalt second review line' || return 1
  if [[ "$app" == t3 ]]; then x=758; else x=764; fi
  xdotool mousemove --window "$window" "$x" "$y" click 1 || return 1
  for ((tick=0; tick<14; tick++)); do
    "${capture[@]}" -window "$window" "$prefix-both.png" || return 1
    if working_review_line "$prefix-both.png" "$pane" "$first_y" &&
       working_review_line "$prefix-both.png" "$pane" "$y" 'Cobalt second review line'; then break; fi
    sleep 0.30
  done
  ((tick < 14)) || return 1
  xdotool mousemove --window "$window" 1200 470 || return 1
  sleep 0.30
  "${capture[@]}" -window "$window" "$prefix-both.png" || return 1
  working_review_line "$prefix-both.png" "$pane" "$first_y" &&
    working_review_line "$prefix-both.png" "$pane" "$y" 'Cobalt second review line' || return 1
  printf '%s\n' 'Expanded two exact Uncommitted files and saw both bodies in the same frame.' >"$prefix-notes.txt" || return 1
  rm -f -- "$marker"
}

# Measure actual opaque mark pixels only in the verified two-line review.
# A row filled with the highlight color fails: both bounding boxes must
# cover only the known changed word range, not the neutral " review".
review_toolbar_has_no_overflow() {
  local frame=$1
  # Flutter and Incular debug mode paint the right edge of an overflowing
  # row with diagonal yellow/black stripes. This header has no yellow UI.
  "${transform[@]}" "$frame" -crop '104x28+1176+40' +repage -alpha off -depth 8 RGB:- |
    python3 -c '
import sys
rgb = sys.stdin.buffer.read()
if len(rgb) != 104 * 28 * 3:
    sys.exit(1)
yellow = sum(r >= 225 and g >= 225 and b <= 95
             for r, g, b in zip(rgb[::3], rgb[1::3], rgb[2::3]))
sys.exit(0 if yellow < 6 else 1)
'
}

review_word_pixels() {
  local file=$1
  [[ -f "$file" && $("${identify[@]}" -format '%wx%h' "$file") == 1280x800 ]] || return 1
  "${transform[@]}" "$file" -crop '365x58+775+103' +repage -alpha off -depth 8 RGB:- |
    python3 -c '
import json, sys
w, h = 365, 58
data = sys.stdin.buffer.read()
if len(data) != w * h * 3:
    sys.exit(1)
result = {}
for name, rgb, expected_width in (
    ("deletion", bytes((248, 211, 212)), 125),
    ("addition", bytes((204, 236, 223)), 117),
):
    pts = [(i % w, i // w) for i in range(w * h) if data[3*i:3*i+3] == rgb]
    if len(pts) < 300:
        sys.exit(1)
    xs, ys = zip(*pts)
    span = max(xs) - min(xs) + 1
    tall = max(ys) - min(ys) + 1
    if not (0 <= min(xs) <= 12 and abs(span - expected_width) <= 5 and 12 <= tall <= 23):
        sys.exit(1)
    result[name] = {"x": min(xs) + 775, "y": min(ys) + 103, "width": span,
                    "height": tall, "opaque_pixels": len(pts)}
if abs(result["addition"]["y"] - result["deletion"]["y"] - 20) > 2:
    sys.exit(1)
print(json.dumps(result, sort_keys=True))
'
}

append_review_context_fixture() {
  # Match these bytes in both revisions. Git's default three context lines
  # don't include the two separate sentinels.
  printf '%s\n' 'Common stable line two' 'Common stable line three' 'Common stable line four' \
    'Quartz context sentinel' 'Common stable line six' 'Common stable line seven' \
    'Slate context ending'
}

verify_native_branch_details() {
  local source=$1 app name runtime binary before after repo git_home fingerprint
  local branch='copperleaf' fixture_sha='e65f15f89a847a264cf4366cd7bcdc31cef1d5fbfd07707ed497cc0f045357b5'
  local notes="$out/branch-details-capture-notes.txt"
  touch "$out/t3-branch-details-unverified" "$out/butler-branch-details-unverified" \
    "$out/branch-details-pair-unverified" "$out/committed-review-pair-unverified" \
    "$out/working-review-pair-unverified" "$out/working-multiple-pair-unverified" \
    "$out/committed-review-word-marks-unverified" "$out/committed-context-pair-unverified" \
    "$out/t3-committed-context-unverified" "$out/butler-committed-context-unverified" \
    "$out/t3-committed-hover-unverified" "$out/butler-committed-hover-unverified" \
    "$out/t3-branch-totals-unverified" "$out/butler-branch-totals-unverified" \
    "$out/branch-totals-pair-unverified" "$out/committed-toolbar-pair-unverified" \
    "$out/committed-find-pair-unverified" "$out/t3-committed-find-unverified" \
    "$out/butler-committed-find-unverified" "$out/t3-commit-preview-unverified" \
    "$out/butler-commit-preview-unverified" "$out/commit-preview-pair-unverified" \
    "$out/t3-branch-breakdown-unverified" "$out/butler-branch-breakdown-unverified" \
    "$out/branch-breakdown-pair-unverified" || return 1
  printf '%s\n' \
    'Optional native branch details at 1280×800: the same local synthetic Git worktree in both apps.' \
    "The disposable repository uses actual refs/heads/$branch, one change from main, two immutable untracked fixtures, and no upstream or remotes." \
    "Pinned T3 v0.1.11 source SQLite SHA256: $fixture_sha. Only its copied project path is set." \
    'The original non-repository reference is the negative control. Interaction stays in disposable fixtures; no branch mutation or live provider is used.' \
    >"$notes" || return 1
  [[ -f "$source" ]] || { echo 'Pinned input missing; branch comparison remains unverified.' >>"$notes"; return 1; }
  repo=$(mktemp -d "$tmp/shared-branch-fixture.XXXXXX") || return 1
  repo=$(realpath -e -- "$repo") || return 1
  git_home="$tmp/branch-git-home"
  mkdir -m 700 -- "$git_home" || return 1
  branch_fixture_git "$git_home" init --quiet --template= --initial-branch=main "$repo" || return 1
  { printf '%s\n' 'Vermilion before review'; append_review_context_fixture; } >"$repo/review-note.txt" || return 1
  branch_fixture_git "$git_home" -C "$repo" add -- review-note.txt || return 1
  branch_fixture_git "$git_home" -C "$repo" -c user.name='Native Fixture' -c user.email='fixture@example.invalid' \
    commit --quiet --no-gpg-sign -m 'Synthetic base' || return 1
  branch_fixture_git "$git_home" -C "$repo" checkout --quiet -b "$branch" || return 1
  { printf '%s\n' 'Turquoise after review'; append_review_context_fixture; } >"$repo/review-note.txt" || return 1
  branch_fixture_git "$git_home" -C "$repo" add -- review-note.txt || return 1
  branch_fixture_git "$git_home" -C "$repo" -c user.name='Native Fixture' -c user.email='fixture@example.invalid' \
    commit --quiet --no-gpg-sign -m 'Amber review checkpoint' || return 1
  printf '%s\n' 'Golden working draft' >"$repo/working-review.txt" || return 1
  printf '%s\n' 'Cobalt second review line' >"$repo/zz-review-file.txt" || return 1
  fingerprint=$(branch_fixture_snapshot "$git_home" "$repo" "$branch") || return 1
  for app in t3 butler; do
    local control="$out/$app-thread-find-transcript.png"
    if [[ ! -f "$control" || $("${identify[@]}" -format '%wx%h' "$control") != '1280x800' ]] ||
       ! thread_find_transcript "$app" "$control" || branch_details_ref "$control" "$branch"; then
      printf '%s: verified non-repository negative control unavailable\n' "$app" | tee -a "$notes" >&2
      continue
    fi
    name="$app-branch-details"
    runtime=$(realpath -m -- "$tmp/$name") || return 1
    mkdir -p -m 700 "$runtime/home" || return 1
    if [[ "$app" == t3 ]]; then
      local db="$runtime/t3-code/userdata/statev2.sqlite"
      mkdir -p -m 700 "$runtime/t3-code/userdata" &&
        cp -- "$source" "$db" &&
        printf '%s  %s\n' "$fixture_sha" "$db" | sha256sum --check --status &&
        point_t3_branch_fixture_at_repo "$db" "$repo" || continue
      binary="$t3/t3code"
    else
      binary="$butler"
      seed_butler_thread_find "$runtime" "$repo" || continue
      before=$(sha256sum -- "$runtime/state/butler/local-projects" "$runtime/state/butler/threads/"*.json) || continue
    fi
    HOME="$runtime/home" T3CODE_HOME="$runtime/t3-code" T3CODE_TELEMETRY_ENABLED=false \
      T3CODE_DISABLE_AUTO_UPDATE=true GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 \
      GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_OPTIONAL_LOCKS=0 GIT_NO_LAZY_FETCH=1 \
      BRANCH_DETAILS_REF="$branch" CAPTURE_PROFILE="$name" capture_one "$name" "$binary"
    local rc=$?
    after=$(branch_fixture_snapshot "$git_home" "$repo" "$branch") || return 1
    if [[ "$fingerprint" != "$after" ]]; then
      echo 'Reference checkout changed; branch comparison invalid.' | tee -a "$notes" >&2
      return 1
    fi
    if (( rc != 0 )); then
      printf '%s: optional branch details incomplete; see its unverified marker\n' "$app" | tee -a "$notes" >&2
      continue
    fi
    if [[ "$app" == butler ]]; then
      after=$(sha256sum -- "$runtime/state/butler/local-projects" "$runtime/state/butler/threads/"*.json) || continue
      [[ "$before" == "$after" && ! -e "$runtime/state/butler/scratch" ]] || continue
    fi
    rm -f -- "$out/$name-unverified" || return 1
    printf '%s: verified selected transcript and exact local branch in the native details panel\n' "$app" | tee -a "$notes"
  done
  [[ ! -e "$out/t3-branch-details-unverified" && ! -e "$out/butler-branch-details-unverified" ]] || return 1
  compare_frames t3-branch-details-open butler-branch-details-open branch-details-open || return 1
  rm -f -- "$out/branch-details-pair-unverified" || return 1
  echo 'Branch details: verified same-fixture native route pair (raw diagnostic diff).' | tee -a "$notes"
  if [[ ! -e "$out/t3-commit-preview-unverified" && ! -e "$out/butler-commit-preview-unverified" ]] &&
     cmp -s -- "$out/t3-commit-preview-notes.txt" "$out/butler-commit-preview-notes.txt" &&
     compare_frames t3-commit-preview-open butler-commit-preview-open commit-preview-open '555x555+355+106'; then
    rm -f -- "$out/commit-preview-pair-unverified" || return 1
    echo 'Commit dialog: both exact file rows and message field verified; no submit was attempted.' >>"$notes"
  fi
  if [[ ! -e "$out/t3-branch-totals-unverified" && ! -e "$out/butler-branch-totals-unverified" ]] &&
     cmp -s -- "$out/t3-branch-totals-notes.txt" "$out/butler-branch-totals-notes.txt" &&
     compare_frames t3-branch-totals butler-branch-totals branch-totals '280x300+990+52'; then
    rm -f -- "$out/branch-totals-pair-unverified" || return 1
    echo 'Branch line totals: both Details panels verified vs main, +3/-1, for the unchanged fixture.' >>"$notes"
    if [[ ! -e "$out/t3-branch-breakdown-unverified" && ! -e "$out/butler-branch-breakdown-unverified" ]] &&
       cmp -s -- "$out/t3-branch-breakdown-notes.txt" "$out/butler-branch-breakdown-notes.txt" &&
       compare_frames t3-branch-breakdown-open butler-branch-breakdown-open branch-breakdown-open '288x338+987+70'; then
      rm -f -- "$out/branch-breakdown-pair-unverified" || return 1
      echo 'Details breakdown: both apps verified Docs +3/-1 and Total +3/-1 in a popup below the trigger edge, then dismissal.' >>"$notes"
    fi
  fi
  if [[ ! -e "$out/t3-committed-review-unverified" && ! -e "$out/butler-committed-review-unverified" ]] &&
     cmp -s -- "$out/t3-committed-review-notes.txt" "$out/butler-committed-review-notes.txt" &&
     compare_frames t3-committed-review-expanded butler-committed-review-expanded committed-review-expanded '530x259+744+40'; then
    rm -f -- "$out/committed-review-pair-unverified" || return 1
    if review_toolbar_has_no_overflow "$out/t3-committed-review-expanded.png" &&
       review_toolbar_has_no_overflow "$out/butler-committed-review-expanded.png" &&
       compare_frames t3-committed-review-expanded butler-committed-review-expanded committed-toolbar '539x28+741+40'; then
      rm -f -- "$out/committed-toolbar-pair-unverified" || return 1
      echo 'Committed toolbar: no debug overflow stripes in either verified frame.' >>"$notes"
    fi
    if [[ ! -e "$out/t3-committed-find-unverified" && ! -e "$out/butler-committed-find-unverified" ]] &&
       cmp -s -- "$out/t3-committed-find-notes.txt" "$out/butler-committed-find-notes.txt"; then
      local step paired_find=true
      for step in first next wrap closed; do
        if ! compare_frames "t3-committed-find-$step" "butler-committed-find-$step" "committed-find-$step" '539x220+741+80'; then
          paired_find=false
        fi
      done
      if [[ "$paired_find" == true ]]; then
        rm -f -- "$out/committed-find-pair-unverified" || return 1
        echo 'Committed native Find: both panes verified exact query, counter, active-row highlight, navigation and close.' >>"$notes"
      fi
    fi
    if review_word_pixels "$out/t3-committed-review-expanded.png" >"$out/t3-committed-review-word-marks.json" &&
       review_word_pixels "$out/butler-committed-review-expanded.png" >"$out/butler-committed-review-word-marks.json" &&
       ! review_word_pixels "$out/t3-committed-review-commit.png" >/dev/null &&
       ! review_word_pixels "$out/butler-committed-review-commit.png" >/dev/null; then
      rm -f -- "$out/committed-review-word-marks-unverified" || return 1
      echo 'Committed review: both narrow word spans painted; neither appeared in the collapsed controls.' >>"$notes"
    fi
  fi
  if [[ ! -e "$out/committed-review-pair-unverified" && ! -e "$out/t3-committed-context-unverified" &&
        ! -e "$out/butler-committed-context-unverified" ]] &&
     cmp -s -- "$out/t3-committed-context-notes.txt" "$out/butler-committed-context-notes.txt" &&
     compare_frames t3-committed-context-after butler-committed-context-after committed-context-after '530x390+744+89'; then
    rm -f -- "$out/committed-context-pair-unverified" || return 1
  fi
  if [[ ! -e "$out/t3-working-review-unverified" && ! -e "$out/butler-working-review-unverified" ]] &&
     cmp -s -- "$out/t3-working-review-notes.txt" "$out/butler-working-review-notes.txt" &&
     compare_frames t3-working-review-expanded butler-working-review-expanded working-review-expanded '530x259+744+40'; then
    rm -f -- "$out/working-review-pair-unverified" || return 1
  fi
  if [[ ! -e "$out/t3-working-multiple-unverified" && ! -e "$out/butler-working-multiple-unverified" ]] &&
     cmp -s -- "$out/t3-working-multiple-notes.txt" "$out/butler-working-multiple-notes.txt" &&
     compare_frames t3-working-multiple-both butler-working-multiple-both working-multiple-both '530x259+744+40'; then
    rm -f -- "$out/working-multiple-pair-unverified" || return 1
  fi
}

set_t3_markdown_fixture_reply() {
  python3 - "$1" "$2" <<'PY'
from pathlib import Path
import sqlite3
import sys

database, reply = sys.argv[1:]
old = "The release opens and shows this thread."
with sqlite3.connect(Path(database).resolve(strict=True).as_uri() + "?mode=rw", uri=True) as db:
    # Exactly one assistant message, represented in five pinned copies.
    # The renderer can hydrate text from messages; Find reads the turn item.
    # The normal SQLite trigger refreshes its derived search index.
    statements = (
        ("UPDATE projection_thread_messages SET text = ? WHERE thread_id = 'launch-check-thread' "
         "AND message_id = 'launch-check-assistant' AND role = 'assistant' AND text = ?"),
        ("UPDATE orchestration_v2_projection_messages SET payload_json = json_set(payload_json, '$.text', ?) "
         "WHERE thread_id = 'launch-check-thread' AND message_id = 'launch-check-assistant' "
         "AND role = 'assistant' AND json_extract(payload_json, '$.text') = ?"),
        ("UPDATE orchestration_v2_projection_turn_items SET payload_json = json_set(payload_json, '$.text', ?) "
         "WHERE thread_id = 'launch-check-thread' AND turn_item_id = 'migration:v1:turn-item:launch-check-assistant' "
         "AND type = 'assistant_message' AND json_extract(payload_json, '$.messageId') = 'launch-check-assistant' "
         "AND json_extract(payload_json, '$.text') = ?"),
        ("UPDATE orchestration_events SET payload_json = json_set(payload_json, '$.text', ?) "
         "WHERE stream_id = 'launch-check-thread' AND application_event_version = 2 AND sequence = 8 "
         "AND event_type = 'message.updated' AND json_extract(payload_json, '$.id') = 'launch-check-assistant' "
         "AND json_extract(payload_json, '$.text') = ?"),
        ("UPDATE orchestration_events SET payload_json = json_set(payload_json, '$.text', ?) "
         "WHERE stream_id = 'launch-check-thread' AND application_event_version = 2 AND sequence = 9 "
         "AND event_type = 'turn-item.updated' AND json_extract(payload_json, '$.messageId') = 'launch-check-assistant' "
         "AND json_extract(payload_json, '$.text') = ?"),
    )
    for statement in statements:
        if db.execute(statement, (reply, old)).rowcount != 1:
            raise ValueError("Unexpected pinned assistant text; rolled back")
PY
}

markdown_fixture_body() {
  local app=$1 file=$2 phase=$3 channel=gray user_crop first second
  local assistant_crop='373x136+296+104'
  case "$app" in
    t3)
      user_crop='220x41+753+64'
      ;;
    butler) user_crop='220x42+753+60' ;;
    *) return 1 ;;
  esac
  # Both apps paint a warm highlight. Use its red channel for the exact
  # words without changing the query/count tests or the raw screenshots.
  if [[ "$phase" == find ]]; then channel=red; fi
  settings_phrase "$file" "$user_crop" 'Does the release open' 7 "$channel" >/dev/null || return 1
  first=$(settings_phrase "$file" "$assistant_crop" 'Lead line continues here' 6 "$channel") || return 1
  second=$(settings_phrase "$file" "$assistant_crop" 'Second paragraph stands apart' 6 "$channel") || return 1
  # Two ~22.75px lines with a collapsed 10.4px paragraph gap. Allow only a
  # few pixels for font raster bounds; a raw single/blank line won't pass.
  (( ${second##* } - ${first##* } >= 29 && ${second##* } - ${first##* } <= 37 ))
}

markdown_fixture_count_label() {
  local file=$1 count=$2 y=$3
  if thread_find_count_label "$file" "$count" "$y"; then return 0; fi
  # Tight 1/1 strokes can be read as a letter in normal language OCR.
  # This fallback crops only the count, and still needs the exact digits
  # and slash. Other Find tests retain their existing OCR unchanged.
  "${transform[@]}" "$file" -crop "41x21+1147+$((y - 10))" +repage -resize 500% \
    -colorspace gray -threshold 68% -bordercolor white -border 15 png:- |
      tesseract stdin stdout --psm 7 -c 'tessedit_char_whitelist=0123456789/' 2>/dev/null |
      grep -Fxq -- "$count"
}

markdown_fixture_query_literal() {
  local app=$1 file=$2 crop=$3 query=$4 recognized expected=${4// /}
  recognized=$(
    "${transform[@]}" "$file" -crop "$crop" +repage -resize 400% \
      -colorspace gray -contrast-stretch 1%x1% png:- |
      tesseract stdin stdout --psm 7 2>/dev/null
  ) || return 1
  recognized=$(sed 's/[[:space:]]//g' <<<"$recognized") || return 1
  # The focused caret in either app can OCR as one trailing pipe.
  # Keep the query, including its period, exact before that optional caret.
  [[ "$app" == butler || "$app" == t3 ]] &&
    [[ "$recognized" == "$expected" || "$recognized" == "$expected|" ]]
}

await_markdown_fixture_frame() {
  local window=$1 app=$2 title=$3 file=$4 query=${5:-} count=${6:-} anchor_y=${7:-0}
  local tick phase=transcript
  local input="135x29+995+$((anchor_y - 14))"
  if [[ -n "$query" ]]; then phase=find; fi
  for ((tick=0; tick<16; tick++)); do
    "${capture[@]}" -window "$window" "$file" || return 1
    if [[ $("${identify[@]}" -format '%wx%h' "$file") == '1280x800' ]] &&
       settings_phrase "$file" '228x29+406+5' "$title" 7 >/dev/null &&
       markdown_fixture_body "$app" "$file" "$phase"; then
      if [[ "$phase" == transcript ]]; then return 0; fi
      # The open Find control fixes this row's y anchor. The full literal
      # check preserves punctuation without depending on a
      # second OCR pass independently splitting the label into word tokens.
      if markdown_fixture_query_literal "$app" "$file" "$input" "$query" &&
         markdown_fixture_count_label "$file" "$count" "$anchor_y"; then
        return 0
      fi
    fi
    sleep 0.25
  done
  printf '%s: native Markdown fixture phase %s not verified\n' "$app" "${query:-transcript}" >&2
  return 1
}

capture_native_markdown_find() {
  local window=$1 app=$2 title=$3 prefix="$out/$2-markdown-find" crop coords x y
  if [[ "$app" == butler ]]; then
    crop=$(thread_find_row_crop butler) || return 1
    click_project_control "$window" "$prefix-thread-row.png" "$crop" "$title" 11 || return 1
  fi
  await_markdown_fixture_frame "$window" "$app" "$title" "$prefix-transcript.png" || return 1
  if [[ "$app" == butler ]]; then xdotool windowfocus "$window" key Tab || return 1; fi
  xdotool windowfocus "$window" key ctrl+f || return 1
  coords=$(await_project_phrase "$window" "$prefix-open.png" '278x92+988+37' 'Find in thread' 11) || return 1
  read -r x y <<<"$coords"
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 || return 1
  xdotool type --clearmodifiers 'line continues' || return 1
  xdotool mousemove 1390 890 || return 1
  await_markdown_fixture_frame "$window" "$app" "$title" "$prefix-soft-break.png" 'line continues' '1/1' "$y" || return 1
  # Focus only the already verified Find field. No clipboard paste or Return.
  xdotool windowfocus "$window" mousemove --window "$window" "$x" "$y" click 1 key ctrl+a || return 1
  xdotool type --clearmodifiers 'here. Second' || return 1
  xdotool mousemove 1390 890 || return 1
  await_markdown_fixture_frame "$window" "$app" "$title" "$prefix-paragraph-boundary.png" 'here. Second' '0/0' "$y"
}

verify_native_markdown_find() {
  local source=$1 app name runtime binary before after state rc
  local reply=$'Lead line\ncontinues here.\n\nSecond paragraph stands apart.'
  local fixture_sha='e65f15f89a847a264cf4366cd7bcdc31cef1d5fbfd07707ed497cc0f045357b5'
  local notes="$out/markdown-find-capture-notes.txt"
  touch "$out/t3-markdown-find-unverified" "$out/butler-markdown-find-unverified" \
    "$out/markdown-find-pair-unverified" || return 1
  printf '%s\n' \
    'Optional raw X11 assistant Markdown: exactly the same synthetic reply in both disposable fixture profiles.' \
    "Original pinned T3 v0.1.11 SQLite SHA256: $fixture_sha. Only one assistant message changes in the copy." \
    'The source soft break visibly folds and Find crosses it (line continues 1/1). The paragraph boundary cannot match here. Second (0/0).' \
    'Every verified frame retains the saved user message and two visibly separated assistant paragraphs.' \
    'No provider, send, clipboard, or project action. See provenance.txt for versions.' >"$notes" || return 1
  for app in t3 butler; do
    local negative="$out/$app-thread-find-transcript.png"
    if [[ ! -f "$negative" ]] || ! thread_find_transcript "$app" "$negative" ||
       markdown_fixture_body "$app" "$negative" transcript; then
      printf '%s: genuine unmodified transcript negative unavailable\n' "$app" | tee -a "$notes" >&2
      continue
    fi
    name="$app-markdown-find"
    runtime=$(realpath -m -- "$tmp/$name") || return 1
    mkdir -p -m 700 "$runtime/home" || return 1
    if [[ "$app" == t3 ]]; then
      local db="$runtime/t3-code/userdata/statev2.sqlite"
      if [[ ! -f "$source" || -e /tmp/t3-launch-check-workspace || -L /tmp/t3-launch-check-workspace ]] ||
         ! mkdir -p -m 700 "$runtime/t3-code/userdata" || ! cp -- "$source" "$db" ||
         ! printf '%s  %s\n' "$fixture_sha" "$db" | sha256sum --check --status ||
         ! set_t3_markdown_fixture_reply "$db" "$reply"; then
        echo 'Pinned T3 Markdown fixture missing or did not verify; not launched.' | tee -a "$notes" >&2
        continue
      fi
      binary="$t3/t3code"
    else
      binary="$butler"
      seed_butler_thread_find "$runtime" "$runtime/project" "$reply" || continue
      before=$(butler_thread_find_snapshot "$runtime") || continue
    fi
    HOME="$runtime/home" T3CODE_HOME="$runtime/t3-code" T3CODE_TELEMETRY_ENABLED=false \
      T3CODE_DISABLE_AUTO_UPDATE=true GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0 \
      CAPTURE_PROFILE="$name" capture_one "$name" "$binary"
    rc=$?
    if (( rc != 0 )); then
      printf '%s: optional Markdown diagnostics incomplete; frames are unverified\n' "$app" | tee -a "$notes" >&2
      continue
    fi
    if [[ "$app" == butler ]]; then
      after=$(butler_thread_find_snapshot "$runtime") || continue
      [[ "$before" == "$after" && ! -e "$runtime/state/butler/scratch" ]] || continue
    fi
    rm -f -- "$out/$name-unverified" || return 1
    printf '%s: verified assistant paragraphs, visible soft-break Find, and absent paragraph-spanning match\n' "$app" | tee -a "$notes"
  done
  [[ ! -e "$out/t3-markdown-find-unverified" && ! -e "$out/butler-markdown-find-unverified" ]] || return 1
  for state in transcript soft-break paragraph-boundary; do
    compare_frames "t3-markdown-find-$state" "butler-markdown-find-$state" "markdown-find-$state" || return 1
  done
  rm -f -- "$out/markdown-find-pair-unverified" || return 1
  echo 'Markdown Find: verified same-fixture raw native route pairs.' | tee -a "$notes"
}

set +e
capture_one t3 "$t3/AppRun"
reference_rc=$?
capture_one butler "$butler"
butler_rc=$?
set -e
compare_frames() {
  local first=$1 second=$2 stem=$3 region=${4:-} rc=0
  local reference="$out/$first.png" native="$out/$second.png"
  local frame dimensions
  for frame in "$first" "$second"; do
    dimensions=$("${identify[@]}" -format '%wx%h' "$out/$frame.png") || return 1
    if [[ "$dimensions" != "${width}x${height}" ]]; then
      printf '%s frame is %s, expected %sx%s\n' "$frame" "$dimensions" "$width" "$height" >&2
      return 1
    fi
  done
  if [[ -n "$region" ]]; then
    reference="$out/$stem-reference-pane.png"
    native="$out/$stem-butler-pane.png"
    "${transform[@]}" "$out/$first.png" -crop "$region" +repage "$reference" || return 1
    "${transform[@]}" "$out/$second.png" -crop "$region" +repage "$native" || return 1
  fi
  "${compare[@]}" -metric AE "$reference" "$native" \
    "$out/$stem-diff.png" 2>"$out/$stem-differing-pixels.txt" || rc=$?
  if (( rc > 1 )); then
    cat "$out/$stem-differing-pixels.txt" >&2
    return "$rc"
  fi
  printf '%s differing pixels: %s\n' "$stem" "$(cat "$out/$stem-differing-pixels.txt")"
}

compare_mixed_tab_drag() {
  local stem=empty-launcher-tab-drag marker="$out/empty-launcher-tab-drag-pair-unverified"
  local notes="$out/empty-launcher-tab-drag-pair-notes.txt" phase frame a passed=0
  touch "$marker" || return 1
  [[ ! -e "$out/butler-right-panel-restart-unverified" &&
     ! -e "$out/t3-empty-launcher-unverified" &&
     ! -e "$out/butler-empty-launcher-unverified" ]] || return 1
  cmp -s -- "$out/t3-empty-launcher-fixture.sha256" "$out/butler-empty-launcher-fixture.sha256" || return 1
  printf '%s\n' 'Verified gesture phases in both apps (cropped differences are diagnostic, not pixel parity):' >"$notes" || return 1
  for phase in short moving cancelled drop; do
    [[ -f "$out/t3-$stem-$phase-notes.txt" && -f "$out/butler-$stem-$phase-notes.txt" ]] || continue
    frame="$phase"
    if [[ "$phase" == drop ]]; then frame=settled; fi
    if compare_frames "t3-$stem-$frame" "butler-$stem-$frame" "$stem-$frame" '540x100+740+0'; then
      printf '%s\n' "$frame" >>"$notes" || return 1
      passed=$((passed + 1))
    fi
  done
  (( passed == 4 )) || return 1
  for a in t3 butler; do
    [[ ! -e "$out/$a-$stem-unverified" && ! -e "$out/$a-$stem-held-cancel-unverified" &&
       -f "$out/$a-$stem-notes.txt" ]] || return 1
  done
  compare_frames "t3-$stem-cancelled-held" "butler-$stem-cancelled-held" "$stem-cancelled-held" '540x100+740+0' || return 1
  printf '%s\n' 'cancelled-held' >>"$notes" || return 1
  rm -f -- "$marker"
}

compare_breadcrumb_route() {
  local route=$1 manifest=$2 state
  shift 2
  local stem="file-breadcrumb$route" marker="$out/file-breadcrumb$route-pair-unverified"
  touch "$marker" || return 1
  if [[ -e "$out/t3-$stem-unverified" || -e "$out/butler-$stem-unverified" ||
        ! -f "$out/t3-$stem-notes.txt" || ! -f "$out/butler-$stem-notes.txt" ]]; then
    return 0
  fi
  cmp -s -- "$out/t3-$manifest" "$out/butler-$manifest" || return 0
  local crop
  for state in "$@"; do
    case "$route" in
      '') crop='490x278+744+39' ;;
      -label) crop='540x240+740+34' ;;
      -tooltips) crop='520x132+744+0' ;;
      *) return 1 ;;
    esac
    compare_frames "t3-$stem-$state" "butler-$stem-$state" "$stem-$state" "$crop" || return 1
  done
  rm -f -- "$marker"
}

if (( reference_rc == 0 && butler_rc == 0 )); then
  compare_frames t3-startup butler-startup startup
  if [[ ! -e "$out/t3-landing-unverified" && -f "$out/t3-after-welcome.png" && -f "$out/butler-after-welcome.png" ]]; then
    compare_frames t3-after-welcome butler-after-welcome empty-workspace
    if [[ -f "$out/t3-scratch-draft.png" && -f "$out/butler-after-welcome-scratch.png" ]]; then
      compare_frames t3-scratch-draft butler-after-welcome-scratch scratch-provider-gate
    fi
  fi
fi
if (( reference_rc > 0 || butler_rc > 0 )); then
  printf 'Native capture failed (reference=%s, Butler=%s)\n' "$reference_rc" "$butler_rc" >&2
  exit 1
fi
if [[ "${VERIFY_BUTLER_ONBOARDING:-0}" == 1 ]]; then
  CAPTURE_PROFILE=butler capture_one butler-reopened "$butler"
  echo "Welcome skip and profile restart smoke test passed"
  project_fixture="$tmp/ParityFixture"
  mkdir -p "$project_fixture"
  git -C "$project_fixture" init -q
  CAPTURE_PROFILE=butler capture_one butler-import "$butler"
  CAPTURE_PROFILE=butler capture_one butler-project-reopened "$butler"
  echo "Local project import and profile restart smoke test passed"
  if [[ "${CAPTURE_REFERENCE_LANDING:-0}" == 1 ]]; then
    if [[ -e "$out/t3-provider-settings-unverified" || ! -f "$out/t3-provider-settings.png" || ! -f "$out/butler-provider-settings.png" ]]; then
      echo "Could not verify both requested native Providers settings frames" >&2
      exit 1
    fi
    compare_frames t3-provider-settings butler-provider-settings provider-settings
    printf '%s\n' \
      'About and Third-party notices were attempted in the same fresh native profiles after the verified Providers route.' \
      'Use provenance.txt for exact builds. A *-unverified marker means the corresponding PNG is diagnostic only.' \
      'Butler displays bundled notices, not T3 Code’s full dependency manifest.' \
      >"$out/about-settings-capture-notes.txt"
    for state in about-settings open-source-licenses archive-settings-empty; do
      if [[ ! -e "$out/t3-$state-unverified" && ! -e "$out/butler-$state-unverified" &&
            -f "$out/t3-$state.png" && -f "$out/butler-$state.png" ]]; then
        if compare_frames "t3-$state" "butler-$state" "$state"; then
          printf '%s: verified route pair (raw diagnostic diff; not a parity claim)\n' "$state" \
            | tee -a "$out/about-settings-capture-notes.txt"
          continue
        fi
        touch "$out/$state-pair-unverified"
      fi
      printf '%s: optional native route pair not verified\n' "$state" \
        | tee -a "$out/about-settings-capture-notes.txt" >&2
    done
  fi
fi
if [[ -e "$out/t3-landing-unverified" ]]; then
  echo "T3 Code post-onboarding state was not verified" >&2
  exit 1
fi
if [[ "${VERIFY_BUTLER_NEW_PROJECT:-0}" == 1 ]]; then
  verify_native_new_project
fi
if [[ "${CAPTURE_BUTLER_NEW_PROJECT_KEYS:-0}" == 1 ]]; then
  set +e
  verify_butler_new_project_keys
  new_project_keys_rc=$?
  set -e
  if (( new_project_keys_rc != 0 )); then
    echo 'Optional native Butler New Project keyboard check did not complete; see unverified marker' >&2
  fi
fi
if [[ "${CAPTURE_BUTLER_LOCAL_FOLDER_FILTER:-0}" == 1 ]]; then
  set +e
  verify_butler_local_folder_filter
  local_folder_filter_rc=$?
  set -e
  if (( local_folder_filter_rc != 0 )); then
    echo 'Optional native Butler Local folder typeahead did not complete; see unverified marker' >&2
  fi
  set +e
  verify_butler_local_folder_filter butler-local-folder-tab
  local_folder_tab_rc=$?
  set -e
  if (( local_folder_tab_rc != 0 )); then
    echo 'Optional native Butler Local folder Tab check did not complete; see unverified marker' >&2
  fi
  set +e
  verify_local_folder_match
  local_folder_match_rc=$?
  set -e
  if (( local_folder_match_rc != 0 )); then
    echo 'Optional native Local folder pair did not complete; see unverified marker' >&2
  fi
  set +e
  verify_butler_relative_create
  relative_create_rc=$?
  set -e
  if (( relative_create_rc != 0 )); then
    echo 'Optional native relative Create & Add check did not complete; see unverified marker' >&2
  fi
  set +e
  verify_butler_project_base_settings
  project_base_settings_rc=$?
  set -e
  if (( project_base_settings_rc != 0 )); then
    echo 'Optional native local Thread settings and Git URL review did not complete; see unverified marker' >&2
  fi
  set +e
  verify_sidebar_toggle_pair
  sidebar_toggle_rc=$?
  set -e
  if (( sidebar_toggle_rc != 0 )); then
    echo 'Optional native sidebar collapse pair did not complete; see unverified marker' >&2
  fi
fi
if [[ "${CAPTURE_T3_NEW_PROJECT_FORM:-0}" == 1 ]]; then
  verify_reference_new_project_form
fi
if [[ "${CAPTURE_GIT_URL_REVIEW:-0}" == 1 ]]; then
  verify_git_url_review_pairs
fi
if [[ "${CAPTURE_BUTLER_GIT_URL_KEYS:-0}" == 1 ]]; then
  set +e
  verify_butler_git_url_keys
  git_url_keys_rc=$?
  set -e
  if (( git_url_keys_rc != 0 )); then
    echo 'Optional native Butler Git URL keyboard review did not complete; see unverified marker' >&2
  fi
fi
if [[ "${VERIFY_BUTLER_THREAD_CHOOSER:-0}" == 1 ]]; then
  verify_native_thread_chooser
  if ! verify_native_root_recent; then
    echo 'Optional native recent thread switch did not complete; see its unverified marker' >&2
  fi
  if ! verify_native_root_depth; then
    echo 'Optional native older-message depth did not complete; see its unverified marker' >&2
  fi
  if ! verify_native_file_preview; then
    echo 'Optional native file preview did not complete; see its unverified marker' >&2
  fi
  if ! verify_native_saved_file_fixture; then
    echo 'Optional native Butler File panel toggle did not complete; see its unverified marker' >&2
  fi
  if verify_reference_file_preview; then
    touch "$out/file-preview-pair-unverified"
    if [[ ! -e "$out/butler-file-preview-unverified" && -f "$out/butler-file-preview-opened.png" ]] &&
       cmp -s -- "$out/t3-file-fixture.sha256" "$out/butler-file-fixture.sha256" &&
       compare_frames t3-file-preview-opened butler-file-preview-opened file-preview-opened '540x800+740+0'; then
      rm -f -- "$out/file-preview-pair-unverified"
    fi
  else
    echo 'Optional paired T3 file preview did not complete; see its unverified marker' >&2
  fi
  if ! compare_native_gif_preview_pair; then
    echo 'Optional paired native GIF preview did not complete; see its unverified marker' >&2
  fi
  touch "$out/file-panel-toggle-pair-unverified"
  if ! verify_reference_file_preview t3-file-panel-toggle "$out/t3-file-panel-toggle-fixture.sha256"; then
    echo 'Optional reference File panel toggle did not complete; see its unverified marker' >&2
  fi
  if [[ ! -e "$out/t3-file-panel-toggle-unverified" && ! -e "$out/butler-file-panel-toggle-unverified" &&
        -f "$out/t3-file-panel-toggle-notes.txt" && -f "$out/butler-file-panel-toggle-notes.txt" ]] &&
     cmp -s -- "$out/t3-file-panel-toggle-fixture.sha256" "$out/butler-file-panel-toggle-fixture.sha256" &&
     compare_frames t3-file-panel-toggle-visible butler-file-panel-toggle-visible file-panel-toggle-visible &&
     compare_frames t3-file-panel-toggle-hidden butler-file-panel-toggle-hidden file-panel-toggle-hidden &&
     compare_frames t3-file-panel-toggle-reopened butler-file-panel-toggle-reopened file-panel-toggle-reopened; then
    rm -f -- "$out/file-panel-toggle-pair-unverified"
  fi
  touch "$out/empty-launcher-pair-unverified"
  if ! verify_native_saved_file_fixture butler-empty-launcher; then
    echo 'Optional native Butler empty launcher did not verify' >&2
  fi
  if ! verify_native_right_panel_restart; then
    echo 'Optional native cold right-panel restoration did not verify' >&2
  fi
  if ! verify_reference_file_preview t3-empty-launcher "$out/t3-empty-launcher-fixture.sha256"; then
    echo 'Optional native T3 empty launcher did not verify' >&2
  fi
  if [[ ! -e "$out/t3-empty-launcher-unverified" && ! -e "$out/butler-empty-launcher-unverified" &&
        -f "$out/t3-empty-launcher-notes.txt" && -f "$out/butler-empty-launcher-notes.txt" ]] &&
     cmp -s -- "$out/t3-empty-launcher-fixture.sha256" "$out/butler-empty-launcher-fixture.sha256" &&
     compare_frames t3-empty-launcher-closed butler-empty-launcher-closed empty-launcher-closed &&
     compare_frames t3-empty-launcher-open butler-empty-launcher-open empty-launcher-open &&
     compare_frames t3-empty-launcher-files butler-empty-launcher-files empty-launcher-files; then
    rm -f -- "$out/empty-launcher-pair-unverified"
  fi
  if ! compare_mixed_tab_drag; then
    echo 'Optional native mixed tab drag pair was incomplete; verified partial phases were kept.' >&2
  fi
  touch "$out/terminal-panel-pair-unverified"
  if ! verify_native_saved_file_fixture butler-terminal-panel; then
    echo 'Optional native Butler terminal did not verify' >&2
  fi
  if ! verify_reference_file_preview t3-terminal-panel "$out/t3-terminal-panel-fixture.sha256"; then
    echo 'Optional native T3 terminal did not verify' >&2
  fi
  if [[ ! -e "$out/t3-terminal-panel-unverified" && ! -e "$out/butler-terminal-panel-unverified" &&
        ! -e "$out/t3-terminal-panel-content-unverified" && ! -e "$out/butler-terminal-panel-content-unverified" &&
        -s "$out/t3-terminal-panel-notes.txt" && -s "$out/butler-terminal-panel-notes.txt" ]] &&
     cmp -s -- "$out/t3-terminal-panel-fixture.sha256" "$out/butler-terminal-panel-fixture.sha256" &&
     compare_frames t3-terminal-panel-ready butler-terminal-panel-ready terminal-panel-ready &&
     compare_frames t3-terminal-panel-output butler-terminal-panel-output terminal-panel-output; then
    rm -f -- "$out/terminal-panel-pair-unverified"
  fi
  if [[ ${CAPTURE_NATIVE_TERMINAL_DRAWER:-0} == 1 ]]; then
    touch "$out/terminal-drawer-pair-unverified"
    touch "$out/terminal-drawer-bash-pair-unverified"
    if ! verify_native_saved_file_fixture butler-terminal-drawer; then
      echo 'Optional native Butler terminal drawer did not verify' >&2
    fi
    if ! verify_reference_file_preview t3-terminal-drawer "$out/t3-terminal-drawer-fixture.sha256"; then
      echo 'Optional native T3 terminal drawer did not verify' >&2
    fi
    if [[ ! -e "$out/t3-terminal-drawer-unverified" && ! -e "$out/butler-terminal-drawer-unverified" &&
          ! -e "$out/t3-terminal-drawer-content-unverified" && ! -e "$out/butler-terminal-drawer-content-unverified" &&
          -s "$out/t3-terminal-drawer-notes.txt" && -s "$out/butler-terminal-drawer-notes.txt" ]] &&
       cmp -s -- "$out/t3-terminal-drawer-fixture.sha256" "$out/butler-terminal-drawer-fixture.sha256" &&
       compare_frames t3-terminal-drawer-split butler-terminal-drawer-split terminal-drawer-split &&
       compare_frames t3-terminal-drawer-resized butler-terminal-drawer-resized terminal-drawer-resized &&
       compare_frames t3-terminal-drawer-reopened butler-terminal-drawer-reopened terminal-drawer-reopened; then
      rm -f -- "$out/terminal-drawer-pair-unverified"
    fi
    if [[ ! -e "$out/terminal-drawer-pair-unverified" &&
          ! -e "$out/t3-terminal-drawer-bash-prompts-unverified" &&
          ! -e "$out/butler-terminal-drawer-bash-prompts-unverified" &&
          -s "$out/t3-terminal-drawer-bash-prompts-notes.txt" &&
          -s "$out/butler-terminal-drawer-bash-prompts-notes.txt" ]] &&
       cmp -s -- "$out/t3-terminal-drawer-bash.fixture" "$out/butler-terminal-drawer-bash.fixture"; then
      rm -f -- "$out/terminal-drawer-bash-pair-unverified"
    fi
  fi
  if ! compare_breadcrumb_route '' file-fixture.sha256 start folder nested file; then
    echo 'Optional breadcrumb menu image comparison failed' >&2
  fi
  if ! compare_breadcrumb_route -label file-fixture.sha256 folder returned; then
    echo 'Optional breadcrumb folder image comparison failed' >&2
  fi
  if ! compare_breadcrumb_route -tooltips file-breadcrumb-tooltips-fixture.sha256 rest ancestor current; then
    echo 'Optional breadcrumb tooltip image comparison failed' >&2
  fi
  touch "$out/file-markdown-pair-unverified"
  if [[ ! -e "$out/t3-file-preview-unverified" && ! -e "$out/butler-file-preview-unverified" &&
        ! -e "$out/t3-file-markdown-unverified" && ! -e "$out/butler-file-markdown-unverified" &&
        -f "$out/t3-file-markdown-notes.txt" && -f "$out/butler-file-markdown-notes.txt" ]] &&
     cmp -s -- "$out/t3-file-fixture.sha256" "$out/butler-file-fixture.sha256" &&
     compare_frames t3-file-markdown-rendered butler-file-markdown-rendered file-markdown-rendered '284x724+740+76'; then
    rm -f -- "$out/file-markdown-pair-unverified"
  fi
  touch "$out/file-markdown-nested-pair-unverified"
  if [[ ! -e "$out/t3-file-markdown-nested-unverified" && ! -e "$out/butler-file-markdown-nested-unverified" &&
        -f "$out/t3-file-markdown-nested-notes.txt" && -f "$out/butler-file-markdown-nested-notes.txt" ]] &&
     cmp -s -- "$out/t3-file-markdown-nested-source.sha256" "$out/butler-file-markdown-nested-source.sha256" &&
     compare_frames t3-file-markdown-nested-open butler-file-markdown-nested-open file-markdown-nested '284x724+740+76'; then
    rm -f -- "$out/file-markdown-nested-pair-unverified"
  fi
  touch "$out/file-markdown-table-pair-unverified"
  if [[ ! -e "$out/t3-file-markdown-table-unverified" && ! -e "$out/butler-file-markdown-table-unverified" &&
        -f "$out/t3-file-markdown-table-notes.txt" && -f "$out/butler-file-markdown-table-notes.txt" ]] &&
     cmp -s -- "$out/t3-file-markdown-table-source.sha256" "$out/butler-file-markdown-table-source.sha256" &&
     compare_frames t3-file-markdown-table-open butler-file-markdown-table-open file-markdown-table '284x724+740+76'; then
    rm -f -- "$out/file-markdown-table-pair-unverified"
  fi
  touch "$out/file-markdown-table-menu-pair-unverified"
  if [[ ! -e "$out/t3-file-markdown-table-menu-unverified" && ! -e "$out/butler-file-markdown-table-menu-unverified" &&
        -f "$out/t3-file-markdown-table-menu-notes.txt" && -f "$out/butler-file-markdown-table-menu-notes.txt" ]] &&
     cmp -s -- "$out/t3-file-markdown-table-source.sha256" "$out/butler-file-markdown-table-source.sha256" &&
     cmp -s -- "$out/t3-file-markdown-table-menu-markdown.txt" "$out/butler-file-markdown-table-menu-markdown.txt" &&
     cmp -s -- "$out/t3-file-markdown-table-menu-csv.txt" "$out/butler-file-markdown-table-menu-csv.txt" &&
     compare_frames t3-file-markdown-table-menu-markdown butler-file-markdown-table-menu-markdown \
       file-markdown-table-menu '314x130+711+220'; then
    rm -f -- "$out/file-markdown-table-menu-pair-unverified"
  fi
  touch "$out/file-markdown-link-pair-unverified"
  if [[ ! -e "$out/t3-file-markdown-link-unverified" && ! -e "$out/butler-file-markdown-link-unverified" &&
        -f "$out/t3-file-markdown-link-notes.txt" && -f "$out/butler-file-markdown-link-notes.txt" ]] &&
     cmp -s -- "$out/t3-file-markdown-link-source.sha256" "$out/butler-file-markdown-link-source.sha256" &&
     compare_frames t3-file-markdown-link-chip butler-file-markdown-link-chip file-markdown-link-chip '284x155+740+76' &&
     compare_frames t3-file-markdown-link-revealed butler-file-markdown-link-revealed file-markdown-link-reveal '284x724+740+76'; then
    rm -f -- "$out/file-markdown-link-pair-unverified"
  fi
  touch "$out/file-markdown-alert-pair-unverified"
  if [[ ! -e "$out/t3-file-markdown-alert-unverified" && ! -e "$out/butler-file-markdown-alert-unverified" &&
        -f "$out/t3-file-markdown-alert-notes.txt" && -f "$out/butler-file-markdown-alert-notes.txt" ]] &&
     cmp -s -- "$out/t3-file-markdown-alert-source.sha256" "$out/butler-file-markdown-alert-source.sha256" &&
     cmp -s -- "$out/t3-file-markdown-alert-clipboard.txt" "$out/butler-file-markdown-alert-clipboard.txt" &&
     compare_frames t3-file-markdown-alert-rendered butler-file-markdown-alert-rendered \
       file-markdown-alert '284x300+740+76'; then
    rm -f -- "$out/file-markdown-alert-pair-unverified"
  fi
fi
if [[ -n "${CAPTURE_THREAD_FIND_DB:-}" ]]; then
  # Keep the main smoke verdict. capture_one has its own errexit, so do
  # not put it or its caller in an if/|| test (which suppresses errexit).
  set +e
  verify_native_thread_find "$CAPTURE_THREAD_FIND_DB"
  find_rc=$?
  set -e
  if (( find_rc != 0 )); then
    echo 'Optional native Thread Find did not complete; see unverified markers' >&2
  fi
fi
if [[ "${CAPTURE_COMPACT_DETAILS:-0}" == 1 ]]; then
  set +e
  verify_native_compact_details "${CAPTURE_THREAD_FIND_DB:-}"
  compact_rc=$?
  set -e
  if (( compact_rc != 0 )); then
    echo 'Optional native compact details did not complete; see unverified markers' >&2
  fi
fi
if [[ "${CAPTURE_BRANCH_DETAILS:-0}" == 1 ]]; then
  set +e
  verify_native_branch_details "${CAPTURE_THREAD_FIND_DB:-}"
  branch_rc=$?
  set -e
  if (( branch_rc != 0 )); then
    echo 'Optional native branch details did not complete; see unverified markers' >&2
  fi
fi
if [[ "${CAPTURE_BRANCH_DETAILS:-0}" == 1 && -n "${CAPTURE_THREAD_FIND_DB:-}" ]]; then
  set +e
  verify_native_archive_panels "$CAPTURE_THREAD_FIND_DB"
  archive_rc=$?
  set -e
  if (( archive_rc != 0 )); then
    echo 'Optional native populated Archive did not complete; see unverified markers' >&2
  fi
fi
if [[ "${CAPTURE_ASSISTANT_MARKDOWN:-0}" == 1 ]]; then
  set +e
  verify_native_markdown_find "${CAPTURE_THREAD_FIND_DB:-}"
  markdown_rc=$?
  set -e
  if (( markdown_rc != 0 )); then
    echo 'Optional native assistant Markdown did not complete; see unverified markers' >&2
  fi
fi
