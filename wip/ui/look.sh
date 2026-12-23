# look.sh: opens the Phonk/House song with the new look and takes the first pictures
S=/tmp/claude-0/s/538097521529/scratchpad; cp /home/user/Musiton/.claude/worktrees/ui-look/target/debug/musiton $S/musiton_look
APP=musiton_look; . $S/ui/env.sh; pgrep -f "Xvfb :98" >/dev/null || (Xvfb :98 -screen 0 1600x900x24 >/dev/null 2>&1 &)
start; W=$(xdotool search --name "Musiton" | tail -1); xdotool windowmove $W 0 0 windowsize $W 1600 900; sleep 1
r '{"cmd":"new","template":"House"}' >/dev/null; sleep 1; shot look1
