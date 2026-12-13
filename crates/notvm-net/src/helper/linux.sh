#!/bin/sh
# notvm's helper for Linux: run it in your desktop session. It shares the clipboard with your Mac (text: KDE as it
# comes, others with wl-clipboard, xclip or xsel; pictures: wl-clipboard or xclip), puts files and folders dropped on
# the machine's window into Downloads, sends the Mac what you put into the "To Mac" folder on the desktop, and shows
# its notifications on the Mac. It needs curl.
base=http://@ADDRESS@
tab=$(printf '\t')
# KDE's own clipboard service needs nothing installed.
if command -v qdbus6 >/dev/null && qdbus6 org.kde.klipper /klipper >/dev/null 2>&1; then
    get() { qdbus6 org.kde.klipper /klipper getClipboardContents 2>/dev/null; }
    put() { qdbus6 org.kde.klipper /klipper setClipboardContents "$(cat)" >/dev/null 2>&1; }
elif [ -n "$WAYLAND_DISPLAY" ] && command -v wl-copy >/dev/null; then
    get() { wl-paste --no-newline 2>/dev/null; }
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
trap 'rm -rf "$scratch"' EXIT
downloads=$(xdg-user-dir DOWNLOAD 2>/dev/null)
desktop=$(xdg-user-dir DESKTOP 2>/dev/null)
downloads=${downloads:-$HOME/Downloads}
outbox="${desktop:-$HOME/Desktop}/To Mac"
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
if command -v dbus-monitor >/dev/null && [ -n "$DBUS_SESSION_BUS_ADDRESS" ]; then
    dbus-monitor --session "type='method_call',interface='org.freedesktop.Notifications',member='Notify'" 2>/dev/null |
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
        done &
fi

echo "notvm: sharing with your Mac. Put files for the Mac in: $outbox"
echo "notvm: Ctrl-C stops it."
# What is already here is not sent, so starting this never replaces what the Mac has copied.
last=$(get)
picture >"$scratch/here.png"
pictured=$(cksum <"$scratch/here.png")
since=none
while :; do
    mac=$(ask "$base/clipboard")
    if [ -n "$mac" ] && [ "$mac" != "$last" ]; then
        printf %s "$mac" | put
        last=$mac
    else
        here=$(get)
        if [ -n "$here" ] && [ "$here" != "$last" ]; then
            printf %s "$here" | ask --data-binary @- "$base/clipboard" >/dev/null && last=$here
        fi
    fi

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
