#!/bin/sh
# notvm's clipboard for Linux: run it in your desktop session. It needs curl and one of wl-clipboard, xclip or xsel.
url=http://@ADDRESS@/clipboard
if [ -n "$WAYLAND_DISPLAY" ] && command -v wl-copy >/dev/null; then
    get() { wl-paste --no-newline 2>/dev/null; }
    put() { wl-copy; }
elif command -v xclip >/dev/null; then
    get() { xclip -selection clipboard -o 2>/dev/null; }
    put() { xclip -selection clipboard -i; }
elif command -v xsel >/dev/null; then
    get() { xsel -b -o 2>/dev/null; }
    put() { xsel -b -i; }
else
    echo "notvm: install wl-clipboard (Wayland) or xclip (X11), then run this again" >&2
    exit 1
fi
echo "notvm: sharing the clipboard with your Mac. Ctrl-C stops it."
# What is already here is not sent, so starting this never replaces what the Mac has copied.
last=$(get)
while :; do
    mac=$(curl -fsS -H 'X-Notvm: 1' "$url" 2>/dev/null)
    if [ -n "$mac" ] && [ "$mac" != "$last" ]; then
        printf %s "$mac" | put
        last=$mac
    else
        here=$(get)
        if [ -n "$here" ] && [ "$here" != "$last" ]; then
            printf %s "$here" | curl -fsS -H 'X-Notvm: 1' --data-binary @- "$url" >/dev/null 2>&1 && last=$here
        fi
    fi
    sleep 1
done
