#!/bin/sh
# notvm's helper for Linux. It shares the clipboard with your Mac (text: KDE as it comes, others with wl-clipboard,
# xclip or xsel; pictures: wl-clipboard or xclip), puts files and folders dropped on the machine's window into
# Downloads, sends the Mac what you put into the "To Mac" folder on the desktop, and shows its notifications on the
# Mac. While the Mac is in Low Power Mode it keeps the machine to the power-saver profile. It needs curl.
#
#   curl -s http://@ADDRESS@/linux.sh | sh              run it now, in this terminal; Ctrl-C stops it
#   curl -s http://@ADDRESS@/linux.sh | sh -s install    keep it: it then starts with your desktop session
#   curl -s http://@ADDRESS@/linux.sh | sh -s uninstall  undo `install`, leaving nothing behind
#
# `install` adds only these, all in your home folder, and `uninstall` removes exactly these:
#   ~/.local/share/notvm/helper.sh                       a copy of this script
#   ~/.config/autostart/notvm-helper.desktop             starts it with the desktop session
#   ~/.config/systemd/user/notvm-helper.service          the same, and starts it again if it stops
# and, only while it follows the Mac's Low Power Mode, ~/.local/share/notvm/power-before, the profile to go back to.
# If the machine was started with printing on, `install` also adds a printer called Mac (a PDF saved on the Mac and
# opened in Preview, or a printer of the Mac's, as the machine's printing was set up), with lpadmin; `uninstall` removes
# it again. Add --dry-run to see what a mode would do without doing it, --no-start to leave out starting or stopping
# anything, and --no-printer to leave the printer alone.
#
# The clock is apart, since setting it needs the administrator. A machine's clock stands still while the Mac sleeps
# and while the machine is suspended, and is then behind until something sets it, which needs a time server.
#
#   curl -s http://@ADDRESS@/linux.sh | sudo sh -s clock          set it again from the machine's clock chip, always
#   curl -s http://@ADDRESS@/linux.sh | sudo sh -s clock-remove   undo that
#
# `clock` adds /usr/local/lib/notvm/clock.sh and /etc/systemd/system/notvm-clock.service and nothing else. NixOS keeps
# that folder read-only, so there the service goes to /etc/systemd/system.control, with a link that starts it at boot.
base=http://@ADDRESS@
# lpadmin lives where only an administrator's PATH looks, on Debian among others. NixOS keeps every program in the last,
# which a service there does not look in by itself.
PATH=$PATH:/usr/sbin:/sbin:/run/current-system/sw/bin
mode=run
dry=
nostart=
noprinter=
for word in "$@"; do
    case $word in
    run | install | uninstall | clock | clock-remove | clock-run) mode=$word ;;
    --dry-run) dry=1 ;;
    --no-start) nostart=1 ;;
    --no-printer) noprinter=1 ;;
    *) echo "notvm: unknown word: $word (install, uninstall, clock, clock-remove, --dry-run, --no-start, --no-printer)" >&2; exit 2 ;;
    esac
done

