#!/bin/bash
# Builds the owner's apps one after the other and takes a picture of each.
S=/tmp/claude-0/s/538097521529/scratchpad/pdf; O=$S/shots; R=/home/user/spoerkfabian-oss
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_OPT_LEVEL=1
b() { (cd $R/$1 && cargo build -q -p $2) > $O/$1.build 2>&1; echo "$1 build $?"; }
b timesaver trace-app; (cd $R/timesaver && printf 'click "Load demo"\nwait\nscreenshot %s\n' $O/timesaver.png | timeout 60 target/debug/trace-app --remote-control > $O/timesaver.log 2>&1)
b knowlify knowlify-app; (cd $R/knowlify && timeout 60 xvfb-run -a -s "-screen 0 1600x1000x24" target/debug/knowlify --demo --screenshot $O/knowlify.png > $O/knowlify.log 2>&1)
b creative-hub hub-app; (cd $R/creative-hub && timeout 60 xvfb-run -a -s "-screen 0 1600x1000x24" $(ls target/debug/{creative-hub,hub-app} 2>/dev/null | head -1) --demo --screenshot $O/hub.png > $O/hub.log 2>&1)
b sysmon sysmon-app; (cd $R/sysmon && B=$(ls target/debug/{sysmon,sysmon-app} 2>/dev/null | head -1); for t in disk hardware; do timeout 90 xvfb-run -a -s "-screen 0 1600x1000x24" $B --screenshot $O/sysmon_$t.png --tab $t /usr > $O/sysmon_$t.log 2>&1; done)
b ambiton ambiton-app
b soundify soundify-app
ls $O; echo DONE
