#!/bin/sh
# Luanti (Minetest) with Minetest Game in the lab VM: a new world with a fixed seed, seen from a fixed place, and the
# frame rate from Mesa's HUD. Copy it into the guest and run it there: ./luanti-run.sh <label> [seconds]
# Needs: sudo apt-get install luanti luanti-game-minetest. The world and logs are left in ~/lt-<label>.
# The view is checked by eye with `scripts/lab-vm.sh shot` after about 80 s. The last three samples are the shutdown.
L=$1; T=${2:-100}
W=$HOME/lt-$L; rm -rf "$W" /tmp/hud-$L; mkdir -p "$W/world/worldmods/view" /tmp/hud-$L
cat >"$W/world/world.mt" <<E
gameid = minetest
backend = sqlite3
player_backend = sqlite3
auth_backend = sqlite3
mod_storage_backend = sqlite3
E
cat >"$W/world/worldmods/view/init.lua" <<'E'
core.register_on_joinplayer(function(p)
  core.set_timeofday(0.5)
  p:set_physics_override({gravity = 0, speed = 0, jump = 0})
  p:set_pos({x = 0, y = 55, z = 0})
  p:set_look_horizontal(0.6)
  p:set_look_vertical(0.55)
end)
E
printf 'name = view\n' >"$W/world/worldmods/view/mod.conf"
cat >"$W/conf" <<E
screen_w = 1280
screen_h = 720
autosave_screensize = false
fps_max = 1000
fps_max_unfocused = 1000
vsync = false
viewing_range = 100
fixed_map_seed = 12345
mg_name = v7
time_speed = 0
static_spawnpoint = 0,55,0
enable_damage = false
enable_sound = false
E
export DISPLAY=:0
GALLIUM_HUD=fps GALLIUM_HUD_PERIOD=1 GALLIUM_HUD_VISIBLE=false GALLIUM_HUD_DUMP_DIR=/tmp/hud-$L \
  timeout $T luanti --go --world "$W/world" --name lab --config "$W/conf" --logfile "$W/log" >"$W/out" 2>&1
echo "rc $?"
echo "fps samples: $(wc -l </tmp/hud-$L/fps)"
head -n -3 /tmp/hud-$L/fps | tail -n 40 | awk '{s+=$1;n++; if(min==""||$1<min)min=$1; if($1>max)max=$1} END {printf "average FPS over last %d s: %.1f (min %.1f max %.1f)\n", n, s/n, min, max}'
grep -a -i -E "error|warn|OpenGL|renderer|shader" "$W/log" "$W/out" | cut -c1-220 | head -20
