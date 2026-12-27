#!/usr/bin/env bash
# Stacks a folder with ASTAP. Usage: astap.sh ASTAP_BINARY INPUT_DIR WORK_DIR OUTPUT.fits
#
# The ASTAP command-line version only solves plates; stacking exists only in the window. This script
# runs the window on a virtual screen, loads all settings from a file and presses the stack button.
# Settings: sigma clip average, AstroC debayer, star alignment, colour changes off. Astrometric
# alignment needs a real sky and a star database, so it is not used.
set -euo pipefail
astap=$1 input=$(realpath "$2") work=$3 output=$4

mkdir -p "$work"
work=$(realpath "$work")
[ -z "$(ls -A "$work")" ] || { echo "$work must be empty" >&2; exit 1; }
mkdir -p "$work/lights" "$work/home/.config/astap"
# ASTAP writes converted files next to the input, so it gets its own folder of links.
find -L "$input" -maxdepth 1 -type f ! -name "*.txt" | sort | while read -r f; do ln -s "$f" "$work/lights/"; done

{
    printf '[main]\nwindow_left=1250\nwindow_top=0\nwindow_height=600\nwindow_width=300\n'
    printf '[stack]\nstackmenu_visible=1\nstackmenu_left=0\nstackmenu_top=0\nstackmenu_width=1200\nstackmenu_height=800\n'
    printf 'stack_tab=0\nstack_method=1\nsd_factor=%s\n' "${ASTAP_SIGMA:-2.0}"
    printf 'osc_color_convert=1\ndemosaic_method2=0\nconv_progr=1\nosc_al=0\nosc_cs=0\n'
    # Star size above 0.8 keeps hot pixels out of the star list.
    printf 'align_method=2\nmaximum_stars=%s\nmin_star_size_stacking=%s\nquad_tolerance=%s\n' \
        "${ASTAP_STARS:-500}" "${ASTAP_HFD:-1.2}" "${ASTAP_TOLERANCE:-0.007}"
    printf '[files]\n'
    i=0
    for f in "$work"/lights/*; do
        printf 'image%d=%s\nimage%d_check=1\n' $i "$f" $i
        i=$((i + 1))
    done
} >"$work/home/.config/astap/astap.cfg"

export work astap
timeout "${ASTAP_TIMEOUT:-3600}" xvfb-run -a -s "-screen 0 1600x1000x24" bash -c '
    export HOME=$work/home XDG_CONFIG_HOME=$work/home/.config GDK_BACKEND=x11
    "$astap" >"$work/astap.log" 2>&1 &
    pid=$!
    trap "kill $pid 2>/dev/null || true" EXIT
    for _ in $(seq 60); do
        window=$(xdotool search --name "^stack menu$" | head -1) && [ -n "$window" ] && break
        sleep 1
    done
    sleep 3
    xdotool windowraise "$window" mousemove --window "$window" 145 533 click 1
    # The text report is written after the image.
    until ls "$work"/lights/*_stacked.txt >/dev/null 2>&1; do
        kill -0 $pid || exit 1
        sleep 0.5
    done
    sleep 1
'
result=$(ls "$work"/lights/*_stacked.fits)
# The file name holds "frames x seconds".
total=$(find -L "$input" -maxdepth 1 -type f ! -name "*.txt" | wc -l)
echo "frames used: $(basename "$result" | grep -oE '[0-9]+x[0-9]+' | tail -1 | cut -dx -f1) of $total"
cp "$result" "$output"
