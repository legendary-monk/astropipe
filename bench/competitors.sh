#!/usr/bin/env bash
# Runs other stacking programs on the same frames as astro-pipe.
#
#   competitors.sh check                          shows which tools are ready
#   competitors.sh install [TOOL...]              gets what is missing (Ubuntu 24.04, root)
#   competitors.sh run INPUT_DIR OUT_DIR [TOOL...]
#
# Tools: siril siril-drizzle dss astap sequator-like. Without a list, "run" uses all ready tools.
# INPUT_DIR holds only light frames of one session: DNG or other RAW, or FITS with a Bayer pattern.
# OUT_DIR gets TOOL.fits (linear), TOOL.log and one line per run in times.tsv.
# "sequator-like" is our emulation from the public manual, not Sequator.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
RIG=${RIG:-/tmp/astro-rig} # sources, builds and programs
SIRIL_TAG=${SIRIL_TAG:-1.4.6}
DSS_TAG=${DSS_TAG:-6.3.0}
SKYSHOT_COMMIT=742525996ffdec60e9c643f8514bace02ac17c94 # solver version that DSS 6.3.0 asks for
MICROMAMBA=2.10.0-1
ALL="siril siril-drizzle dss astap sequator-like"

SIRIL=${SIRIL:-$RIG/siril/bin/siril-cli}
DSS=${DSS:-$RIG/dss-build/DeepSkyStackerCL/DeepSkyStackerCL}
ASTAP=${ASTAP:-$RIG/astap/opt/astap/astap}
PYTHON=${PYTHON:-python3}

die() {
    echo "$*" >&2
    exit 1
}

ready() {
    case $1 in
        siril | siril-drizzle) [ -x "$SIRIL" ] ;;
        dss) [ -x "$DSS" ] ;;
        astap) [ -x "$ASTAP" ] && command -v xvfb-run >/dev/null && command -v xdotool >/dev/null ;;
        sequator-like) "$PYTHON" -c "import astroalign, astropy, cv2, rawpy, sep, tifffile" 2>/dev/null ;;
        *) die "unknown tool: $1" ;;
    esac
}

version() {
    case $1 in
        siril | siril-drizzle) "$SIRIL" --version 2>/dev/null | tail -1 ;;
        dss) echo "DeepSkyStacker $DSS_TAG" ;;
        astap) echo "ASTAP, file of $(date -r "$ASTAP" +%F)" ;;
        sequator-like) echo "emulation, not Sequator" ;;
    esac
}

apt_get() { DEBIAN_FRONTEND=noninteractive apt-get install -y -q "$@" >>"$RIG/apt.log" 2>&1; }

# Gets a fixed version once. A second call keeps the folder.
fetch() {
    local url=$1 ref=$2 dir=$3
    [ -d "$dir/.git" ] && return
    git init -q "$dir"
    git -C "$dir" fetch -q --depth 1 "$url" "$ref"
    git -C "$dir" checkout -q FETCH_HEAD
}

install_siril() {
    # Ubuntu 24.04 has 1.2.1 without drizzle, so the official source is built. Formats that the
    # comparison does not need are off.
    apt_get git build-essential meson ninja-build cmake libgtk-3-dev libgtksourceview-4-dev liblcms2-dev \
        wcslib-dev libcfitsio-dev libfftw3-dev libgsl-dev libopencv-dev libraw-dev libexiv2-dev libtiff-dev \
        libpng-dev libjpeg-dev libcurl4-openssl-dev libgit2-dev libjson-glib-dev
    fetch https://gitlab.com/free-astro/siril.git "refs/tags/$SIRIL_TAG" "$RIG/siril-src"
    (
        cd "$RIG/siril-src"
        git submodule update -q --init --recursive --depth 1
        [ -f _build/build.ninja ] || meson setup _build --buildtype release --prefix "$RIG/siril" \
            -DlibXISF=false -Dffms2=false -Dffmpeg=false -Dlibheif=false -Dlibjxl=false
        ninja -C _build install
    ) >"$RIG/siril-build.log" 2>&1
}

