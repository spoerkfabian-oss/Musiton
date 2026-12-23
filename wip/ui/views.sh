# views.sh APP PREFIX : piano roll, device, mixer pictures at 1600x900
S=/tmp/claude-0/s/538097521529/scratchpad; APP=$1; P=$2; . $S/ui/env.sh
clk 680 145 left d; sleep 0.6; shot ${P}_roll
Y=$3
clk 150 $Y; sleep 0.6; shot ${P}_device
clk 210 $Y; sleep 0.6; shot ${P}_mixer
clk 90 $Y; sleep 0.6; shot ${P}_steps
clk 33 $Y; sleep 0.4
