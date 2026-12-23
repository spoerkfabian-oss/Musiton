export HOME=/tmp/claude-0/s/538097521529/scratchpad/ui/home XDG_CONFIG_HOME=/tmp/claude-0/s/538097521529/scratchpad/ui/home/.config XDG_DATA_HOME=/tmp/claude-0/s/538097521529/scratchpad/ui/home/.local/share DISPLAY=:98 MUSITON_RENDERER=opengl
mkdir -p $XDG_CONFIG_HOME $XDG_DATA_HOME
B=/tmp/claude-0/s/538097521529/scratchpad/$APP
r() { $B --remote "$1"; }
shot() { r "{\"cmd\":\"screenshot\",\"path\":\"/tmp/claude-0/s/538097521529/scratchpad/ui/$1.png\"}" >/dev/null; }
clk() { r "{\"cmd\":\"click\",\"x\":$1,\"y\":$2,\"button\":\"${3:-left}\"${4:+,\"double\":true}}" >/dev/null; sleep 0.5; }
start() { (nohup $B --remote-control > /tmp/claude-0/s/538097521529/scratchpad/ui/app.log 2>&1 & echo $! > /tmp/claude-0/s/538097521529/scratchpad/ui/app.pid); sleep 7; }
stop() { kill $(cat /tmp/claude-0/s/538097521529/scratchpad/ui/app.pid); sleep 1; }