# Where `install` puts things.
data=${XDG_DATA_HOME:-$HOME/.local/share}/notvm
config=${XDG_CONFIG_HOME:-$HOME/.config}
installed=$data/helper.sh
autostart=$config/autostart/notvm-helper.desktop
unit=$config/systemd/user/notvm-helper.service
# The printer: its name here, the note that it was `install` that made it, and where the Mac offers it.
printer=Mac
marker=$data/printer
gateway=${base#http://}
gateway=${gateway%:*}
lock=${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}/notvm-helper-$(id -u)
# There once the helper has acted on the Mac's Low Power Mode, until the Mac leaves it: the profile to go back to.
power_note=$data/power-before

# Do what the arguments say, or with --dry-run only say it.
act() {
    if [ -n "$dry" ]; then echo "notvm: would run: $*"; else "$@"; fi
}

# Write standard input to file $1.
put_file() {
    if [ -n "$dry" ]; then
        echo "notvm: would write $1:"
        sed 's/^/    /'
    else
        mkdir -p "$(dirname "$1")" && cat >"$1.new" && mv "$1.new" "$1"
    fi
}

# The text of the autostart entry and of the service, for the copy at $1. A % means something in both.
desktop_text() {
    path=$(printf %s "$1" | sed 's/%/%%/g')
    cat <<TEXT
[Desktop Entry]
Type=Application
Name=notvm helper
Comment=Shares the clipboard and files with the Mac that runs this machine
Exec=/bin/sh "$path"
Terminal=false
NoDisplay=true
X-GNOME-Autostart-enabled=true
TEXT
}

unit_text() {
    path=$(printf %s "$1" | sed 's/%/%%/g')
    cat <<TEXT
[Unit]
Description=notvm: shares the clipboard and files with the Mac
After=graphical-session.target
PartOf=graphical-session.target
ConditionEnvironment=|WAYLAND_DISPLAY
ConditionEnvironment=|DISPLAY

[Service]
ExecStart=/bin/sh "$path"
Restart=on-failure
RestartSec=5

[Install]
WantedBy=graphical-session.target
TEXT
}

# Whether this user's systemd can be told what to do.
have_systemd() {
    command -v systemctl >/dev/null && systemctl --user show-environment >/dev/null 2>&1
}

# Remove folder $1 if nothing is in it.
drop_empty() {
    [ -d "$1" ] || return 0
    if [ -n "$dry" ]; then echo "notvm: would remove $1 if it is empty"; else rmdir "$1" 2>/dev/null; fi
    return 0
}

# Add the Mac's printer, if the Mac offers one: its printing server answers a plain request in its own way.
add_printer() {
    uri=ipp://$gateway:631/ipp/print
    if [ -n "$dry" ]; then
        echo "notvm: would add the printer $printer at $uri, if the Mac is offering one"
        return 0
    fi
    kind=$(curl -s -m 3 -o /dev/null -w '%{content_type}' "http://$gateway:631/" 2>/dev/null)
    case $kind in
    application/ipp*) ;;
    *)
        echo "notvm: no printer added: the Mac is not offering one (turn printing on for this machine)"
        return 0
        ;;
    esac
    if ! command -v lpadmin >/dev/null; then
        echo "notvm: no printer added: lpadmin (CUPS) is not here. The address is $uri"
        return 0
    fi
    if [ ! -e "$marker" ] && lpstat -p "$printer" >/dev/null 2>&1; then
        echo "notvm: a printer called $printer is already here, and is left as it is"
        return 0
    fi
    if lpadmin -p "$printer" -E -v "$uri" -m everywhere -D 'Mac (notvm)' 2>/dev/null ||
        { command -v sudo >/dev/null && sudo -n lpadmin -p "$printer" -E -v "$uri" -m everywhere -D 'Mac (notvm)' 2>/dev/null; }; then
        mkdir -p "$data" && echo "$printer" >"$marker"
        echo "notvm: added the printer $printer"
    else
        echo "notvm: could not add the printer. As an administrator: lpadmin -p $printer -E -v $uri -m everywhere"
    fi
}

# Remove the printer if it was `install` that added it.
drop_printer() {
    [ -e "$marker" ] || return 0
    name=$(cat "$marker")
    if [ -n "$dry" ]; then
        echo "notvm: would remove the printer $name"
        return 0
    fi
    case $name in -* | '') name=$printer ;; esac
    lpadmin -x "$name" 2>/dev/null || { command -v sudo >/dev/null && sudo -n lpadmin -x "$name" 2>/dev/null; } ||
        echo "notvm: could not remove the printer $name. As an administrator: lpadmin -x $name"
    rm -f "$marker"
}

# The user's folder of kind $1, or $2 in the home folder. Where no folders have been set up, xdg-user-dir answers
# with the home folder itself, where dropped files are not wanted.
user_dir() {
    found=$(xdg-user-dir "$1" 2>/dev/null)
    case ${found%/} in
    '' | "${HOME%/}") printf %s "$HOME/$2" ;;
    *) printf %s "$found" ;;
    esac
}

