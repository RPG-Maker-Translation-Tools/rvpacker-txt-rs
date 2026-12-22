#!/usr/bin/env bash
# Coverage-guided fuzzing with AFL++. Linux only; on Windows run it in WSL.
#
#   bash fuzz/fuzz.sh setup                one time: cargo-afl and AFL++ (needs cargo-binstall)
#   bash fuzz/fuzz.sh <target> [seconds]   without seconds, runs until Ctrl-C
#
# A run under 10 minutes is a smoke run: no AddressSanitizer build, instance or leak check, so it starts in half the time.
#
# Targets are the bins in fuzz/Cargo.toml. Any file is a valid seed: to keep a crash as a regression
# test, copy it into fuzz/seeds/. The corpus maintains itself (CI carries it between runs). Everything generated goes to $FUZZ_WORK (default ~/.cache/fuzz/<repo>).
#
# Dictionaries: fuzz/dict/rvpacker.dict for the translation format's markers, which the code finds by search rather than by
# comparison, and one AFL++ writes from the constants compared in the code, rebuilt with each build.
#
# Reported: crashes, hangs (over 5 s), memory errors, leaks, and runaway allocations (MEMORY_MB, default 2048).
#
# Findings are kept in $FUZZ_WORK/known and fail every later run until they pass, then are dropped.
set -euo pipefail
shopt -s nullglob

fuzz=$(cd "$(dirname "$0")" && pwd)
work=${FUZZ_WORK:-$HOME/.cache/fuzz/$(basename "$(dirname "$fuzz")")}
version=$(sed -n '/^name = "afl"$/{n;s/^version = "\(.*\)"\r\?$/\1/p}' "$fuzz/../Cargo.lock")
# Pinned AFL++ commit, so the build never changes on its own. Bump it with the CI nightly.
aflpp=d798677805de81b50aa8f45beb0342ae1617b9d8
afl_rs=${XDG_DATA_HOME:-$HOME/.local/share}/afl.rs
rustc_id=$(rustc -vV | awk '/^release:/ {r = $2} /^commit-hash:/ {h = substr($2, 1, 7)} END {print "rustc-" r "-" h}')
afl=$afl_rs/$rustc_id/afl.rs-$version/afl

warn() {
    if [[ -n ${GITHUB_ACTIONS:-} ]]; then echo "::warning::$*"; else echo "warning: $*" >&2; fi
}