install_dss() {
    # DSS needs newer libraries than Ubuntu has, so they come from conda-forge. Only the command
    # line is built. Changes are to the build files only, never to the stacking source.
    apt_get git curl bzip2
    local env=$RIG/mamba/envs/dss mods=$RIG/dss-cmake lib
    if [ ! -d "$env" ]; then
        mkdir -p "$RIG/micromamba"
        curl -fsSL "https://conda.anaconda.org/conda-forge/linux-64/micromamba-$MICROMAMBA.tar.bz2" |
            tar xj -C "$RIG/micromamba" bin/micromamba
        MAMBA_ROOT_PREFIX=$RIG/mamba "$RIG/micromamba/bin/micromamba" create -y -q -n dss --override-channels \
            -c conda-forge qt6-main=6.12.1 libtiff=4.7.2 libboost-devel=1.92 libraw=0.22.3 exiv2=0.28.9 cfitsio \
            expat zlib cxx-compiler cmake ninja libgomp libgl-devel libegl-devel libopengl-devel xorg-libx11
        # This package names a file of the machine that built it.
        sed -i -E 's#/home/conda/[^";]*/libm\.so#m#g' "$env/lib/cmake/cfitsio/cfitsioTargets.cmake"
    fi
    fetch https://github.com/deepskystacker/DSS.git "refs/tags/$DSS_TAG" "$RIG/dss-src"
    fetch https://github.com/perdrix52/skyshot-solver.git "$SKYSHOT_COMMIT" "$RIG/skyshot-src"

    mkdir -p "$mods"
    printf '%s\n' 'find_package(PkgConfig REQUIRED)' 'pkg_check_modules(LRR REQUIRED IMPORTED_TARGET libraw_r)' \
        'add_library(libraw::raw_r INTERFACE IMPORTED)' \
        'target_link_libraries(libraw::raw_r INTERFACE PkgConfig::LRR)' >"$mods/librawConfig.cmake"
    for lib in align interprocess; do
        printf '%s\n' 'find_package(boost_headers CONFIG REQUIRED)' "if(NOT TARGET Boost::$lib)" \
            "add_library(Boost::$lib INTERFACE IMPORTED)" \
            "target_link_libraries(Boost::$lib INTERFACE Boost::headers)" 'endif()' >"$mods/boost_${lib}Config.cmake"
    done
    # Leaves out the window programs and vcpkg. Link-time optimisation fails with GCC here.
    sed -i -e '/find_package(SmtpMime/d' -e '/add_subdirectory(qwt)/d' -e '/^add_subdirectory(DeepSkyStacker)/d' \
        -e '/add_subdirectory(DeepSkyStackerLive)/d' -e '/CMAKE_TOOLCHAIN_FILE/,/)/d' "$RIG/dss-src/CMakeLists.txt"
    sed -i 's/INTERPROCEDURAL_OPTIMIZATION_RELEASE "TRUE"/INTERPROCEDURAL_OPTIMIZATION_RELEASE "FALSE"/' \
        "$RIG"/dss-src/*/CMakeLists.txt
    (
        # DSS creates its install folder in $HOME.
        export HOME=$RIG/dss-home PATH=$env/bin:/usr/bin:/bin CONDA_PREFIX=$env PKG_CONFIG_PATH=$env/lib/pkgconfig
        export CC=$env/bin/x86_64-conda-linux-gnu-gcc CXX=$env/bin/x86_64-conda-linux-gnu-g++
        export LDFLAGS="-Wl,-rpath,$env/lib -Wl,-rpath-link,$env/lib -L$env/lib"
        mkdir -p "$HOME"
        cmake -G Ninja -S "$RIG/skyshot-src/cpp" -B "$RIG/skyshot-build" -DCMAKE_BUILD_TYPE=Release \
            -DSKYSHOT_BUILD_CLI=OFF -DSKYSHOT_BUILD_TESTS=OFF -DSKYSHOT_BUILD_EXAMPLES=OFF -DSKYSHOT_INSTALL=ON \
            -DCMAKE_POSITION_INDEPENDENT_CODE=ON -DCMAKE_INSTALL_PREFIX="$RIG/skyshot" -DCMAKE_PREFIX_PATH="$env"
        cmake --build "$RIG/skyshot-build"
        cmake --install "$RIG/skyshot-build"
        cmake -G Ninja -S "$RIG/dss-src" -B "$RIG/dss-build" -DCMAKE_BUILD_TYPE=Release \
            -DCMAKE_PREFIX_PATH="$env;$RIG/skyshot" -Dlibraw_DIR="$mods" -Dboost_align_DIR="$mods" \
            -Dboost_interprocess_DIR="$mods"
        cmake --build "$RIG/dss-build" --target DeepSkyStackerCL
    ) >"$RIG/dss-build.log" 2>&1
}

install_astap() {
    # Official download of the author. The file name has no version.
    apt_get curl xvfb xdotool libgtk-3-0t64
    mkdir -p "$RIG/astap"
    curl -fsSL -o "$RIG/astap.tar.gz" \
        "https://sourceforge.net/projects/astap-program/files/linux_installer/astap_amd64_gtk3.tar.gz/download"
    tar xzf "$RIG/astap.tar.gz" -C "$RIG/astap" --exclude='usr/*'
}

install_sequator_like() {
    "$PYTHON" -m pip install -q --break-system-packages --root-user-action=ignore \
        numpy scipy astropy tifffile rawpy sep astroalign opencv-python-headless
}

install_tools() {
    local tool
    mkdir -p "$RIG"
    for tool in "$@"; do
        if ready "$tool"; then
            echo "$tool: ready"
            continue
        fi
        echo "$tool: installing, logs in $RIG"
        case $tool in
            siril | siril-drizzle) install_siril ;;
            dss) install_dss ;;
            astap) install_astap ;;
            sequator-like) install_sequator_like ;;
        esac
        ready "$tool" || die "$tool: still not usable"
    done
}

# Photos of a folder. Links count, notes do not.
photos() { find -L "$1" -maxdepth 1 -type f ! -name "*.txt"; }
count() { photos "$1" | wc -l; }

# Each function takes INPUT WORK_DIR OUTPUT.fits and prints "frames used: N of M".

run_siril_script() {
    local script=$1 input=$2 work=$3 output=$4
    mkdir -p "$work/lights" "$work/home"
    photos "$input" | xargs -d '\n' ln -s -t "$work/lights"
    HOME=$work/home XDG_CONFIG_HOME=$work/home XDG_DATA_HOME=$work/home \
        "$SIRIL" -d "$work" -s "$here/competitors/$script" >"$work/log" 2>&1 || return 1
    echo "frames used: $(grep -aoE 'Integration of [0-9]+' "$work/log" | tail -1 | grep -oE '[0-9]+') of $(count "$input")"
    mv "$work/result.fit" "$output"
}
run_siril() { run_siril_script siril.ssf "$@"; }
run_siril_drizzle() { run_siril_script siril-drizzle.ssf "$@"; }

run_dss() {
    local input=$1 work=$2 output=$3
    mkdir -p "$work/home"
    {
        printf 'DSS file list\nCHECKED\tTYPE\tFILE\n'
        photos "$input" | sort | sed 's/^/1\tlight\t/'
        grep '^#V5WS#' "$here/competitors/dss.settings"
    } >"$work/list.txt"
    HOME=$work/home QT_QPA_PLATFORM=offscreen \
        "$DSS" /R /S /OF32r /FITS "/O:$output" "$work/list.txt" >"$work/log" 2>&1 || return 1
    echo "frames used: $(grep -aoE 'Stacking [0-9]+ of [0-9]+' "$work/log" | tail -1 | cut -d' ' -f4) of $(count "$input")"
}

run_astap() { "$here/competitors/astap.sh" "$ASTAP" "$@"; }

run_sequator_like() { "$PYTHON" "$here/competitors/sequator_like.py" "$1" "${3%.fits}"; }

run_tools() {
    [ $# -ge 2 ] || die "usage: competitors.sh run INPUT_DIR OUT_DIR [TOOL...]"
    local input out tool work start seconds used load
    input=$(realpath "$1")
    mkdir -p "$2"
    out=$(realpath "$2")
    shift 2
    if [ $# -eq 0 ]; then
        for tool in $ALL; do if ready "$tool"; then set -- "$@" "$tool"; fi; done
    fi
    [ -f "$out/times.tsv" ] || printf 'tool\tversion\tseconds\tframes\tload at start\n' >"$out/times.tsv"
    for tool in "$@"; do
        if ! ready "$tool"; then
            echo "$tool: not installed, skipped"
            continue
        fi
        rm -f "${out:?}/${tool:?}.fits"
        work=$(mktemp -d "$out/work.XXXXXX")
        load=$(cut -d' ' -f1 /proc/loadavg)
        start=$(date +%s)
        if "run_${tool//-/_}" "$input" "$work" "$out/$tool.fits" >"$out/$tool.log" 2>&1 && [ -s "$out/$tool.fits" ]; then
            seconds=$(($(date +%s) - start))
            used=$(grep -a "^frames used:" "$out/$tool.log" | tail -1 | cut -d' ' -f3-)
        else
            seconds=failed used=
            echo "$tool: failed, see $out/$tool.log" >&2
        fi
        printf '%s\t%s\t%s\t%s\t%s\n' "$tool" "$(version "$tool")" "$seconds" "$used" "$load" | tee -a "$out/times.tsv"
        if [ -f "$work/log" ]; then cat "$work/log" >>"$out/$tool.log"; fi
        # Work files take several GB. KEEP_WORK=1 keeps them.
        [ -n "${KEEP_WORK:-}" ] || rm -rf "${out:?}/$(basename "${work:?}")"
    done
}

command=${1:-check}
[ $# -gt 0 ] && shift
case $command in
    check)
        for tool in $ALL; do
            if ready "$tool"; then echo "$tool: ready ($(version "$tool"))"; else echo "$tool: missing"; fi
        done
        ;;
    install)
        [ $# -gt 0 ] || set -- $ALL
        install_tools "$@"
        ;;
    run) run_tools "$@" ;;
    *) die "usage: competitors.sh check | install [TOOL...] | run INPUT_DIR OUT_DIR [TOOL...]" ;;
esac