# The clock service and the copy of this script it runs, in the system's folders. NOTVM_ROOT is for the tests.
clock_script=${NOTVM_ROOT:-}/usr/local/lib/notvm/clock.sh
clock_units=${NOTVM_ROOT:-}/etc/systemd/system
# A link on NixOS, into a store nothing can be written to: the folder for settings made at run time is used instead,
# which systemd reads too. `systemctl enable` cannot be used for a service there, so the link it would make is ours.
# Where the service is in the linked folder already, an earlier install could write there: it stays where it is.
clock_linked=
if [ -L "$clock_units" ] && [ ! -e "$clock_units/notvm-clock.service" ]; then
    clock_units=$clock_units.control
    clock_linked=$clock_units/multi-user.target.wants/notvm-clock.service
fi
clock_unit=$clock_units/notvm-clock.service

clock_unit_text() {
    cat <<TEXT
[Unit]
Description=notvm: sets the clock after the Mac has slept or the machine was suspended

[Service]
ExecStart=/bin/sh $clock_script clock-run
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
TEXT
}

# Set the clock at the chip's next second, to within a fraction of one: the chip gives whole seconds only, so a time
# worked out from one reading is up to a second out. $1 is the chip's last reading. A stopped chip never gets there.
set_on_the_second() {
    tries=0
    while [ "$tries" -lt 30 ]; do
        sleep 0.05
        read -r tick <"$chip" || return 0
        if [ "$tick" != "$1" ]; then
            now=$(date +%s) now_chip=$tick
            # Only ever forward: a clock that has reached this second by itself is left as it is.
            if [ "$now" -lt "$tick" ]; then date -s "@$tick" >/dev/null && now=$tick; fi
            return 0
        fi
        tries=$((tries + 1))
    done
}

# Watch for time that the machine did not see go by: the clock chip, which follows the Mac, has moved on further than
# the time the system has been running. The clock is then set on by that much, unless something else has already done
# it. Comparing each look with the one before leaves alone a clock that was set by hand or by a time server, and a
# chip that keeps local time. The first look has nothing before it: a clock behind the chip is then set to it, unless
# the system says the chip keeps local time.
keep_clock() {
    chip=${NOTVM_RTC:-/sys/class/rtc/rtc0/since_epoch}
    up=${NOTVM_UPTIME:-/proc/uptime}
    last_chip=
    while :; do
        if ! read -r now_chip <"$chip" || ! read -r now_up _ <"$up"; then
            echo "notvm: cannot read the clock chip ($chip)" >&2
            exit 1
        fi
        now_up=${now_up%.*}
        now=$(date +%s)
        if [ -z "$last_chip" ]; then
            if [ $((now_chip - now)) -gt 5 ] && ! grep -q '^LOCAL' "${NOTVM_ADJTIME:-/etc/adjtime}" 2>/dev/null; then
                if date -s "@$now_chip" >/dev/null; then
                    echo "notvm: the clock was $((now_chip - now)) seconds behind, and is set"
                    now=$now_chip
                fi
            fi
        else
            unseen=$((now_chip - last_chip - (now_up - last_up)))
            behind=$((now_chip - last_chip - (now - last)))
            [ "$unseen" -lt "$behind" ] && behind=$unseen
            # Whole seconds read at two moments can be one out, never two.
            if [ "$behind" -gt 1 ]; then
                if date -s "@$((now + behind))" >/dev/null; then
                    echo "notvm: the clock was $behind seconds behind, and is set"
                    now=$((now + behind))
                    # Where the clock and the chip agreed before, it can be set to the chip again, more exactly.
                    apart=$((last - last_chip))
                    if [ "$apart" -ge -1 ] && [ "$apart" -le 1 ]; then set_on_the_second "$now_chip"; fi
                fi
            fi
        fi
        last_chip=$now_chip last_up=$now_up last=$now
        # Often, so that the clock is right within a second of waking.
        sleep 0.5
    done
}

# The machine's power profile, from power-profiles-daemon or tuned, which offer the same service.
profile_get() {
    if command -v powerprofilesctl >/dev/null; then
        powerprofilesctl get 2>/dev/null
    else
        busctl get-property net.hadess.PowerProfiles /net/hadess/PowerProfiles net.hadess.PowerProfiles ActiveProfile \
            2>/dev/null | cut -d '"' -f 2
    fi
}

