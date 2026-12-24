#!/bin/bash
# Same checks as check.sh; after the build, clippy and the test groups run side by side.
cd ${DIR:-/home/user/Musiton} || exit 1
T=$(mktemp -d); export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=${JOBS:-3}
cargo fmt --all -- --check >$T/fmt 2>&1 || { tail -20 $T/fmt; echo "FMT FAILED"; exit 1; }
cargo test --workspace --no-run -q >$T/build 2>&1 || { grep -E "^error" -A8 $T/build | head -40; echo "BUILD FAILED"; exit 1; }
run() { local n=$1; shift; "$@" >$T/$n 2>&1; echo $? >$T/$n.rc; }
run devices cargo test -q -p musiton-devices &
run rest cargo test -q --workspace --exclude musiton-devices &
wait
run clippy cargo clippy --workspace --all-targets -q -- -D warnings
bad=0
for n in clippy devices rest; do
  if [ "$(cat $T/$n.rc)" != 0 ]; then bad=1; echo "$n FAILED"; grep -E "^error|FAILED|panicked|^warning" -A6 $T/$n | head -40; fi
done
echo "tests passed: $(cat $T/devices $T/rest | grep -oE 'ok\. [0-9]+ passed' | awk '{s+=$2} END{print s}')"
[ $bad = 0 ] && echo ALLGREEN; exit $bad
