S=/tmp/claude-0/s/538097521529/scratchpad; APP=$1; P=$2; . $S/ui/env.sh; start
W=$(xdotool search --name "Musiton" | tail -1); xdotool windowmove $W 0 0 windowsize $W 1600 900; sleep 1
r '{"cmd":"new","template":"House"}' >/dev/null; sleep 1; shot ${P}1
python3 - <<P2
from PIL import Image; print(Image.open("$S/ui/${P}1.png").size)
P2