profile_set() {
    if command -v powerprofilesctl >/dev/null; then
        powerprofilesctl set "$1" >/dev/null 2>&1
    else
        busctl set-property net.hadess.PowerProfiles /net/hadess/PowerProfiles net.hadess.PowerProfiles ActiveProfile \
            s "$1" >/dev/null 2>&1
    fi
}

# Follow the Mac's Low Power Mode: $1 is `saver` or `normal`, and anything else (an older notvm) changes nothing. The
# profile is changed only when the Mac's choice does, so one picked in the machine meanwhile stays, and a machine that
# was saving power already is left so.
power() {
    case $1 in
    saver)
        [ -e "$power_note" ] && return 0
        before=$(profile_get)
        [ -n "$before" ] || return 0
        # Noted even where nothing changes, so that a profile picked later is not taken back.
        # Written down first: a helper stopped during the switch then still knows what to go back to.
        mkdir -p "$data" && echo "$before" >"$power_note" || return 0
        [ "$before" = power-saver ] && return 0
        if profile_set power-saver; then
            echo "notvm: the Mac is in Low Power Mode: power-saver"
        else
            rm -f "$power_note"
        fi
        ;;
    normal)
        [ -e "$power_note" ] || return 0
        case $(profile_get) in
        # No answer, as at shutdown: the note stays for when there is one.
        '') return 0 ;;
        power-saver)
            profile_set "$(cat "$power_note")" || return 0
            echo "notvm: the Mac has left Low Power Mode: $(cat "$power_note")"
            ;;
        esac
        rm -f "$power_note"
        ;;
    esac
}

# The helper is stopping: the machine is not left saving power. A profile picked meanwhile stays, and so does the
# note, so that the next start leaves it alone too.
power_stop() {
    if [ "$(profile_get)" = power-saver ]; then power normal; fi
}

# Stop a helper that is running, whoever started it.
stop_running() {
    other=$(cat "$lock/pid" 2>/dev/null)
    if [ -n "$other" ] && kill -0 "$other" 2>/dev/null; then
        act kill "$other"
    fi
}

case $mode in
clock | clock-remove)
    if [ -z "$dry" ] && [ -z "${NOTVM_ROOT:-}" ] && [ "$(id -u)" != 0 ]; then
        echo "notvm: setting the clock needs the administrator: curl -s $base/linux.sh | sudo sh -s $mode" >&2
        exit 1
    fi
    ;;
esac

case $mode in
clock-run)
    keep_clock
    ;;
clock)
    if ! command -v systemctl >/dev/null; then
        echo "notvm: the clock service needs systemd, which this system does not have" >&2
        exit 1
    fi
    if [ -n "$dry" ]; then
        echo "notvm: would fetch a copy of the script to $clock_script"
    else
        mkdir -p "$(dirname "$clock_script")" || exit 1
        case $0 in
        */* | *.sh) [ -f "$0" ] && cp "$0" "$clock_script.new" ;;
        *) curl -fsS "$base/linux.sh" -o "$clock_script.new" ;;
        esac
        if ! head -n 1 "$clock_script.new" 2>/dev/null | grep -q '^#!/bin/sh'; then
            rm -f "$clock_script.new"
            echo "notvm: could not get a copy of the script" >&2
            exit 1
        fi
        mv "$clock_script.new" "$clock_script"
    fi
    clock_unit_text | put_file "$clock_unit"
    if [ -z "$nostart" ]; then
        if [ -n "$clock_linked" ]; then
            act mkdir -p "$(dirname "$clock_linked")"
            act ln -sf ../notvm-clock.service "$clock_linked"
            act systemctl daemon-reload
        else
            act systemctl daemon-reload
            act systemctl enable notvm-clock.service
        fi
        act systemctl restart notvm-clock.service
    fi
    echo "notvm: the clock will be set after the Mac sleeps or a resume. To undo it: sudo sh -s clock-remove"
    exit 0
    ;;
clock-remove)
    if [ -z "$nostart" ] && command -v systemctl >/dev/null; then
        if [ -n "$clock_linked" ]; then
            act systemctl stop notvm-clock.service
        else
            act systemctl disable --now notvm-clock.service
        fi
    fi
    for file in $clock_linked "$clock_unit" "$clock_script"; do
        if [ -e "$file" ]; then act rm -f "$file"; fi
    done
    if [ -n "$clock_linked" ]; then
        drop_empty "$(dirname "$clock_linked")"
        drop_empty "$clock_units"
    fi
    if [ -z "$nostart" ] && command -v systemctl >/dev/null; then act systemctl daemon-reload; fi
    drop_empty "$(dirname "$clock_script")"
    echo "notvm: the clock is left alone from now on."
    exit 0
    ;;
install)
    if [ -n "$dry" ]; then
        echo "notvm: would fetch a copy of the script to $installed"
    else
        mkdir -p "$data" || exit 1
        # Run from a file, copy it; run from a pipe, ask for it again.
        case $0 in
        */* | *.sh) [ -f "$0" ] && cp "$0" "$installed.new" ;;
        *) curl -fsS "$base/linux.sh" -o "$installed.new" ;;
        esac
        if ! head -n 1 "$installed.new" 2>/dev/null | grep -q '^#!/bin/sh'; then
            rm -f "$installed.new"
            echo "notvm: could not get a copy of the script" >&2
            exit 1
        fi
        mv "$installed.new" "$installed"
    fi
    desktop_text "$installed" | put_file "$autostart"
    unit_text "$installed" | put_file "$unit"
    if [ -z "$nostart" ]; then
        if have_systemd; then
            act systemctl --user daemon-reload
            act systemctl --user enable notvm-helper.service
        fi
        # The service starts with the next session; this starts it now. Two never run at once.
        if [ -n "$dry" ]; then
            echo "notvm: would start it now"
        else
            nohup /bin/sh "$installed" >/dev/null 2>&1 &
        fi
    fi
    if [ -z "$noprinter" ]; then add_printer; fi
    echo "notvm: installed. To undo it: curl -s $base/linux.sh | sh -s uninstall"
    exit 0
    ;;
