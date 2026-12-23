#!/bin/bash
S=/tmp/claude-0/s/538097521529/scratchpad/pdf
(apt-get update -q; apt-get install -y -q glslc mesa-vulkan-drivers vulkan-tools libvulkan-dev libxrandr-dev libxinerama-dev libxcursor-dev libxi-dev libxkbcommon-dev libwayland-dev wayland-protocols extra-cmake-modules libasound2-dev) > $S/ungine_apt.log 2>&1; echo "apt $?"
cd /home/user/spoerkfabian-oss/ungine && cmake -B build -G Ninja -DCMAKE_BUILD_TYPE=Release > $S/ungine_cmake.log 2>&1; echo "cmake $?"
