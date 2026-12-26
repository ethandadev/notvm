# What works: systems, apps and games

## Systems

Tried on 26 and 27 December 2026 on an M3 Max, without a window on the Mac. Only ARM (arm64) systems run.

"notvm" is the version it was tried with. **1.1 test build** is the code almost five hours before 1.1.0 was finished
(commit `c25ff013`), not 1.1.0 itself. 3D means OpenGL on the Mac's graphics card (virgl), where nothing else is said.
A machine's clock is behind after a suspend, by about the time it was suspended, until the system asks a time server.

<!-- compat:systems -->
14 in all: 11 work, 2 work with issues, 0 do not work, 1 was only started.

| System | notvm | Result | What was done | What to know | Not tried |
| --- | --- | --- | --- | --- | --- |
| **Fedora KDE Plasma Desktop** 45 (live image) | 1.1.0 | **works** | Installed from its live desktop. Plasma, Firefox, change of screen size, network, sound, 3D, restart, power button, snapshot, suspend | The power button opens Plasma's shut-down screen and waits for you | Vulkan, microphone |
| **Kali Linux** 2026.4 (network installer) | 1.1 test build | **works** | Installed, with a small Xfce desktop. Change of screen size, network, sound, 3D, restart, power button, snapshot, suspend | After a change of screen size Xfce needs `xrandr --output Virtual-1 --auto`. The installer's package step hung on slow mirrors, so ssh and the desktop were added by hand | Kali's full desktop and tools, Vulkan |
| **Void Linux** rolling (live image 20250202), Xfce | 1.1.0 | **works** | Installed by hand: its own installer refuses this image. Xfce, change of screen size, network, sound, 3D, restart, power button, snapshot, suspend | Xfce needs `xrandr --output Virtual-1 --auto` after a change of screen size, and ignores the power button until it is set to shut down | Vulkan, microphone |
| **NixOS** 26.11 (minimal image), labwc | 1.1.0 | **works** | Installed from a configuration with a small desktop. Change of screen size, network, sound, 3D, restart, power button, snapshot, suspend | Sound starts muted in the system. The clock stayed 39 s behind after a suspend, as no time server answered | a larger desktop, Vulkan |
| **Chimera Linux** rolling (live image 20261103), labwc | 1.1.0 | **works** | Installed with its installer, a small desktop added. Change of screen size, network, sound, 3D, restart, power button, snapshot, suspend | NetworkManager has to be enabled first. The published image itself has three damaged files | GNOME, Plasma, Xfce, the power button with a desktop open, Vulkan, microphone |
| **Alpine Linux** 3.25.1, Xfce | 1.0.0 (installation), 1.1 test build | **works** | Installed with `setup-alpine`, Xfce added. Change of screen size, network, 3D, restart, power button, snapshot, suspend | Its `virt` kernel has no driver for the sound card; the `lts` kernel sees it. Xfce needs `xrandr --output Virtual-1 --auto` after a change of screen size | playing and recording sound, Vulkan |
| **Debian** 13.8 (network installer) | 1.1 test build | **works** | Installed with the text installer, without a desktop. Change of screen size, network, sound, 3D, restart, power button, snapshot, suspend | After a suspend the first ssh connection failed once or twice | a desktop in this run (see the programs below, which ran in Debian 13), Vulkan |
| **Ubuntu Server** 26.10 | 1.1.0 | **works** | Installed with the text installer, offline because its mirror was slow. Network, sound, 3D, restart, power button, snapshot, suspend | In a smaller window the text console keeps its old size, so its last lines are cut off; probably the system's own | a desktop, Vulkan |
| **Rocky Linux** 10.3, Minimal Install | 1.1.0 | **works** | Installed with the graphical installer. Change of screen size, network, sound, 3D (off screen), restart, power button, snapshot, suspend |  | a desktop, 3D in a window, Vulkan |
| **Gentoo** minimal image 20261220, OpenRC | 1.1.0 | **works** | Installed with ready-made packages. Network, sound, restart, snapshot, suspend | The power button needs the package `acpid`. The text console is cut off in a smaller window, as in Ubuntu Server | 3D (the ready-made Mesa has no virgl driver), a desktop, microphone |
| **FreeBSD** 15.2, minimal set | 1.1 test build | **works** | Installed with the text installer. Network, sound, restart, power button, snapshot, suspend | The screen does not follow a change of size. Sound needs `kldload snd_hda`. A program attached to `--serial-socket` is cut off when the system restarts and has to connect again (notvm's, in 1.0.0 too) | a desktop, microphone |
| **OpenBSD** 8.0, with its own desktop (xenodm, fvwm) | 1.1.0 | **works, with issues** | Installed over the serial console. Desktop with `--gpu`, network, sound, restart, power button, snapshot, suspend | A change of screen size while it runs is not followed; `--screen` at the start works. With `--gpu` the installer takes no keys, so leave that out until it is installed. On a 16 GB disk its automatic layout filled `/usr` | the installer in the app's window, packages from its mirror |
| **OpenWrt** 25.12.7 (armsr/armv8) | 1.1 test build | **works, with issues** | The ready-made image. Change of screen size, 3D, restart, snapshot, suspend | No network at first: its image has a driver for neither the Intel nor the USB network card. It worked after `kmod-e1000` was added from a USB stick. No sound driver. It ignores the power button; `poweroff` works | `--nic virtio`, which is newer than 1.1.0; Vulkan |
| **openSUSE Tumbleweed** snapshot 20261223 (network installer) | 1.1.0 | started only | Its graphical installer: screen, keyboard, network, restart, suspend. Stopped at the licence page, which a person has to accept |  | installation, desktop, sound, 3D, power button, snapshot |
<!-- /compat:systems -->

These were tried earlier, with notvm 0.8.0 to the code of 1.0.0, and not again:

| System | Result | How far it was tried |
|---|---|---|
| Arch Linux ARM | **works** | used with a KDE Plasma desktop and 3D, from a disk made by this project's scripts; the Archboot installer the app offers was not tried through to the end |
| Windows 11 ARM | **works, with limits** | on a machine made by 0.9.0: installed with TPM and Secure Boot, runs to the desktop. No 3D, and little else tried. On a machine made by 1.0.0: the installer starts and sees its disk, nothing further tried |
| Ubuntu 26.04 | **boots** | the official cloud image: network, disk, restart and power button. Not its installer or a desktop |
| Fedora 45 | **boots** | the official cloud image, the same checks. Not its installer or a desktop |
| macOS | **not proven** | the app can fetch it and start its installation on Apple's Virtualization framework, but no installation has been finished in a test |
| Windows or Linux for Intel PCs | **doesn't run** | single x86-64 programs can run inside an ARM Linux: [x86 programs](x86-programs.md) |

A system that isn't listed was not tried. An ARM Linux that starts from UEFI, as most do, has a good chance. The exact
checks are in [Systems tried](command-line.md#systems-tried).

## Apps and games in a Linux guest

Tried on 26 and 27 December 2026 in a Debian 13 machine with 4 processors and 4 GB. "Works" means used for a few minutes
and doing its job, not only started. The machine had no sound card in these runs, so sound went no further than Debian's
own mixer, and nobody heard it. Programs that need an account, a purchase or a licence that a person has to accept were
taken only as far as they go without. The internet line was slow, so anything over about 700 MB was left out.

### What has a problem

<!-- compat:problems -->
| Program | notvm | Result | Whose fault | What was done | What is wrong |
| --- | --- | --- | --- | --- | --- |
| **Blender** 4.3.2 | 1.0.0 | **works, with issues** | notvm's | On the virtual GPU it only shows 'OpenGL 4.3 or higher is required' and will not run. With LIBGL_ALWAYS_SOFTWARE=1 (llvmpipe): default cube in solid view, extrude in edit mode, X-ray, a 640x360 32-sample Cycles render (3 s, headless). Sculpting failed: no brushes, voxel remesh 'failed to create mesh', and the sculpt Mesh Filter drag then crashed Blender | The virtual graphics card offers OpenGL 4.1, as the Mac does; Blender 4 asks for 4.3. Sculpting fails without a display too, so that part is not notvm's. The slower way through Zink is described further down |
| **Cool Retro Term** 1.2.0 | 1.0.0, 1.1 test build, 1.1.0 | **works, with issues** | notvm's | Typed shell commands into it (they ran and wrote their file), printed 40 scrolling lines. On the virtual GPU the text that scrolled away stays on screen under the new text (unreadable where they overlap), still there after a minute; the same run with LIBGL_ALWAYS_SOFTWARE=1 is clean. A static screen is drawn correctly | Letters are missing or old ones stay under the new text once it scrolls; with the guest's software drawing it is clean. Seen again with 1.1.0. Fixed in the code after 1.1.0, not tried again here |
| **GZDoom** 4.14.2 with Freedoom 0.13.0 | 1.0.0, 1.1 test build, 1.1.0 | **works, with issues** | notvm's | With Vulkan: walked, turned, fired, took damage, over 100 FPS, picture right. With OpenGL, its default: black. Started from its menu on 1.1.0 it was black in 3 of 3 runs, and right in 3 of 3 with the guest's software drawing | notvm's renderer makes a shader that the Mac refuses (clip distances). Until that is fixed choose Vulkan in GZDoom. A fix is in the code after 1.1.0, not tried again here. Started straight into a map it is black with software drawing too, which is not notvm's |
| **Godot editor** 4.8 stable with the dodge_the_creeps demo (2D, Compatibility renderer) | 1.1 test build, 1.1.0 | **works, with issues** | notvm's | Editor opened the demo; Play ran the game, but on virgl the game froze on 'Get Ready' after Start (in the editor and standalone, each time Start was pressed), and once the editor window itself stopped repainting. With LIBGL_ALWAYS_SOFTWARE=1 in the guest the same game played (score counted, game over) | With the Compatibility renderer (OpenGL) a game with particles freezes: the Mac's OpenGL refuses a command and the program's 3D stops. Seen again with 1.1.0. Fixed in the code after 1.1.0, not tried again here. Godot's Vulkan renderers worked in an earlier test |
| **Dolphin emulator** 2503 (Debian) with homebrew Swiss r2191 and FCEUltra GX 4.1.0 | 1.1 test build | **does not work** | not known | Both .dol programs boot (title bar JITARM64, OpenGL, HLE; CPU thread at 100%) but the window stays black with no frame or FPS counter after 40 to 60 s; the same with LIBGL_ALWAYS_SOFTWARE=1 (Swiss) and with the cached interpreter in single core (FCEUltra GX). No picture, so not usable in this test | Black with the guest's software drawing too, so not the virtual graphics card. Whose fault it is was not found; no real game was tried |
| **KeePassXC** 2.7.10 | 1.1 test build, 1.1.0 | **works, with issues** | the program's | Database locked with a key file (no typed password): unlocked, added an entry with a generated password, saved, quit, reopened: entry there | Crashes at start (every time, in the check with 1.1.0 too) when it is given a key file and a database on the command line. The crash is in its own window code and also happens with no display. Started plainly it runs |
| **WebGPU page** Chromium 156.0.8078.159 | 1.0.0, 1.1 test build | **works, with issues** | the program's | With --enable-unsafe-webgpu the sample cube draws and the local compute gives all 1048576 values right, but the adapter is always SwiftShader (software), also with --3d and with Chromium's Vulkan and ANGLE flags. Forcing native Vulkan (--enable-features=Vulkan --use-vulkan=native --ignore-gpu-blocklist --use-angle=vulkan) aborted Chromium's GPU process a few seconds after start in 3 of 3 runs on 1.1 and 3 of 3 on 1.0.0; the Mac log says 'vkr: failed to look up object N of type 5' (a semaphore), 'vkWaitSemaphoreResourceMESA resulted in CS error', and the context is destroyed. Same flags on the guest's software Vulkan (lavapipe): 0 of 3 | Draws and computes right, but in software: Chromium is offered no graphics card for WebGPU. Forcing Vulkan with flags ends its GPU process (6 of 6). It was traced to Chromium and the guest's Vulkan driver |
| **Steam (through box64)** steam launcher 1.0.0.87, bootstrap 32-bit binary; box64 0.3.4 | 1.1 test build | **works, with issues** | not known | Start only: its 32-bit starter program runs under box64, then stops with "Steam data link does not exist". No window was seen | It was run without its launcher script, which makes that link. Its agreement needs a person |
| **PPSSPP** 2.0.2 with homebrew CM File Manager 4.12 | 1.1 test build | **works, with issues** | not known | Booted the homebrew, moved in its file list by keyboard and opened a folder; icons and layout drawn right. File names are not drawn, the same with LIBGL_ALWAYS_SOFTWARE=1, so not virgl | File names are not drawn, with the guest's software drawing too, so not the virtual graphics card. Only a small file manager was run, no game |
<!-- /compat:problems -->

### Everything tried

<!-- compat:apps -->
98 in all: 70 work, 8 work with issues, 1 does not work, 10 were only started, 9 were not tried or have no ARM build.

#### Office and web

| Program | notvm | 3D | Result | What was done, and what to know |
| --- | --- | --- | --- | --- |
| **LibreOffice Writer** 26.8.3.1 | 1.0.0 | off | **works** | Typed heading, bold and plain lines, inserted a table, saved as docx in the GUI, quit and reopened: same content and formatting |
| **LibreOffice Calc** 26.8.3.1 | 1.0.0 | off | **works** | Entered a small table with a SUM formula, saved as xlsx, reopened: values and formula kept |
| **LibreOffice Impress** 26.8.3.1 | 1.0.0 | off | **works** | Two slides with titles and text, saved as pptx in the GUI, quit and reopened: both slides there |
| **Evince** 48.1-3+deb13u1 | 1.0.0 | off | **works** | Opened a PDF, changed page, searched for text, zoomed |
| **Xournal++** 1.2.6 | 1.0.0 | off | **works** | Opened a PDF, drew strokes with the pointer in two colours, added a text box, saved as xopp. Crashed at start until librsvg2-common was added: the lab image was installed without recommended packages, so GTK could not load SVG icons. Guest packaging, not notvm |
| **CherryTree** 1.2.0 | 1.0.0 | off | **works** | Made a node and a child node with text, saved as ctb, quit and reopened: tree and text there |
| **Firefox ESR** 153.9.0 | 1.0.0 | off | **works** | Used a local test page (typing, button, animated canvas, 2e8-step JS loop 1.5 s, WebGL2 context present) and loaded debian.org pages in tabs. Web pages loaded slowly; the Mac's own connection was as slow (about 10-20 KB/s per connection) |
| **Obsidian** 1.16.2 | 1.0.0 | off | **works** | Created a vault, wrote a note with heading, bold and a wiki link, reading view and graph showed them, file on disk matched |
| **Chromium** 156.0.8078.159 | 1.0.0 | off | **works** | Used a local test page (typing, button, animated canvas, JS loop 367 ms) and loaded debian.org in a second tab. With 3D off WebGL2 is not available (Chromium does not fall back to software WebGL by default) |
| **Epiphany (GNOME Web)** 48.5 | 1.0.0 | off | **works** | Used a local test page (typing, button, animated canvas, JS loop 169 ms, WebGL present) and loaded debian.org |
| **Thunderbird** 153.9.0esr | 1.0.0 | off | **works** | Opened a saved .eml message, enabled the local calendar and created an event. No mail account was set up, so sending and receiving were not tried |
| **Zotero** 11.0 | 1.0.0 | off | **works** | Added a book item, attached a PDF and read it in Zotero's built-in reader. No checksum is published next to the tarball; no account or sync |
| **Okular** 25.04.2 | 1.1 test build | off | **works** | Opened a 5-page PDF, jumped to a page, searched a word, drew a highlight over text and saved it into the file (/Highlight present on disk); closed and reopened: the highlight was still there |
| **Scribus** 1.6.3 | 1.1 test build | off | **works** | New document, text frame with typed text, a rectangle, saved as sla, exported PDF (text read back from it), quit and reopened the sla: both objects there |
| **GnuCash** 5.10 | 1.1 test build | off | **works** | Made a new account set, saved the book, entered a salary and a groceries transaction, running balance right (2415.80), made an Account Summary report, quit and reopened the book: kept |
| **OnlyOffice** 10.0.0-169 | 1.1 test build | off | **works** | Wrote a document with a heading and bold text, saved as docx; a spreadsheet with a SUM formula (42), saved as xlsx; quit and reopened the docx and one made by LibreOffice: both showed correctly (file contents checked). No account or cloud used |
| **Tor Browser** 16.0.4 | 1.1 test build | off | **works** | Started it, pressed Connect (connected within 90 s), loaded check.torproject.org, which said the browser is configured to use Tor |
| **WebGL page** Chromium 156.0.8078.159 | 1.1 test build | opengl | **works** | A local WebGL2 page names 'ANGLE (Mesa, virgl (Apple M3 Max), OpenGL 4.1)' and clears its canvas; the aquarium draws correctly with all textures: 60 fps with 500 fish, 34 fps with 10000. Hardware accelerated with no flags |
| **Google Earth web** web, Chromium 156 | 1.1 test build | opengl | **works** | Opened the Bernese Alps in 3D with terrain, labels and a place card, moved and zoomed the camera into a ridge; drawn correctly |
| **WebGPU page** Chromium 156.0.8078.159 | 1.0.0, 1.1 test build | vulkan | **works, with issues** | With --enable-unsafe-webgpu the sample cube draws and the local compute gives all 1048576 values right, but the adapter is always SwiftShader (software), also with --3d and with Chromium's Vulkan and ANGLE flags. Forcing native Vulkan (--enable-features=Vulkan --use-vulkan=native --ignore-gpu-blocklist --use-angle=vulkan) aborted Chromium's GPU process a few seconds after start in 3 of 3 runs on 1.1 and 3 of 3 on 1.0.0; the Mac log says 'vkr: failed to look up object N of type 5' (a semaphore), 'vkWaitSemaphoreResourceMESA resulted in CS error', and the context is destroyed. Same flags on the guest's software Vulkan (lavapipe): 0 of 3 (see above) |

#### Files and passwords

| Program | notvm | 3D | Result | What was done, and what to know |
| --- | --- | --- | --- | --- |
| **FileZilla** 3.68.1 | 1.1 test build | off | **works** | Site Manager SFTP connection (key file) to the guest's own ssh server, uploaded a 20 MB file and a text file, downloaded a file; contents matched. Dragging between panes with the test's synthetic pointer did nothing; double-click transfer was used, so drag and drop is not judged |
| **KeePassXC** 2.7.10 | 1.1 test build, 1.1.0 | off | **works, with issues** | Database locked with a key file (no typed password): unlocked, added an entry with a generated password, saved, quit, reopened: entry there (see above) |
| **Syncthing** 1.29.5 | 1.1 test build | off | **works** | Two instances in the guest paired through the web GUI, folder shared and accepted; 30 MB and a text file synced (identical), a file written on the second side came back to the first. Both instances ran in one guest over 127.0.0.1; sync with another computer not tried. 'syncthing cli ... folders ID devices add' panicked (the program's) |
| **qBittorrent** 5.1.0 | 1.1 test build | off | started only | Started it: the window drew and showed its Legal Notice. Went no further, so no torrent was downloaded. The first run asks for a legal notice to be acknowledged (content shared is your sole responsibility); that is for a person to do. OK was not pressed |
| **Nextcloud client** 3.16.7 | 1.1 test build | off | started only | Started it: the account wizard opened and drew. No further, so nothing was synced. Needs an account |
| **Calibre** 8.5.0+ds-1+deb13u3 | 1.1 test build | off | **works** | First-run wizard, added an EPUB through Add books, converted it to PDF in the GUI (text read back from the PDF), opened the book in the viewer and turned to chapter two |
| **Timeshift** 24.06.6-2 | 1.1 test build | off | **works** | Ran the setup wizard (RSYNC), made a snapshot of the system (12 GB, under 2 minutes), checked the snapshot held the old content of a changed file; the restore preview listed exactly the changed file to restore and the added file to delete. Stopped at the restore disclaimer and cancelled, then deleted the snapshot. The restore itself (and its reboot) was not run: it asks to accept a no-warranty disclaimer |
| **Bitwarden** 2026.11.2 | 1.1 test build | off | started only | Started it: the window drew and showed the log-in page (email, single sign-on). No further. Needs an account |

#### Chat

| Program | notvm | 3D | Result | What was done, and what to know |
| --- | --- | --- | --- | --- |
| **Telegram** 5.7.2 (trixie-backports) | 1.1 test build | off | started only | Started it, went from the welcome page to the login page; it got a QR code from Telegram's servers. No further. Needs an account |
| **Element** 1.12.38 | 1.1 test build | off | started only | Started it, reached the welcome and sign-in pages; the window drew right. Needs an account |
| **Discord (web)** site as of 26 December, in Chromium 156.0.8078.159 | 1.1 test build | off | started only | The login page loaded and drew, with its animated background and QR code, after about 5 minutes on the slow line. No further. Needs an account |
| **Slack (web page)** site as of 26 December, in Chromium 156.0.8078.159 | 1.1 test build | off | started only | The sign-in page loaded and drew within 3 minutes. No further. Needs an account |

#### Pictures, film, sound and 3D

| Program | notvm | 3D | Result | What was done, and what to know |
| --- | --- | --- | --- | --- |
| **VLC** 3.0.24 | 1.0.0 | opengl | **works** | Played a 1080p H.264 cut of Big Buck Bunny full screen on a loop for about 90 s through its gl output; picture correct, 4 late/dropped-picture log lines. No video decoding on the GPU (vaInitialize fails) |
| **GIMP** 3.0.4 | 1.0.0 | opengl | **works** | Opened a 3840x2160 film frame, painted strokes, Selective Gaussian Blur with live preview and applied it, added a text layer, exported a 1.5 MB JPEG |
| **Audacity** 3.7.3 | 1.0.0 | opengl | **works** | Opened 40 s of film audio, normalized it, played it (recording of the guest's PulseAudio monitor peaked at -1.0 dB, mean -27 dB), exported WAV |
| **mpv** 0.40.0 | 1.0.0 | opengl | **works** | Played a 3840x2160 30 fps H.264 film full screen (software decode, vo=gpu on virgl) for several minutes; picture correct. Dropped 119-250 of 600 frames in 20 s while the Mac load was 45-100; three later runs at load about 32-50 dropped 0, 79 and 21. Dropped 0 to 250 of 600 frames in 20 s while the Mac was busy with other work, none in one run. Crashes on exit in some runs, which is the guest's |
| **Inkscape** 1.4 | 1.0.0 | opengl | **works** | Drew a rectangle, circle, star and text, coloured, selected, duplicated and moved them, exported a PNG page |
| **OpenSCAD** 2021.01 | 1.0.0 | opengl | **works** | Wrote a difference/torus model, previewed it, rotated the view, full CGAL render (31 s), exported a 1 MB STL |
| **LibreCAD** 2.2.0.2 | 1.0.0 | opengl | **works** | Drew a 200x120 outline and two circles by typed commands, zoomed to fit, saved a DXF |
| **Blender** 4.3.2 | 1.0.0 | opengl | **works, with issues** | On the virtual GPU it only shows 'OpenGL 4.3 or higher is required' and will not run. With LIBGL_ALWAYS_SOFTWARE=1 (llvmpipe): default cube in solid view, extrude in edit mode, X-ray, a 640x360 32-sample Cycles render (3 s, headless). Sculpting failed: no brushes, voxel remesh 'failed to create mesh', and the sculpt Mesh Filter drag then crashed Blender (see above) |
| **Krita** 5.2.9 | 1.0.0 | opengl | **works** | New A4 canvas, painted strokes with several brush presets (plain and textured), saved a PNG |
| **darktable** 5.0.1 | 1.0.0, 1.1 test build | opengl | **works** | Opened a 4K frame in the darkroom, raised the exposure with live preview, exported a JPEG; preview and export right. A first run noted a blotchy preview. That was the viewer used to look at the screenshot, not the screen |
| **digiKam** 8.6.0 | 1.1 test build | opengl | **works** | First-run wizard over ~/Pictures (4 pictures, one 4K), rated 4 stars and tagged, image editor: flip and rotate the 4K frame and Save As New Version (meadow_v1.jpg, 1.4 MB, written), searched by the tag (both versions found), full-screen slideshow. Finding faces and automatic tags not tried: an 855 MB download |
| **FreeCAD** 1.0.0 | 1.1 test build | opengl | **works** | Ran a Python part script in the GUI (plate, wall, holes, boss, torus; saved FCStd and STEP), orbited with the mouse, switched wireframe/flat/top/axonometric views, made a Body, drew a rectangle sketch on XY with the mouse, padded it and saved |
| **KiCad** 9.0.2 | 1.1 test build | opengl | **works** | Opened the pic_programmer demo board in the PCB editor, tried a move and saved, opened the 3D viewer and rotated the board, ran DRC from kicad-cli (1 violation, 0 unconnected), placed a resistor from the 22130-symbol chooser in the schematic editor, saved, ran ERC (3 violations). kicad-demos, -symbols and -footprints added (about 55 MB); kicad-packages3d (348 MB) not installed, so only the demo's own part models show in 3D. DRC/ERC counts not compared with the untouched demo |
| **Kdenlive** 24.12.3 | 1.1 test build | opengl | **works** | Added a 1080p clip, put it on the timeline, cut it with two razor cuts, deleted two pieces and moved the rest to the start, played it in the project monitor, added Sepia, rendered MP4-H264/AAC (7.6 s, 227 frames, correct sepia picture). No video decoding or encoding on the GPU in the guest. Kdenlive warns frei0r plugins are missing (not installed) |
| **OBS Studio** 30.2.3 | 1.1 test build | opengl | **works** | Added a Display Capture (XSHM) source, recorded the screen for 70 s while a film played in mpv: 1280x720 H.264+AAC file, 2120 frames (30 fps), a frame from it shows the desktop and film correctly, sound mean -28 dB; OBS logged 16 lagged frames (0.7%). Streaming not tried |
| **Ardour** 8.12.0 | 1.1 test build | opengl | **works** | New session on the PulseAudio backend, imported a 40 s stereo WAV as a track, played about 13 s (monitor recording peak -34.9 dB, the same as Ardour's meter), exported a 40 s 16-bit WAV with its loudness report. recording a take and low-latency ALSA/JACK not tried. Ardour warns of the guest's locked-memory limit (Debian's default) |
| **LMMS** 1.2.2 | 1.1 test build | opengl | **works** | Opened the Impulslogik-Zen demo, played it (30 s recording of the guest's sound, mean -12 dB, meters moving), added three notes in the piano roll and played the pattern, rendered the unchanged demo from the command line (3 min 41 s WAV in 30 s) |
| **MuseScore** 3.2.3 | 1.1 test build | opengl | **works** | Entered 14 notes by keyboard into a new score, saved it, exported WAV (64 s, peak -0.1 dB) and PDF from the command line, reopened it and played it (monitor recording peak -17.8 dB). The first session played no sound; after a restart of the program it did. Cause not found |
| **QGIS** 3.40.6 | 1.1 test build | opengl | **works** | Loaded a 100-polygon and a 3000-point layer, counted points per polygon with Processing (sum 3000), graduated colour style, zoomed and panned with the mouse, saved and reopened the project, opened a 3D map view from the View menu and tilted and rotated it. Creating the 3D view from a --code startup script crashed QGIS (signal 11), the same with LIBGL_ALWAYS_SOFTWARE=1, so not notvm's; from the menu it works |
| **Stellarium** 24.3 | 1.1 test build | opengl | **works** | Full-screen sky with landscape and atmosphere, switched on constellation lines, names and artwork, searched and centred the Orion Nebula and Saturn, zoomed to 0.02 degrees: rings, globe and labelled moons drawn correctly with ground and atmosphere off. 11 to 47 FPS by its own counter |

#### Code and servers

| Program | notvm | 3D | Result | What was done, and what to know |
| --- | --- | --- | --- | --- |
| **Cool Retro Term** 1.2.0 | 1.0.0, 1.1 test build, 1.1.0 | opengl | **works, with issues** | Typed shell commands into it (they ran and wrote their file), printed 40 scrolling lines. On the virtual GPU the text that scrolled away stays on screen under the new text (unreadable where they overlap), still there after a minute; the same run with LIBGL_ALWAYS_SOFTWARE=1 is clean. A static screen is drawn correctly (see above) |
| **Neovim** NVIM v0.10.4 | 1.0.0 | off | **works** | Wrote a Python program in nvim in xterm on the guest desktop, ran it with :!, edited with :%s, ran it again in a split :terminal; correct output |
| **Node.js small site** v20.19.2 | 1.0.0 | off | **works** | HTTP site on :3000: 50 POSTed notes saved to a file and listed, 353750 requests at 50 in flight for 60 s with 0 errors; also answered the Mac through an ssh tunnel. Built-in http module, no npm packages |
| **Emacs** GNU Emacs 30.1 (GTK) | 1.1 test build | off | **works** | GUI Emacs on the guest desktop: wrote a Python file, ran it with M-x compile (correct output), split windows, ran commands in M-x shell, query-replaced a function name and ran it again, made an Org table with Tab, dired; all saved files read back right |
| **PostgreSQL** 17.12 | 1.1 test build | off | **works** | Loaded 3,000,000 rows, indexed and queried them (indexed lookup 1.8 ms), pgbench 8 clients for 120 s: 563,414 transactions, 0 failed; pg_dump and pg_restore gave the same count and sum; data intact after a service restart |
| **Docker with a web server** docker.io 26.1.5, nginx 1.31.11 (nginx:alpine) | 1.1 test build | off | **works** | Built an image with a Dockerfile, served it on :8080 and a bind-mounted second nginx on a user network (name lookup and live edit worked), 742,148 requests at 50 in flight in 90 s with 0 errors, 50 MB file with matching checksum in the guest and on the Mac through an ssh tunnel; container came back after a Docker restart |
| **Podman** 5.4.2 | 1.1 test build | off | **works** | Rootless: pulled alpine from Docker Hub, loaded the nginx image, ran a pod with a bind-mounted nginx on a published port (529,804 requests at 50 in flight in 60 s, 0 errors), built an image from a Containerfile and ran it with a memory limit, pod stop and start. Installed with --no-install-recommends, so pods needed catatonit and systemd cgroups needed dbus-user-session (both Debian recommends); installing them fixed it; alpine pull took 1.5 min on the slow line |
| **gitg (Git GUI)** 44 | 1.1 test build | off | **works** | Opened a repo with a branch and merge (graph drawn right), read diffs, staged a changed and a new file by double-click, typed a message and committed; git log shows the commit. Toolbar icons show as placeholders: no icon theme in this minimal desktop (--no-install-recommends) |
| **VSCodium** 1.143.17232 | 1.1 test build | off | **works** | Opened a folder, edited and saved a JavaScript file, ran it in the integrated terminal, searched the folder, committed from Source Control (git log shows it), stopped at a breakpoint under the Node debugger |
| **Go** go1.24.4 linux/arm64 | 1.1 test build | off | **works** | Fetched github.com/google/uuid with go get, go vet, go test -race passed, built an HTTP server and loaded it with 50 goroutines: 8,923,399 good responses, 0 bad in 90 s; run again in xterm on the desktop |
| **Rust build of a real crate (ripgrep)** rustc/cargo 1.85.1, ripgrep 15.1.0 | 1.1 test build | off | **works** | cargo install ripgrep --locked: fetched and built the release binary in 3m 13s on 4 processors; used it on /usr/include, the Go source and /usr/share/doc, 6 runs gave the same file list as grep -r |
| **Python with Jupyter** Python 3.13.5, Jupyter Notebook 6.4.13, NumPy 2.2.4, Matplotlib 3.10.1 | 1.1 test build | off | **works** | Notebook server in the guest opened in Firefox ESR on the desktop; ran four cells by keyboard (platform, 1500x1500 matrix product 1.24 s, a plot drawn inline, a 10^7 sum) and saved; the saved file has all four outputs. NumPy uses Debian's reference BLAS with --no-install-recommends |
| **.NET** .NET SDK 10.0.405, runtime 10.0.16 | 1.1 test build | off | **works** | New web and console projects, a NuGet package added (Humanizer.Core), Release build, ASP.NET site served 5,023,913 requests from 50 client threads in 90 s with 0 errors, a parallel console program ran on 4 processors as Arm64; run again in xterm on the desktop |
| **Zed** Zed 1.33.0 (arm64 Linux) | 1.1 test build | off | **works** | Opened a folder, edited and saved a Python file, ran it in the built-in terminal (correct output), project search found the matches in both files. With 3D off it warns of an unsupported graphics card and goes on; not tried with 3D on |
| **Java with Gradle** OpenJDK 21.0.13, Gradle 9.9.4 | 1.1 test build | off | **works** | gradle init of a Java application with JUnit 5 (dependencies from Maven Central), build and test passed (1 test, 0 failures, 1 min 23 s the first time), run used a parallel stream on aarch64; edited the source and ran gradle build run again in xterm on the desktop; daemon stayed up |
| **WireGuard** wireguard-tools 1.0.20210914, kernel module | 1.1 test build | off | **works** | Tunnel wg0 (wg-quick, with a preshared key) to a peer in a second network namespace of the same guest: ping 0% loss, a 512 MB file over the tunnel had the same sha256, 8 more fetches at 0.77 to 0.87 GB/s, handshake and counters in wg show. Both ends inside the one guest (no second machine used), so it tests the guest kernel and tools, not notvm's network |
| **Cockpit** Cockpit 337 | 1.1 test build | off | **works** | Web console in Firefox ESR in the guest: overview, administrative access, stopped and started containerd from its service page (systemctl agreed), ran a command in the built-in terminal (its file was written), storage page showed the disk, its partitions and write graph. Served by cockpit-ws with a local session on 127.0.0.1, so the password login page was not tried; the TLS socket on :9090 answered 200 |
| **k3s** v1.37.4+k3s1 | 1.1 test build | off | **works** | Single-node cluster Ready; deployed nginx with a ConfigMap page and a NodePort service, 185,471 requests at 50 in flight for 60 s with 0 errors while scaling 3 to 8 pods, deleted 3 pods and they came back, in-cluster name lookup answered. traefik, metrics-server and servicelb were left out |
| **Tailscale** 1.106.6 | 1.1 test build | off | started only | Daemon started, made its network interface; 'tailscale up' gave a login link; reached the relay servers over TCP. Needs an account. No UDP on this line, on the Mac itself neither |
| **Pi-hole** Core 6.7, FTL 6.9.1, web 6.6.2 | 1.1 test build | off | **works** | Built its blocklist (91,975 domains), dashboard in Firefox ESR; names resolved through it, blocked ones answered 0.0.0.0, a domain added with deny was blocked and with allow answered again; 1,020,917 queries in 60 s from 10 threads with 40 failures (rate limit switched off first). The flood then filled Docker's default 64 MB /dev/shm and FTL exited (its own log: No space left on device); it started again. Plain UDP queries come back truncated on this line, the Mac's own too, so clients retry over TCP. Published on 127.0.0.2, so no other device used it |
| **Jellyfin** 12.4.0 (server, web, ffmpeg7) | 1.1 test build | off | started only | Server started and served its setup wizard to Firefox ESR in the guest; its ffmpeg turned a 60 s 1080p film into 720p HLS in 5 s and the result decoded. Library and playback not tried: its setup needs a user account made |

#### Games and emulators

| Program | notvm | 3D | Result | What was done, and what to know |
| --- | --- | --- | --- | --- |
| **SuperTuxKart** 1.4 | 1.0.0 | opengl | **works** | Raced on lighthouse 1920x1200 fullscreen for about 2 minutes with arrow keys, picture right; 30 s AI profile run at 68 FPS |
| **0 A.D.** 0.27.0 | 1.0.0 | opengl | **works** | Skirmish vs Petra AI (random mainland) 1920x1200 for about 3 minutes: box-selected women, sent them to gather (food 300 to 430), trained a Celtic woman (population 9 to 10), scrolled the map; picture right. Started with -autostart and -nosound |
| **DOSBox** 0.74-3 | 1.0.0 | opengl | **works** | Fullscreen: mounted a folder, dir, wrote and typed back a file, ran a hand-made 53-byte mode 13h animation, left it with a key and exit; pictures right. Sound not tested (SDL dummy audio). No third-party DOS game was downloaded |
| **OpenTTD** 14.1 (OpenGFX) | 1.0.0 | opengl | **works** | New random map, window at 1920x1170, road tool built road (money fell from 100,000 to 98,189), fast forward through 10 game months, saved the game (file checked); picture right. Run with -v sdl-opengl, sound and music off |
| **Luanti** 5.10.0 | 1.0.0 | opengl | **works** | Walked, flew up/looked with the mouse, placed 3 blocks (stack 999 to 996) on generated terrain, fullscreen 1920x1200 for about 3 minutes; FPS 18-26 on screen. Used a tiny game written for the test (Debian ships none; no ContentDB download). Relative mouse look worked |
| **Doom (Chocolate Doom + Freedoom)** 3.1.0 / freedoom 0.13.0 | 1.0.0 | opengl | **works** | Fullscreen, map 1 of Freedoom 2: walked, turned, fired (ammo 50 down to 26), was hit by monsters (health 20%); picture right |
| **SuperTux** 0.6.3 | 1.1 test build | opengl | **works** | Fullscreen 1920x1200 for about 3 minutes in the level Welcome to Antarctica: ran, jumped, died and respawned at the start; picture right, on-screen counter 67 FPS average (min 42) |
| **ScummVM** 2.9.0 with Beneath a Steel Sky 0.0372 | 1.1 test build | opengl | **works** | Fullscreen 1920x1200, OpenGL output: skipped the intro, walked the character to the door by mouse, saved to slot 1 through the ScummVM menu (save file checked); picture right |
| **Battle for Wesnoth** 1.18.5 | 1.1 test build | opengl | **works** | Fullscreen 1920x1200, skirmish on The Freelands against the computer: recruited units, ended turns, reached turn 3 (the AI played in between); picture right. Run with --nosound |
| **GZDoom** 4.14.2 with Freedoom 0.13.0 | 1.0.0, 1.1 test build, 1.1.0 | opengl and vulkan | **works, with issues** | With Vulkan: walked, turned, fired, took damage, over 100 FPS, picture right. With OpenGL, its default: black. Started from its menu on 1.1.0 it was black in 3 of 3 runs, and right in 3 of 3 with the guest's software drawing (see above) |
| **Godot editor** 4.8 stable with the dodge_the_creeps demo (2D, Compatibility renderer) | 1.1 test build, 1.1.0 | opengl (virgl) | **works, with issues** | Editor opened the demo; Play ran the game, but on virgl the game froze on 'Get Ready' after Start (in the editor and standalone, each time Start was pressed), and once the editor window itself stopped repainting. With LIBGL_ALWAYS_SOFTWARE=1 in the guest the same game played (score counted, game over) (see above) |
| **RetroArch** 1.20.0+dfsg-2+b1 with Nestopia core; homebrew Thwaite 0.04 | 1.1 test build | opengl | **works** | Fullscreen 1920x1200 on virgl: started Thwaite, played a level by keyboard (score 4900, ruined town, pause), saved a state with F2 and loaded it with F4; picture right |
| **Dolphin emulator** 2503 (Debian) with homebrew Swiss r2191 and FCEUltra GX 4.1.0 | 1.1 test build | opengl | **does not work** | Both .dol programs boot (title bar JITARM64, OpenGL, HLE; CPU thread at 100%) but the window stays black with no frame or FPS counter after 40 to 60 s; the same with LIBGL_ALWAYS_SOFTWARE=1 (Swiss) and with the cached interpreter in single core (FCEUltra GX). No picture, so not usable in this test (see above) |
| **Prism Launcher** 12.0.0 | 1.1 test build | opengl | started only | Set-up wizard, main window and the Add Instance dialog, which downloaded and listed the Minecraft versions; picture right. Not taken further: launching needs a Microsoft account. Works only as far as it goes without an account; no instance was made or started. An 'error running the update check' box appeared at first start (cause not looked for) |
| **Steam (through box64)** steam launcher 1.0.0.87, bootstrap 32-bit binary; box64 0.3.4 | 1.1 test build | off | **works, with issues** | Start only: its 32-bit starter program runs under box64, then stops with "Steam data link does not exist". No window was seen (see above) |
| **PPSSPP** 2.0.2 with homebrew CM File Manager 4.12 | 1.1 test build | opengl | **works, with issues** | Booted the homebrew, moved in its file list by keyboard and opened a folder; icons and layout drawn right. File names are not drawn, the same with LIBGL_ALWAYS_SOFTWARE=1, so not virgl (see above) |

#### Not tried

| Program | Why |
| --- | --- |
| **Joplin** | Project's GitHub release has no Linux arm64 build (its .deb says Architecture: amd64). Started installing the Flathub aarch64 package and stopped it. 645 MB, too large for the test's slow line |
| **Signal** | Signal's own apt repository has no arm64 package list (404). Flathub has an aarch64 build (159.5 MB plus runtime and GL extension); installing it was stopped while still on the first runtime part after about 20 minutes, so it never started. Too slow to download on the test's line, and it needs a phone account |
| **Zoom** | The download page offers only an Intel build for Linux. The web version was not tried |
| **IntelliJ IDEA Community** | Not installed: the official arm64 archive is 1,511 MB (data.services.jetbrains.com), over the 700 MB limit on this line. The limit is the test's, not notvm's; an arm64 Linux build exists |
| **Ollama with the smallest model** | Not installed: the official arm64 archive is 1,823 MB (content-length of the GitHub release asset), over the 700 MB limit; Debian 13 has no ollama package. The limit is the test's, not notvm's; an arm64 Linux build exists |
| **Home Assistant** | Not installed: the official arm64 container image is 677 MB compressed; the shared line gave 50 to 60 KB/s during this test (Mac and guest alike), about 3 hours for it. The limit is the line's, not notvm's; an arm64 image exists |
| **Xonotic** | Nothing installed: not in Debian 13; Flathub's download_size for the app alone is 1.2 GB plus a runtime, over the 700 MB limit for this run. An arm64 build exists |
| **OpenRCT2** | Nothing installed: not in Debian 13; release v0.5.8 on GitHub has no Linux arm64 build (x86_64 only), and the Flathub aarch64 build needs a runtime of about 270 MB plus GL extensions, too slow at the measured ~60 kB/s; the game also needs the data of RollerCoaster Tycoon 2, a paid product. An arm64 build exists |
| **Minecraft server** | Not started: the server runs only after accepting the Minecraft EULA (eula=true), which needs a person. Java 21 (openjdk-21-jre-headless) installed from apt in the machine |
<!-- /compat:apps -->

## Earlier runs, 18 to 20 December

**Versions.** The first apps (18 December 2026) were run with notvm 0.8.0 and with the 0.9.0 checkout, before the release.
The games, Godot, Wine and Blender (19 December) and the Zink runs (20 December) were run with builds of the checkout
after 0.9.0 was released; it still reported 0.9.0, as the version number had not been changed, so those are the code
that became 1.0.0, not 0.9.0 as released. The tables below keep the results as they were found;
what was tried again later is in the tables above.

The Mac's side was virglrenderer 1.3.0 built by `scripts/build-virgl.sh` with the patches in `patches/virglrenderer`.
Guest: the Debian 13 lab machine ([lab-vm.md](lab-vm.md)), arm64, kernel 6.12.121, Mesa 25.0.7 for OpenGL and
26.1.6 (backports) for Vulkan. Host: M3 Max, macOS 26. The guest ran headless, with no window on the Mac.

Most runs used 2 vCPUs and 4 GiB (`--cpus 2 --mem 4096`). The first few used 4 vCPUs while `apt` was installing in the
background. Every run was short, and no benchmark was repeated, so a figure here is a rough single timing, not a
benchmark. [benchmarks.md](benchmarks.md) has the careful numbers.

### Results

"Mode" is the lab script's option (`scripts/lab-vm.sh start --vulkan` gives the 2D adapter, virgl OpenGL and Venus
Vulkan). **Works**: did what was asked. **Issue**: worked, with the problem described. **Broken**: did not work.

| App | Version | Mode | Result | What was done, timing |
|---|---|---|---|---|
| LibreOffice | 26.8 (nogui) | any | works | `soffice --headless --convert-to pdf` of a text file: 0.4 s. CSV to xlsx: 0.15 s |
| GIMP | 3.0.4 | any | works | Script-Fu batch: load a 640x480 PNG, invert, scale to 1280x960, save: 1.4 s. (GIMP 2 scripts need GIMP 3's calls: `gimp-image-get-selected-drawables`, `--batch-interpreter=plug-in-script-fu-eval`, and `--quit`, or GIMP waits for ever) |
| Inkscape | 1.4 | any | works | SVG to a 1600x1200 PNG: 0.3 s |
| ImageMagick | 7.1 | any | works | 1920x1080 `plasma:fractal`: 0.85 s |
| ffmpeg | 7.1 | any | works | 5 s of 1280x720 `testsrc2` plus a sine, to H.264 (`veryfast`) and AAC: 0.7 s |
| mpv | 0.40 | `--vulkan` | issue (guest) | Plays the H.264 file to the end with `--vo=gpu` (OpenGL, virgl) and `--vo=gpu --gpu-api=vulkan` (Venus), then segfaults on exit. It does the same with `LIBGL_ALWAYS_SOFTWARE=1` (llvmpipe), so not notvm's; `--vo=x11` exits cleanly |
| VLC | 3.0 | `--vulkan` | works | `cvlc --play-and-exit`: plays the 5 s file in 5.3 s. It logs that VA-API and VDPAU are absent (no video decoding on the GPU in the guest) |
| Python, NumPy | 3.13, 2.2 | any | works | 1000x1000 matrix product: 0.3 s (6.7 GFLOPS). Debian picked its reference BLAS (`--no-install-recommends`); install `libopenblas0` for real speed |
| gcc, make | 14.2 | any | works | `git clone` and `make -j2` of Lua 5.5: 2.5 s |
| Rust, Cargo | 1.85 | any | works | a new crate depending on `rand` 0.8, fetched from crates.io and built (debug): 19.5 s |
| Podman | 5.4.2 | any | works | `podman run --rm docker.io/library/hello-world`, pulled from Docker Hub: 20.5 s, prints "Hello from Docker!" |
| x86_64 programs (box64) | 0.3.4 | any | issue | `notvm guest x86-setup --yes`: 19 s. Debian's amd64 `hello` and ripgrep run (80 ms for a search of /usr/share/doc); amd64 xz runs at about half native speed with `BOX64_EMULATED_LIBS=liblzma.so.5`, aborts without; amd64 jq does not start (box64's libm lacks symbols). See [x86-programs.md](x86-programs.md) |
| Firefox ESR | 153.9 | any / `--vulkan` | works | `--headless --screenshot` of https://www.debian.org/: 7.9 s, a correct page. On the guest's display (`--kiosk`), a WebGL 2 page draws |
| Chromium | 156 | any | works | `--headless --screenshot` of the same page at 1280x800: 12.9 s. Logs D-Bus errors (no session bus over ssh), harmless |
| Blender | 4.3.2 | `--vulkan` | issue | Opens and works with the guest's software OpenGL: `LIBGL_ALWAYS_SOFTWARE=1 blender` (llvmpipe, OpenGL 4.5, slow viewport). On the GPU it cannot: Blender 4 needs OpenGL 4.3 with storage buffers, and macOS's OpenGL 4.1 has none (`MESA_GL_VERSION_OVERRIDE=4.3` gets past the version check, then Blender quits: "0 SSBO binding locations"); its Vulkan backend refuses Venus, which has no geometry shaders. `blender -b` (no display) runs: 1.4 s. **On the GPU via Zink:** with Mesa 26.1's Zink over Venus and `MESA_GL_VERSION_OVERRIDE=4.3`, Blender opens on the Mac's GPU and EEVEE renders the default scene in about 12 s (30.5 s on llvmpipe); the viewport works in Solid, Material Preview and Wireframe (also with X-ray). Solid with X-ray aborts on the selected object's outline (an adjacency draw without the geometryShader feature, which Metal cannot do); with Overlays > "Outline Selected" off it works, and with the opt-in patched Zink (`scripts/build-zink-guest.sh`) it no longer aborts but draws every edge as the outline. With the opt-in patched KosmicKrisp on the Mac (geometry shaders emulated with compute, `scripts/build-kosmickrisp.sh`, then `VK_DRIVER_FILES=<its folder>`) the guest's `vulkaninfo` shows `geometryShader = true` and Solid + X-ray + Outline Selected draws only the silhouette. See [gl-on-angle.md](gl-on-angle.md) |
| glmark2 | 2023.01 | `--vulkan` | works | build, texture, phong and refract scenes off screen, 3 s each: score 1395 (1431 before patch 0012) |
| vkcube | 1.4.304 | `--vulkan` | works | 600 frames on Venus ("Virtio-GPU Venus (Apple M3 Max)"); about 280 FPS (MangoHud's log, 14 s) |
| vkmark | 2025.01 | `--vulkan` | works | the whole suite at 1280x720 scored 346, run while `apt` was busy in the guest; benchmarks.md has 947 on an idle machine, and 1465 with 1.0.0's faster path |
| SuperTuxKart | 1.4 | `--vulkan` | works | the lighthouse profile run: 118 FPS (30 s, 4 vCPUs) and 114 FPS (10 s, 2 vCPUs); it renders through OpenGL ES 3.0 |
| 0 A.D. | 0.27.0 | `--vulkan` | works | the recorded replay with its Vulkan renderer (`scripts/bench/game-bench.sh vulkan 0ad-vk 1`, 4 vCPUs): 57.5 FPS |
| OpenArena | 0.8.8 | `--vulkan` | works (started only) | starts in a window on an OpenGL 4.1 core context and draws its intro; not played |
| Luanti | 5.10 | `--vulkan` | works (started only) | main menu on OpenGL 4.1 (virgl); 17 FPS without focus, which is Luanti's own `fps_max_unfocused` cap |
| Godot | 4.8 | `--vulkan` | works | the whole workflow, see below: Forward+ 80 FPS and Mobile 104 FPS on Venus, Compatibility 76 FPS on virgl |
| Warzone 2100 | 4.5.5 | `--vulkan` | works (started only) | `/usr/games/warzone2100.real --gfxbackend=vulkan`: its 3D menu on "Vulkan 1.4.334 (Virtio-GPU Venus)", about 180 FPS. Debian's `warzone2100` wrapper runs it in bwrap, where it falls back to OpenGL, and fails outright when `XAUTHORITY` is unset (not notvm's) |
| SuperTux | 0.6.3 | `--vulkan` | works (started only) | menu on virgl. Was black until notvm allowed more than 4096 GPU resources at once (see below) |
| Neverball | 1.6 | `--vulkan` | works (started only) | menu on OpenGL 4.1 (virgl) |
| Extreme Tux Racer | 0.8.4 | `--vulkan` | works (started only) | player selection screen on virgl |
| X-Moto | 0.6.3 | `--vulkan` | works (started only) | profile screen on virgl |
| Hedgewars | 1.0.2 | `--vulkan` | works (started only) | its menu (Qt) |
| OpenTTD | 14.1 | `--vulkan` | works (started only) | starts and offers to download its free graphics set (not installed with `--no-install-recommends`) |
| Windows programs (Wine) | 10.0 | `--vulkan` | issue | see "Windows programs and DirectX" below |

### Games on Zink instead of virgl (opt-in, 20 December 2026)

Same lab machine, with `~/zink.sh` from [gl-on-angle.md](gl-on-angle.md) (Mesa 26.1.6 Zink over Venus,
`MESA_GL_VERSION_OVERRIDE=4.3`). One short run each, 2 vCPUs; virgl numbers from the same boot.

| App | virgl | Zink on Venus |
|---|---|---|
| glmark2 (build, texture, shading, bump, off screen, 2 s each) | score 862 | score 177 |
| SuperTuxKart 1.4 (lighthouse, `--profile-time=10`) | 114 FPS (OpenGL ES 3.0) | 62 FPS; it sees only OpenGL ES 2.0 ("OpenGL version is too old", its legacy renderer); `MESA_GLES_VERSION_OVERRIDE=3.2` gives 57 FPS |
| Luanti 5.10 | OpenGL 4.1 | starts, "Using renderer: OpenGL 4.3" |
| 0 A.D. 0.27 | works | the renderer starts (`InitRenderer`); not played |
| Xonotic | not in Debian 13 | not installable from the repos |

So Zink is the way for programs that need OpenGL 4.3, but for everything that runs on virgl, virgl is 2 to 5 times faster.

### What was fixed

- **OpenGL 3 and 4 in the guest** (`patches/virglrenderer/0012`). The guest used to get OpenGL 2.1 (compatibility) and
  no core profile at all, although virglrenderer had OpenGL 4.1 under it. The cause was multisampling: macOS has
  `GL_ARB_texture_storage` but not `GL_ARB_texture_storage_multisample`, and virglrenderer only tried
  `glTexStorage2DMultisample` for every format that takes `glTexStorage`, so it tried none of them, the guest saw
  `GL_MAX_SAMPLES = 1`, and Mesa, which needs 4 samples for OpenGL 3.0, stopped at 2.1. With the patch, `glxinfo -B`
  says `4.1 (Core Profile)` and `4.1 (Compatibility Profile)`, and `GL_MAX_SAMPLES` is 4. This matters for any program
  that asks for OpenGL 3.3 core (Godot, many newer games, Wine's `wined3d`). The app's bundled library has the patch
  once it is rebuilt with `scripts/build-virgl.sh`; Homebrew's does not.

- **Games with thousands of textures** (`crates/notvm-devices/src/virtio_gpu/accel.rs`). notvm let a guest hold
  4096 GPU resources at once, and answered "out of memory" past that. SuperTux keeps over 5,000 small textures, so
  the rest never existed on the Mac and its window stayed black (the log showed `GPU command 0x204 failed (0x1201)`,
  then virglrenderer's "Illegal resource"). The count is now 65,536; the 2 GiB total in bytes is unchanged and is what
  bounds the Mac's memory.

- **Godot's particles froze the window** (`patches/virglrenderer/0023`, `0025`) with the Compatibility renderer: "Unknown
  1282", then "Illegal command buffer". The host ended a transform feedback while another program was in use, which
  Apple's OpenGL refuses. A copy of what such a feedback wrote could also come too early.
- **Cool Retro Term lost letters** (`0026`), and before `0022` kept old ones for ever. Qt copies its cache of letters to
  a larger picture, and the guest drew from the new one before the copy was in it.
- **One program could stop the 3D of all** (`0024`): on Vulkan, by asking for the sync file of a semaphore nobody
  signals, or after its own device was lost. Now only that program loses its device.

### Not notvm's

- **Chromium's WebGPU over Vulkan** (`--enable-unsafe-webgpu --use-vulkan=native`, `--use-angle=vulkan`) loses its GPU
  process once and goes on without the Mac's GPU. Chromium asks for a semaphore of a kind (`OPAQUE_FD`) that Mesa's
  Venus says it doesn't have, the Mac's driver refuses it, and Venus doesn't tell Chromium.
- **GZDoom started straight into a map** (`+map map01`, `-warp 1`) is black on OpenGL, with Mesa's software drawing too.
  From its menu it is drawn right.
- **No NTP.** `systemd-timesyncd` in the guest never synchronised, but the Mac could not reach NTP servers on port 123
  either (this network blocks it). The guest's clock was 0.14 s behind the Mac's after 15 minutes, which is within the
  one second the RTC gives at boot.
- **Vulkan programs crash as they exit** (Godot): a worker thread jumps into Mesa 25.0's Venus driver after the
  Vulkan loader unloaded it. lavapipe exits cleanly, and so does Venus with the driver kept loaded:
  `LD_PRELOAD=/usr/lib/aarch64-linux-gnu/libvulkan_virtio.so`.
- **Downloads** ran at about 0.5 MB/s in the guest, the same as on the Mac at that moment.

## Godot

Godot 4.8's official arm64 build (`Godot_v4.8-stable_linux.arm64.zip` and the export templates, both checked against
Godot's SHA512-SUMS), with a small project made for the test: a lit, shadowed cube under a procedural sky, timed over
600 frames. Every step of a normal workflow worked:

- `--headless --import`
- running it with each renderer: Forward+ (Venus) 80 FPS, Mobile (Venus) 104 FPS, Compatibility (virgl, OpenGL 4.1)
  76 FPS, all drawing the same picture
- the editor (`-e`) on Venus, and Play from the editor
- `--headless --export-release "Linux"` with the official templates, and the exported game: 102 FPS on Venus

The only problem was the exit crash under "Not notvm's".

## Windows programs and DirectX

Short answer: not yet with Debian's packages ([directx-on-linux.md](directx-on-linux.md) has a patched DXVK under box64 drawing D3D9 and D3D11). Debian's Wine on arm64 runs only ARM64 Windows programs (x86 games need an emulator layer
that Debian does not package), and Direct3D 10 and 11 need what macOS's graphics lack.

- **Wine hangs at start on this Mac** until the guest boots with `arm64.nobti` on the kernel's command line. Debian's
  Wine 10 marks its `ntdll.so` as using Branch Target Identification, but `__wine_syscall_dispatcher` has no landing
  pad, so on a CPU with BTI (the M3 has it, and notvm passes it through) every call into it is an illegal instruction
  and `wineboot` spins on it. With `arm64.nobti` the prefix is made in 15 s. Not notvm's; any arm64 machine with BTI
  would do the same.
- **wined3d over OpenGL** (Wine's own Direct3D): a Direct3D 11 test program (an ARM64 build with llvm-mingw) gets a
  device, but only at feature level 9_3, because macOS's OpenGL 4.1 lacks what wined3d needs for 10_0 and later. Its
  shaders then failed in Wine itself ("Failed to parse DXBC" from shaders Wine's own compiler made).
- **wined3d over Vulkan** (`WINE_D3D_CONFIG=renderer=vulkan`) refuses Venus (`DXGI_ERROR_UNSUPPORTED`), and **DXVK**
  needs geometry shaders, which Venus does not have (KosmicKrisp, under it, has none, as Metal has none; an opt-in
  patched KosmicKrisp has them, emulated with compute, and DXVK has not been tried on it: [gl-on-angle.md](gl-on-angle.md)). Debian's
  DXVK package, built the old Winelib way, did not load into Wine 10 at all.

So older Direct3D 9-class programs built for ARM64 have a chance through wined3d; Direct3D 10/11 games do not, until
there are geometry shaders on Metal or an OpenGL past 4.1.

### Not tried

Blender Cycles on the GPU, long game runs and repeated benchmarks (kept out to keep the Mac cool and quiet), Xonotic, and
x86 Windows programs (FEX or box64 with Wine).

## How to reproduce

```sh
./build.sh
scripts/build-virgl.sh                       # virglrenderer with patches/virglrenderer, into build/virgl
NOTVM_BIN=target/release/notvm scripts/lab-vm.sh start --vulkan --cpus 2 --mem 4096
scripts/lab-vm.sh ssh 'sudo apt-get install -y --no-install-recommends firefox-esr chromium \
  libreoffice-writer-nogui gimp blender inkscape vlc mpv ffmpeg python3-numpy build-essential rustc cargo podman \
  luanti openarena imagemagick'
scripts/lab-vm.sh ssh 'DISPLAY=:0 glxinfo -B | grep -E "core profile version|^OpenGL version"'
scripts/lab-vm.sh ssh 'soffice --headless --convert-to pdf /etc/os-release --outdir /tmp'
scripts/lab-vm.sh ssh 'firefox-esr --headless --screenshot /tmp/ff.png https://www.debian.org/'
scripts/lab-vm.sh ssh 'podman run --rm docker.io/library/hello-world'
scripts/lab-vm.sh shot screen.png            # what the guest's display shows
scripts/lab-vm.sh stop
```

The other rows' commands are in the table. A clone of the lab disk (`cp -c ~/notvm-lab/lab.img <dir>/lab.img`, with
`NOTVM_LAB=<dir>` and its own `LAB_SSH_PORT`) keeps the pristine machine untouched.