uninstall)
    if [ -z "$nostart" ]; then
        if have_systemd; then
            act systemctl --user disable --now notvm-helper.service
        fi
        stop_running
        act power normal
    fi
    if [ -z "$noprinter" ]; then drop_printer; fi
    for file in "$autostart" "$unit" "$installed" "$power_note"; do
        if [ -e "$file" ]; then act rm -f "$file"; fi
    done
    if [ -z "$nostart" ] && have_systemd; then act systemctl --user daemon-reload; fi
    # Folders it made, if nothing of yours is in them.
    drop_empty "$data"
    drop_empty "$config/systemd/user"
    drop_empty "$config/systemd"
    drop_empty "$config/autostart"
    if [ -z "$XDG_DATA_HOME" ]; then
        drop_empty "$HOME/.local/share"
        drop_empty "$HOME/.local"
    fi
    outbox="$(user_dir DESKTOP Desktop)/To Mac"
    drop_empty "$outbox/Sent"
    drop_empty "$outbox"
    echo "notvm: uninstalled. Files in Downloads and in the To Mac folder, if it has any, are yours and stay."
    exit 0
    ;;
esac

# Running, which one does at a time.
if ! mkdir "$lock" 2>/dev/null; then
    other=$(cat "$lock/pid" 2>/dev/null)
    if [ -n "$other" ] && kill -0 "$other" 2>/dev/null; then
        echo "notvm: already running"
        exit 0
    fi
    rm -rf "$lock"
    mkdir "$lock" || exit 1
fi
echo $$ >"$lock/pid"
# KDE's own clipboard service needs nothing installed.
if command -v qdbus6 >/dev/null && qdbus6 org.kde.klipper /klipper >/dev/null 2>&1; then
    get() { qdbus6 org.kde.klipper /klipper getClipboardContents 2>/dev/null; }
    put() { qdbus6 org.kde.klipper /klipper setClipboardContents "$(cat)" >/dev/null 2>&1; }
elif [ -n "$WAYLAND_DISPLAY" ] && command -v wl-copy >/dev/null; then
    # Without a type, wl-paste gives a picture as text when there is no text.
    get() { wl-paste --no-newline --type text 2>/dev/null; }
    put() { wl-copy; }
elif [ -n "$DISPLAY" ] && command -v xclip >/dev/null; then
    get() { xclip -selection clipboard -o 2>/dev/null; }
    put() { xclip -selection clipboard -i; }