if [[ ${1:-} == setup ]]; then
    if [[ $(cargo afl --version 2> /dev/null) != "cargo-afl $version"* ]]; then
        cargo binstall -y --force --disable-strategies compile "cargo-afl@$version"
    fi
    # Already built for this rustc from the pinned commit, as on a CI cache hit.
    [[ -x $afl/bin/afl-fuzz && $(git -C "$afl_rs/AFLplusplus" rev-parse HEAD 2> /dev/null) == "$aflpp" ]] && exit

    # The CmpLog plugins must be built against the same LLVM major version as rustc.
    llvm=$(rustc -vV | sed -n 's/^LLVM version: \([0-9]*\).*/\1/p')
    # A prebuilt cargo-afl carries no AFL++ sources; --update makes it clone them.
    if { command -v "llvm-config-$llvm" > /dev/null ||
        { curl -sSfL https://apt.llvm.org/llvm.sh | sudo bash -s "$llvm" && sudo apt-get install -y "llvm-$llvm-dev"; }; } &&
        cargo afl config --build --plugins --update --force --tag "$aflpp"; then
        exit
    fi
    # A nightly can move to an LLVM that apt.llvm.org doesn't have yet. Fuzzing without CmpLog beats not fuzzing.
    warn "no AFL++ plugins for LLVM $llvm: fuzzing without CmpLog"
    cargo afl config --build --update --force --tag "$aflpp"
    exit
fi

target=${1:?usage: fuzz.sh setup | fuzz.sh <target> [seconds]}
seconds=${2:-}
smoke=$((${seconds:-0} > 0 && seconds < 600))
jobs=${JOBS:-$(nproc)}
triple=$(rustc -vV | awk '/^host:/ {print $2}')
corpus=$work/corpus/$target
out=$work/out/$target
findings=$work/findings/$target
known=$work/known/$target
memory=${MEMORY_MB:-2048}

# Inputs stay within 4 KiB, which keeps fuzzing fast. If a seed is larger, one instance may grow them to its size.
max_len=0
[[ ! -d $fuzz/seeds ]] || max_len=$(find "$fuzz/seeds" -type f ! -name '.*' -printf '%s\n' 2> /dev/null | sort -n | tail -n 1)
max_len=$((${max_len:-0} < 4096 ? 4096 : max_len > 1048576 ? 1048576 : max_len))

# C code in dependencies gets the same instrumentation as the Rust code.
[[ ! -x $afl/bin/afl-clang-fast ]] || export CC=$afl/bin/afl-clang-fast

build() {
    cargo afl build --locked --release --manifest-path "$fuzz/Cargo.toml" --target $triple --target-dir "$work/$1" \
        --bin "$target"
}
# The dict2file plugin appends the constants of every crate it compiles. Targets share the crates, so they share the
# file: a crate compiled for one target isn't compiled again for the next.
dict=$work/generated.dict
AFL_LLVM_DICT2FILE=$dict build fast
[[ ! -s $dict ]] || sort -u -o "$dict" "$dict"
fast=$work/fast/$triple/release/$target
dicts=(-x "$fuzz/dict/rvpacker.dict")
[[ ! -s $dict ]] || dicts+=(-x "$dict")

if ((smoke)); then
    asan=$fast
else
    AFL_USE_ASAN=1 RUSTFLAGS="${RUSTFLAGS:-} -Zsanitizer=address" ASAN_OPTIONS=detect_leaks=0 build asan
    asan=$work/asan/$triple/release/$target
fi

# Runs every file in a directory through the ASan binary with leak detection, which fuzzing itself can't do, and
# prints the files that fail. Smoke runs have no ASan binary and use the fast one.
replay() {
    find "$1" -type f ! -name '.*' -print0 |
        ASAN_OPTIONS=detect_leaks=1:abort_on_error=1:max_allocation_size_mb=$memory BINARY=$asan \
            xargs -0 -r -P "$jobs" -n 1 sh -c 'timeout 60 "$BINARY" < "$1" > /dev/null 2>&1 || printf "%s\n" "$1"' sh
}

rm -rf "$out" "$findings"
mkdir -p "$corpus" "$out" "$findings" "$known"

# Stops with the inputs of directory $1 that still fail, kept in $findings.
check() {
    local broken first
    broken=$(replay "$1")
    [[ -n $broken ]] || return 0
    while IFS= read -r file; do
        rel=${file#"$1"/}
        cp "$file" "$findings/${rel//\//-}"
    done <<< "$broken"
    first=${broken%%$'\n'*}
    ASAN_OPTIONS=detect_leaks=1:abort_on_error=1:max_allocation_size_mb=$memory timeout 60 "$asan" < "$first" || true
    printf '%s fails: %s\n' "$2" "$broken" >&2
    echo "reproduce: $asan < $first" >&2
    exit 1
}

# afl-fuzz only skips a crashing seed, and doesn't keep its findings for the next run, so both are checked here.
[[ ! -d $fuzz/seeds ]] || check "$fuzz/seeds" seed
# A smoke run has no ASan binary, so it can't tell whether an earlier finding is fixed.
if ((!smoke)); then
    fixed=$(comm -23 <(find "$known" -type f ! -name '.*' | sort) <(replay "$known" | sort))
    [[ -z $fixed ]] || xargs -d '\n' rm -f <<< "$fixed"
fi
check "$known" "earlier finding"
if [[ -d $fuzz/seeds ]]; then
    while IFS= read -r -d '' seed; do
        rel=${seed#"$fuzz/seeds"/}
        cp -f "$seed" "$corpus/${rel//\//-}"
    done < <(find "$fuzz/seeds" -type f ! -name '.*' -print0)
fi
[[ -n $(ls -A "$corpus") ]] || echo seed > "$corpus/seed"

export AFL_NO_UI=1 AFL_NO_AFFINITY=1 AFL_SKIP_CPUFREQ=1 AFL_I_DONT_CARE_ABOUT_MISSING_CRASHES=1
# afl-fuzz would skip a corpus entry that now crashes, and cmin would drop it: report it instead.
export AFL_CRASHING_SEEDS_AS_NEW_CRASH=1
# The corpus is a resumed one: its entries had CmpLog and full calibration in earlier runs.
export AFL_CMPLOG_ONLY_NEW=1 AFL_FAST_CAL=1

pids=()
start() {
    local name=$1
    shift
    cargo afl fuzz -i "$corpus" -o "$out" -t 5000 -G "${limit:-4096}" ${seconds:+-V "$seconds"} "${dicts[@]}" "$@" \
        > "$out/$name.log" 2>&1 &
    pids+=($!)
}
# One main instance with CmpLog (solves magic bytes and comparisons, -l 2AT also transformed and arithmetic ones), one
# with AddressSanitizer outside smoke runs, the rest at full speed, each with its own power schedule.
# ASan reserves terabytes of address space, so its instance limits single allocations instead.
start main -M main -m "$memory" -l 2AT -- "$fast"
first_fast=1
if ((jobs > 1 && !smoke)); then
    ASAN_OPTIONS=abort_on_error=1:symbolize=0:detect_leaks=0:detect_odr_violation=0:max_allocation_size_mb=$memory \
        start asan -S asan -m none -c - -- "$asan"
    first_fast=2
fi
if ((jobs > first_fast && max_len > 4096)); then
    limit=$max_len start big -S big -m "$memory" -c - -- "$fast"
    ((++first_fast))
fi
schedules=("-p explore" "-p rare -L 0" "-p coe" "-p exploit")
for ((i = first_fast; i < jobs; i++)); do
    # shellcheck disable=SC2086 # the schedule is two or four words
    start "fast$i" -S "fast$i" -m "$memory" -c - ${schedules[i % ${#schedules[@]}]} -- "$fast"
done
echo "fuzzing $target with $jobs instances; status: cargo afl whatsup $out"

interrupted=
trap 'interrupted=1' INT TERM
failed=
for pid in "${pids[@]}"; do
    wait "$pid" || failed=1
done
while [[ -n $(jobs -rp) ]]; do
    wait || true
done
trap - INT TERM

cargo afl whatsup -s -d "$out" || true

if [[ -n $failed && -z $interrupted ]]; then
    tail -n 20 "$out"/*.log
    echo "an afl-fuzz instance failed" >&2
    exit 1
fi

count=0
for file in "$out"/*/crashes/id* "$out"/*/hangs/id*; do
    kind=$(basename "$(dirname "$file")")
    # Shared machines stall, so a hang counts only if the fast build repeats it.
    [[ $file != */hangs/* ]] || ! timeout 10 "$fast" < "$file" > /dev/null 2>&1 || continue
    # AFL's file names contain ':', which CI artifact uploads reject.
    cp "$file" "$findings/$kind-$((++count))"
done

queues=()
for queue in "$out"/*/queue; do
    queues+=(-i "$queue")
done
rm -rf "$corpus.new"
if cargo afl cmin "${queues[@]}" -o "$corpus.new" -T all -m "$memory" -- "$fast" > "$work/cmin.log" 2>&1; then
    rm -rf "$corpus"
    mv "$corpus.new" "$corpus"
    echo "corpus: $(ls "$corpus" | wc -l) files"
else
    tail -n 20 "$work/cmin.log"
    echo "minimization failed, keeping the old corpus" >&2
fi

leaks=0
((smoke)) || while IFS= read -r file; do
    [[ -n $file ]] || continue
    cp "$file" "$findings/leak-$((++leaks))"
    ((++count))
done <<< "$(replay "$corpus")"
((leaks == 0)) || echo "$leaks inputs fail with leak detection on" >&2

if ((count)); then
    stamp=$(date +%s)
    for file in "$findings"/*; do
        cp "$file" "$known/$stamp-$(basename "$file")"
    done
    echo "$count findings in $findings" >&2
    echo "reproduce: $asan < $findings/<file>" >&2
    exit 1
fi