elif [ -n "$DISPLAY" ] && command -v xsel >/dev/null; then
    get() { xsel -b -o 2>/dev/null; }
    put() { xsel -b -i; }
else
    echo "notvm: no clipboard: that needs a desktop session and wl-clipboard (Wayland) or xclip (X11)"
    get() { :; }
    put() { cat >/dev/null; }
fi
# Pictures need wl-clipboard or xclip: KDE's clipboard service hands over only text.
if [ -n "$WAYLAND_DISPLAY" ] && command -v wl-copy >/dev/null; then
    picture() { wl-paste --list-types 2>/dev/null | grep -qx image/png && wl-paste --type image/png 2>/dev/null; }
    show() { wl-copy --type image/png; }
elif [ -n "$DISPLAY" ] && command -v xclip >/dev/null; then
    picture() {
        xclip -selection clipboard -t TARGETS -o 2>/dev/null | grep -qx image/png &&
            xclip -selection clipboard -t image/png -o 2>/dev/null
    }
    show() { xclip -selection clipboard -t image/png -i; }
else
    picture() { :; }
    show() { cat >/dev/null; }
fi
scratch=$(mktemp -d) || exit 1
trap 'rm -rf "$scratch" "$lock"' EXIT
downloads=$(user_dir DOWNLOAD Downloads)
outbox="$(user_dir DESKTOP Desktop)/To Mac"
mkdir -p "$downloads" "$outbox/Sent"
ask() { curl -fsS -H 'X-Notvm: 1' "$@" 2>/dev/null; }

# Unpack zip $1 into folder $2, with whatever there is to do it.
unpack() {
    if command -v bsdtar >/dev/null; then
        bsdtar -xf "$1" -C "$2"
    elif command -v unzip >/dev/null; then
        unzip -q "$1" -d "$2"
    else
        python3 -m zipfile -e "$1" "$2"
    fi
}

# A name in folder $1 like $2 that no file has yet.
unused() {
    candidate="$1/$2"
    number=2
    while [ -e "$candidate" ]; do
        candidate="$1/$number $2"
        number=$((number + 1))
    done
    printf %s "$candidate"
}

# Notifications shown here are also shown on the Mac. dbus-monitor prints each call's arguments one a line, the
# top-level ones indented by three spaces: the program's name, its number, its icon, the title, then the text.
# They go through a named pipe, not a `|`, so that both ends can be stopped with the helper.
monitor= reader=
if command -v dbus-monitor >/dev/null && [ -n "$DBUS_SESSION_BUS_ADDRESS" ] && mkfifo "$scratch/notices"; then
    dbus-monitor --session "type='method_call',interface='org.freedesktop.Notifications',member='Notify'" \
        >"$scratch/notices" 2>/dev/null &
    monitor=$!
    while IFS= read -r line; do
        case $line in
        *member=Notify*) count=0 title= ;;
        '   string "'*)
            count=$((count + 1))
            value=${line#   string \"}
            value=${value%\"}
            case $count in
            3) title=$value ;;
            4) printf '%s\n%s' "$title" "$value" | ask --data-binary @- "$base/notify" >/dev/null ;;
            esac
            ;;
        esac
    done <"$scratch/notices" &
    reader=$!
fi

echo "notvm: sharing with your Mac. Put files for the Mac in: $outbox"
echo "notvm: Ctrl-C stops it."
# What is already here is not sent, so starting this never replaces what the Mac has copied. The text last known to be
# on both sides is kept in a file, which this and the loop that follows the Mac both go by, one at a time: in between,
# what one has just put here looks like a copy made here, and would be sent back over what the Mac has copied since.
hold() { while ! mkdir "$scratch/held" 2>/dev/null; do sleep 0.1; done; }
release() { rmdir "$scratch/held"; }
printf %s "$(get)" >"$scratch/last"
picture >"$scratch/here.png"
pictured=$(cksum <"$scratch/here.png")

# The Mac's text, as it is copied: each request is held until the Mac's clipboard changes, or for 25 seconds, and says
# where its count is, which is what the next one asks from.
follow() {
    since=none
    while :; do
        code=$(ask -m 40 -H "X-Since: $since" -H 'X-Wait: 25' -D "$scratch/head" -o "$scratch/mac.txt" -w '%{http_code}' "$base/clipboard")
        count=$(sed -n 's/^[Xx]-[Cc]hange: *//p' "$scratch/head" 2>/dev/null | tr -d '\r\n')
        if [ "$code" = 200 ] || [ "$code" = 204 ]; then
            mac=$(cat "$scratch/mac.txt")
            hold
            if [ "$code" = 200 ] && [ -n "$mac" ] && [ "$mac" != "$(cat "$scratch/last")" ]; then
                # Noted only if it arrived: else the guest's old text would pass for a new copy and be sent to the Mac.
                if printf %s "$mac" | put; then printf %s "$mac" >"$scratch/last"; fi
            fi
            release
            [ -n "$count" ] && since=$count && continue
        fi
        # Not answered, or by one that does not hold requests: not faster than once a second.
        sleep 1
    done
}
follow &
follower=$!
trap 'kill "$follower" $monitor $reader 2>/dev/null; power_stop; drop_empty "$data"; rm -rf "$scratch" "$lock"' EXIT
trap 'exit 0' INT TERM HUP
since=none
# What separates the fields of the list of files.
tab=$(printf '\t')
while :; do
    # Read before the lock is taken: a program here that does not answer must not keep the Mac's text from arriving.
    # If that has arrived meanwhile, what was read may be it, so nothing is sent this time.
    last=$(cat "$scratch/last")
    here=$(get)
    hold
    if [ -n "$here" ] && [ "$here" != "$last" ] && [ "$last" = "$(cat "$scratch/last")" ]; then
        printf %s "$here" | ask -m 30 --data-binary @- "$base/clipboard" >/dev/null && printf %s "$here" >"$scratch/last"
    fi
    release

    # A picture the Mac copied since the last one is shown here; one copied here goes to the Mac. The Mac's count of
    # what was copied says which is newer.
    answer=$(ask -o "$scratch/mac.png" -w '%{http_code} %header{x-change}' -H "X-Since: $since" "$base/image")
    if [ "${answer%% *}" = 200 ] && [ -s "$scratch/mac.png" ]; then
        show <"$scratch/mac.png"
        pictured=$(cksum <"$scratch/mac.png")
    elif picture >"$scratch/here.png" && [ -s "$scratch/here.png" ] &&
        [ "$(cksum <"$scratch/here.png")" != "$pictured" ]; then
        pictured=$(cksum <"$scratch/here.png")
        answer="200 $(ask --data-binary @"$scratch/here.png" -o /dev/null -w '%header{x-change}' "$base/image")"
    fi
    [ -n "${answer#* }" ] && since=${answer#* }

    power "$(ask "$base/power")"

    ask "$base/files" | while IFS="$tab" read -r id size name kind; do
        target=$(unused "$downloads" "$name")
        if [ "$kind" = folder ]; then
            # A folder comes as a zip of what is in it.
            zip=$(mktemp) || continue
            if ask -o "$zip" "$base/files/$id" && mkdir -p "$target.part" && unpack "$zip" "$target.part" &&
                mv "$target.part" "$target"; then
                ask -X POST "$base/done/$id" >/dev/null
                echo "notvm: received $target"
            else
                rm -rf "$target.part"
            fi
            rm -f "$zip"
        elif ask -o "$target.part" "$base/files/$id" && mv "$target.part" "$target"; then
            ask -X POST "$base/done/$id" >/dev/null
            echo "notvm: received $target"
        else
            rm -f "$target.part"
        fi
    done

    for file in "$outbox"/*; do
        [ -f "$file" ] || continue
        # One that was changed a moment ago may still be being copied here.
        changed=$(stat -c %Z "$file" 2>/dev/null) || continue
        [ $(($(date +%s) - changed)) -ge 3 ] || continue
        name=${file##*/}
        hex=$(printf %s "$name" | od -An -v -tx1 | tr -d ' \n')
        if ask -H "X-Name-Hex: $hex" -T "$file" "$base/send" >/dev/null; then
            mv "$file" "$(unused "$outbox/Sent" "$name")"
            echo "notvm: sent $name"
        fi
    done
    sleep 1
done
