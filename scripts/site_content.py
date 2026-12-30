"""The words of the website's inner pages, for gen-site-pages.py. Every claim about notvm is from README.md or docs/
(the file is named in a comment where it is not obvious). Every claim about another product is from public
information and is worded to be checked on that product's own site."""
import json
import os

GH = 'https://github.com/ethandadev/notvm'
RELEASES = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'site-data', 'releases.json')))
# The one place that says the version is the top entry of releases.json; scripts/site-release.py writes it.
VERSION = RELEASES[0]['tag'].lstrip('v')
RELEASED = RELEASES[0]['date']
OLDEST = RELEASES[-1]['tag'].lstrip('v')

PAGES = {}


def table(head, rows, cls='facts'):
    return ('<div class="scroll" tabindex="0" role="region" aria-label="Table"><table class="%s"><thead><tr>%s</tr></thead><tbody>%s</tbody></table></div>' % (
        cls, ''.join('<th scope="col">%s</th>' % h for h in head),
        ''.join('<tr>' + ''.join(('<th scope="row">%s</th>' if i == 0 else '<td>%s</td>') % c for i, c in enumerate(r)) + '</tr>' for r in rows)))


def ul(items):
    return '<ul>' + ''.join('<li>%s</li>' % i for i in items) + '</ul>'


def code(s):
    return '<pre tabindex="0"><code>%s</code></pre>' % s


NEED = ('<p>You need a Mac with Apple silicon (an M1 or newer) running macOS 26. notvm is free and open source (MIT). '
        'Nothing has to be installed inside the system you run.</p>')
INSTALL_STEP = ('Install notvm', 'Open the download from <a href="' + GH + '/releases/latest" rel="noopener">the releases page</a> and drag notvm into Applications, '
                'or run <code>brew install --cask ethandadev/tap/notvm</code>. The first time you open it, a short welcome shows you around. '
                '<a href="/install/">More on installing</a>.')


def guide(slug, crumb, blurb, title, desc, h1, lead, steps, works, notyet, know, related, supply=None, extra=''):
    body = (NEED + '<h2>How to do it</h2><!--steps-->' + extra + '<h2>What works</h2>' + ul(works) +
            '<h2>What doesn\u2019t work, or hasn\u2019t been tried</h2>' + ul(notyet) + '<h2>Good to know</h2>' + ul(know))
    PAGES[slug] = dict(title=title, desc=desc, h1=h1, lead=lead, body=body, crumb=crumb, blurb=blurb, kind='howto',
                       steps=[INSTALL_STEP] + steps, related=related, supply=supply, crumbs=[('Guides', '/#guides')])


SHARED_TESTED = ('Tried on an M3 Max with macOS 26, headless, with 2 processors and 2 GB of memory, in December 2026 '
                 '(<a href="' + GH + '/blob/main/docs/command-line.md#systems-tried" rel="noopener">systems tried</a>).')

# ---------------------------------------------------------------- guides
guide('debian-on-mac', 'Debian on a Mac', 'Debian 13 for ARM, downloaded from inside the app.',
      'Run Debian on a Mac with Apple silicon | notvm',
      'How to run Debian (ARM) on an M-series Mac with notvm, a free virtual machine: the steps, what has been tried, and what has not.',
      'Run Debian on a Mac',
      'notvm runs Debian for ARM on a Mac with Apple silicon, in a virtual machine that reports itself as a laptop. The installer is downloaded '
      'from inside the app, and nothing is installed in Debian itself.',
      [('Choose Get an Installer', 'In notvm, choose <strong>Get an Installer</strong> and pick Debian. notvm shows how large the download is before it fetches anything.'),
       ('Answer the installer', 'The installer starts in the machine\u2019s window. Answer its questions there, as you would on a laptop.'),
       ('Start your Debian machine', 'When the installation finishes, start the machine again. Close it later and it can be suspended with everything still open.')],
      ['Debian 13.8\u2019s network installer was run to the end, installed to the disk, and the installed system booted, had a network and a disk, and rebooted. ' + SHARED_TESTED,
       'Debian 13 is the system notvm\u2019s own test machine runs (<a href="' + GH + '/blob/main/docs/lab-vm.md" rel="noopener">the lab machine</a>), so most of what the project has checked was checked in Debian first: suspend, snapshots, forking a running machine, the touchpad and USB drives among them.',
       'Programs tried in Debian 13 on 18 December 2026 with notvm 0.8.0 and a checkout of 0.9.0: LibreOffice converting a file to PDF, GIMP scripted from the command line, Inkscape, ImageMagick, ffmpeg, Python with NumPy, gcc and make, Rust and Cargo, Podman running a hello-world container, and headless Firefox ESR and Chromium taking a screenshot of a web page. These were short single runs, not benchmarks (<a href="/compatibility/">what works</a>).'],
      ['In an earlier Debian install, answered by a preseed file that left out recommended packages, the power button did nothing (<code>poweroff</code> worked). In a later install of 13.8 with the text installer, without a desktop, on a 1.1 test build, it worked.',
       'The recorded Debian installs were without a desktop. Programs with windows were tried in a Debian 13 machine (<a href="/compatibility/">what works</a>).',
       'Debian here is ARM only. Intel (x86) Debian does not run, though x86-64 programs can run slowly through <a href="/x86-programs-on-arm-linux/">box64</a>.'],
      ['<code>notvm ssh &lt;machine&gt;</code> logs in to a machine of the app, and the app\u2019s Ports row has a copy-able ssh command.',
       'The disk file only takes the space the guest has written. Debian trims freed space weekly by itself, so deleted data is given back to your Mac.',
       'From a source checkout, <code>./scripts/fetch-distro.py debian &amp;&amp; ./scripts/run-distro.sh debian</code> downloads the official arm64 cloud image, checks it against the published checksum and boots it (<a href="/command-line/">the command line</a>).'],
      ['install', 'ubuntu-on-apple-silicon', 'snapshots-and-suspend', 'compare', 'command-line'])

guide('ubuntu-on-apple-silicon', 'Ubuntu on Apple silicon', 'Ubuntu Server for ARM, from inside the app.',
      'Run Ubuntu on an Apple silicon Mac | notvm',
      'How to run Ubuntu Server (ARM) on a Mac with Apple silicon using notvm, a free virtual machine: steps, what has been tried, and the limits.',
      'Run Ubuntu on Apple silicon',
      'notvm runs Ubuntu Server for ARM on Macs with Apple silicon. You download the installer from inside the app and answer its questions in the machine\u2019s window.',
      [('Choose Get an Installer', 'In notvm, choose <strong>Get an Installer</strong> and pick Ubuntu Server. The app shows the size of the download first.'),
       ('Install Ubuntu', 'The installer starts in the machine\u2019s window. Answer its questions there.'),
       ('Start it', 'Start the finished machine. Use <code>notvm ssh</code> or the app\u2019s Ports row to log in over ssh.')],
      ['Ubuntu Server 26.10 was installed with its text installer, offline because its mirror was slow. With notvm 1.1.0 the network, sound, 3D, restart, power button, snapshot and suspend worked.',
       'Ubuntu 26.04.1\u2019s official arm64 cloud image booted, with a working network, disk and reboot, and the power button shut it down. ' + SHARED_TESTED,
       'Ubuntu is the one guest where the optional <a href="/x86-programs-on-arm-linux/">FEX-Emu</a> engine for x86 programs applies (<code>notvm guest x86-setup --engine fex</code>); box64 is the default engine for other Linux guests.',
       'Ubuntu trims freed disk space weekly, which gives deleted data back to your Mac.'],
      ['No Ubuntu desktop was tried.',
       'In a smaller window, Ubuntu Server 26.10\u2019s text console keeps its old size, so its last lines are cut off; probably the system\u2019s own doing.',
       'FEX-Emu was never run (there was no Ubuntu guest when the x86 notes were written), so its setup is written but untried.',
       'ARM only: an Intel (x86) Ubuntu will not run.'],
      ['Machines made by the app report a laptop\u2019s firmware and hardware names to Ubuntu; <a href="/realistic-hardware/">what they report, and what still shows</a>.',
       'Suspend a running Ubuntu machine and resume it later with everything still open; <a href="/snapshots-and-suspend/">how that works</a>.'],
      ['install', 'debian-on-mac', 'x86-programs-on-arm-linux', 'compare/utm', 'command-line'])

guide('fedora-on-apple-silicon', 'Fedora on an M-series Mac', 'Fedora Server for ARM, from inside the app.',
      'Run Fedora on an M-series Mac | notvm',
      'How to run Fedora Server (ARM) on a Mac with an M1 or newer chip using notvm, a free virtual machine: steps, results and limits.',
      'Run Fedora on an M-series Mac',
      'notvm runs Fedora Server for ARM on Macs with Apple silicon. The installer comes from inside the app and the machine starts in its own window.',
      [('Choose Get an Installer', 'In notvm, choose <strong>Get an Installer</strong> and pick Fedora Server. The size of the download is shown before it is fetched.'),
       ('Install', 'Answer the installer in the machine\u2019s window.'),
       ('Start it', 'Start the machine and log in, in its window or over ssh.')],
      ['Fedora KDE Plasma Desktop 45 was installed from its live desktop. With notvm 1.1.0, Plasma, Firefox, a change of screen size, network, sound, 3D, restart, the power button (it opens Plasma\u2019s shut-down screen and waits for you), snapshot and suspend were tried and it works. Vulkan and the microphone were not tried.',
       'Fedora 45\u2019s cloud image booted, with a working network and disk, a clean reboot, and a working power button. ' + SHARED_TESTED,
       'Snapshots, copies and templates work on any machine\u2019s disk, so you can snapshot a Fedora machine before an update and go back if it goes wrong (<a href="/snapshots-and-suspend/">snapshots and suspend</a>).'],
      ['The app downloads Fedora Server. Its installer ISO was not booted in the recorded tests, only the cloud image, and no desktop was tried on the server edition.',
       'ARM only. Intel (x86) Fedora does not run.'],
      ['Give the machine more of your Mac with the machine\u2019s settings, or choose which cores it uses and keep it on the efficiency cores while your Mac is on battery.'],
      ['install', 'debian-on-mac', 'snapshots-and-suspend', 'compare/parallels'])

guide('arch-linux-arm-on-mac', 'Arch Linux ARM on a Mac', 'Arch Linux ARM, with a KDE Plasma desktop.',
      'Run Arch Linux ARM on a Mac | notvm',
      'How to run Arch Linux ARM, with a KDE Plasma desktop, on a Mac with Apple silicon using notvm, a free virtual machine.',
      'Run Arch Linux ARM on a Mac',
      'Arch Linux ARM is the system notvm\u2019s desktop work was done on: KDE Plasma ran in a window, with sound, and the 3D graphics benchmarks were measured in it.',
      [('Choose Get an Installer', 'In notvm, choose <strong>Get an Installer</strong> and pick Arch Linux ARM. It uses the installer of <a href="https://archboot.com/" rel="noopener">Archboot</a>, a community project, and shows the size of the download before fetching it.'),
       ('Install', 'The installer starts in the machine\u2019s window. Answer its questions there.'),
       ('Start it', 'Start the machine. For 3D graphics, see <a href="/3d-graphics/">3D graphics</a>; it is experimental and off by default.')],
      ['The project\u2019s own GPT Arch disk boots through UEFI with systemd-boot, and a KDE Plasma desktop ran on it (the screenshot on the <a href="/">home page</a> is Arch Linux with KDE Plasma).',
       'For Vulkan (experimental, Linux only) the guest needs Mesa\u2019s driver; on Arch it is installed with <code>pacman -S vulkan-virtio</code>.',
       'The graphics benchmarks on <a href="/3d-graphics/">the 3D page</a> were measured in Arch Linux ARM (Mesa 26.3, kernel 7.3.8).'],
      ['The app installs from Archboot\u2019s installer, a community project that is not part of notvm. The recorded tests booted a disk image made by the project\u2019s scripts, not an Archboot installation.',
       'ARM only. Intel (x86) Arch does not run.'],
      ['From a source checkout, <code>./scripts/fetch-arch.sh &amp;&amp; ./scripts/make-arch-disk.sh</code> makes the test image in about 45 seconds; its login is root, with the password root, so change it before putting it on a network.',
       'A machine\u2019s clipboard and shared folders have a small optional script for copying text between the Mac and the guest (<a href="' + GH + '/blob/main/docs/sharing.md" rel="noopener">sharing</a>).'],
      ['install', '3d-graphics', 'debian-on-mac', 'realistic-hardware'])

guide('alpine-linux-on-mac', 'Alpine Linux on a Mac', 'Alpine, a small ARM Linux, from the app\u2019s installer list.',
      'Run Alpine Linux on a Mac with Apple silicon | notvm',
      'How to run Alpine Linux (ARM) on a Mac with Apple silicon using notvm, a free virtual machine, and what the project has and has not tested.',
      'Run Alpine Linux on a Mac',
      'Alpine is one of the systems in notvm\u2019s Get an Installer list. It is a small Linux, so it suits a machine that only has to do one job.',
      [('Choose Get an Installer', 'In notvm, choose <strong>Get an Installer</strong> and pick Alpine. The app shows the size of the download before fetching it.'),
       ('Install', 'The installer starts in the machine\u2019s window. Answer its questions there.'),
       ('Start it', 'Start the machine, then log in in its window or over ssh.')],
      ['Alpine Linux 3.25.1 was installed with <code>setup-alpine</code> and Xfce added (installed with notvm 1.0.0, tried with a 1.1 test build): a change of screen size, network, 3D, restart, power button, snapshot and suspend worked.',
       'It is in the app\u2019s installer list and downloads from inside the app.',
       'Anything notvm does for every machine applies to an Alpine machine too: suspend and resume, snapshots, copies, export as one <code>.notvm</code> file, network limits and choosing which cores it uses.'],
      ['Playing and recording sound, and Vulkan, were not tried (<a href="/compatibility/">what works</a>).',
       'Alpine\u2019s <code>virt</code> kernel has no driver for the sound card; the <code>lts</code> kernel sees it.',
       'After a change of screen size, Xfce needs <code>xrandr --output Virtual-1 --auto</code>.',
       'ARM only. Intel (x86) Alpine does not run.'],
      ['A small system is quick to download and start, but how quick has not been measured here.'],
      ['install', 'debian-on-mac', 'freebsd-openbsd-on-apple-silicon', 'networking'])

guide('freebsd-openbsd-on-apple-silicon', 'FreeBSD and OpenBSD on Apple silicon', 'Both BSDs for ARM, with the extra step OpenBSD needs.',
      'Run FreeBSD and OpenBSD on Apple silicon | notvm',
      'How to run FreeBSD and OpenBSD (ARM) on a Mac with Apple silicon using notvm, a free virtual machine: steps, results, and the one setting OpenBSD needs.',
      'Run FreeBSD and OpenBSD on Apple silicon',
      'notvm runs FreeBSD and OpenBSD for ARM on Macs with Apple silicon. Both are in the app\u2019s Get an Installer list. Both were installed in testing.',
      [('Choose Get an Installer', 'In notvm, choose <strong>Get an Installer</strong> and pick FreeBSD or OpenBSD.'),
       ('Install', 'The installer starts in the machine\u2019s window. Answer its questions there. (OpenBSD has no ready-made image: it is installed from its miniroot or install image.)'),
       ('Start it', 'Start the finished machine. On a FreeBSD VM image, <code>root</code> has no password until you set one.')],
      ['FreeBSD 15.2, the minimal set, was installed with its text installer. On a 1.1 test build the network, sound, restart, power button, snapshot and suspend worked.',
       'OpenBSD 8.0 with its own desktop (xenodm, fvwm) was installed over the serial console. With notvm 1.1.0 the desktop with <code>--gpu</code>, network, sound, restart, power button, snapshot and suspend were tried. It works, with issues.',
       'FreeBSD 15.2\u2019s VM image booted with a working network, disk, reboot and power button. Its boot-only installer ISO also booted and got an address.',
       'OpenBSD 8.0\u2019s miniroot installer was installed to the disk, and the installed system booted, with a working network, disk, reboot and power button. ' + SHARED_TESTED],
      ['Install OpenBSD without the display adapter: with <code>--gpu</code> the installer takes no keys. The app makes OpenBSD machines without it; from the command line, leave <code>--gpu</code> out until OpenBSD is installed.',
       'OpenBSD does not follow a change of screen size while it runs; <code>--screen</code> at the start works. On a 16 GB disk its automatic layout filled <code>/usr</code>.',
       'FreeBSD\u2019s screen does not follow a change of size, and sound needs <code>kldload snd_hda</code>.',
       'OpenBSD\u2019s <code>fw_update</code> gave up fetching its file list at the first boots, because the server held the connection for 10 seconds after the file; other downloads worked.',
       'No desktop was tried on FreeBSD, nor the microphone.',
       'ARM only. x86 BSDs do not run.'],
      ['The serial console works either way for OpenBSD.'],
      ['install', 'debian-on-mac', 'networking', 'command-line'])

PAGES['windows-11-arm-on-mac'] = dict(
    title='Run Windows 11 ARM on a Mac | notvm',
    desc='How to run Windows 11 ARM on a Mac with Apple silicon using notvm, a free virtual machine: what you need to bring, what works, and what does not.',
    h1='Run Windows 11 ARM on a Mac',
    lead='notvm runs Windows 11 for ARM on Macs with Apple silicon. Windows installs with a TPM and Secure Boot and runs to the desktop. '
         'Little beyond that has been tested yet, and the page below says what.',
    crumb='Windows 11 ARM on a Mac', blurb='Windows 11 for ARM: bring your own installer and licence.', kind='howto', crumbs=[('Guides', '/#guides')],
    supply='A Windows 11 ARM installer and a Windows licence',
    steps=[INSTALL_STEP,
           ('Get a Windows 11 ARM installer', 'notvm does not provide Windows: you bring your own installer and licence. <strong>How to Get Windows 11\u2026</strong>, on the welcome\u2019s last step and in <strong>Get an Installer</strong>, walks you through Microsoft\u2019s download page.'),
           ('Create the machine and install', 'Make a Windows machine with the installer, start it, and go through Windows\u2019 own setup in the machine\u2019s window. notvm gives it a TPM 2.0 and Secure Boot, as a PC sold with Windows has.'),
           ('Start Windows', 'Windows runs to the desktop. Suspend it from the app and it comes back with everything still open.')],
    body=NEED + '<h2>How to do it</h2><!--steps-->' +
    '<h2>What works</h2>' + ul([
        'Windows 11 installs with TPM 2.0 and Secure Boot and runs to the desktop.',
        'Network, using a USB network adapter of the standard CDC-NCM class, which Windows 11 drives with its own drivers. Windows on ARM has no driver for the Intel network card, so notvm gives it the USB one (from the command line, <code>--nic usb</code>).',
        'Sound, an ACPI battery, a thermal zone and the lid.',
        'Suspend: a copy of a Windows 11 machine (6 processors, 8 GB, Secure Boot, USB network adapter) was suspended and resumed three times in a row at the sign-in screen; the same picture came back, the mouse and keyboard worked, and the network carried traffic after resuming.',
        'Snapshots restore the machine\u2019s TPM state and UEFI variables with the disk, so an encrypted Windows disk still unlocks.']) +
    '<h2>What doesn\u2019t work, or hasn\u2019t been tried</h2>' + ul([
        'What this page says works was seen on machines made by 0.9.0 or earlier. On a new machine made by 1.0.0, Windows\u2019 installer starts and sees its disk; nothing further was tried.',
        'Windows graphics are not accelerated. 3D (OpenGL and Vulkan) is experimental and for Linux only, because Microsoft and virtio-win ship no ARM64 driver for the virtual GPU. The research is in <a href="' + GH + '/blob/main/docs/windows-3d.md" rel="noopener">windows-3d.md</a>.',
        'None of the newer features (the touchpad, the fingerprint reader, the laptop profiles) has been tried on Windows, and neither has forking a running Windows machine.',
        'The optional clipboard helper has a PowerShell script for Windows; pasting pictures and some other conveniences are Linux only.',
        'The virtual gamepad is a plain HID gamepad: games that only speak XInput do not see it, and there is no rumble.',
        'Intel (x86) Windows does not run: guests are ARM only.',
        'Windows needs its own licence; notvm does not supply or activate one.']) +
    '<h2>Good to know</h2>' + ul([
        'A machine keeps the identity it was made with, so Windows\u2019 activation and a suspended machine see nothing change between starts.',
        'Keyboard layouts include Windows variants, such as <code>fr-windows</code> and <code>es-windows</code>.',
        'For choosing between virtual machines for Windows, see <a href="/compare/">notvm next to UTM, Parallels and VMware Fusion</a>.']),
    related=['install', 'compare', 'snapshots-and-suspend', '3d-graphics'])

# ---------------------------------------------------------------- features
PAGES['3d-graphics'] = dict(
    title='3D graphics in a Linux VM on a Mac: OpenGL and Vulkan | notvm',
    desc='What notvm\u2019s experimental 3D does on a Mac: OpenGL and Vulkan for Linux guests, the benchmark figures with their conditions, and the limits.',
    h1='3D graphics in a Linux virtual machine on a Mac',
    lead='notvm can give a Linux machine 3D graphics that run on your Mac\u2019s GPU. It is experimental and off by default. Here is what it does, '
         'what it measured, and what it cannot do.',
    crumb='3D graphics', blurb='OpenGL and Vulkan in Linux guests, with benchmark figures.', kind='article', crumbs=[('How it works', '/#guides')],
    body='<h2>What it is</h2>' + ul([
        'A virtual GPU (<code>--gpu</code>) draws on your Mac\u2019s GPU. OpenGL goes through virglrenderer, and Vulkan through Venus (experimental, off by default).',
        'Since 0.9.0 a Linux guest with 3D gets OpenGL 4.1 core, up from 2.1, so apps that need OpenGL 3.3 or newer start.',
        'It is for Linux guests only. Use it only with a machine you trust.']) +
    '<h2>What it cannot do</h2>' + ul([
        'Windows graphics are not accelerated: Microsoft and virtio-win ship no ARM64 driver for the virtual GPU (<a href="/windows-11-arm-on-mac/">Windows 11 ARM</a>).',
        'macOS\u2019s OpenGL stops at 4.1, so a program that needs more does not use the GPU. Blender 4 needs OpenGL 4.3 with storage buffers: it opens on the guest\u2019s software OpenGL (llvmpipe), where modelling and a small render worked and sculpting crashed it.',
        'Direct3D games have not been made to work. Two small Direct3D 9 and 11 test programs drew correctly, with a patched DXVK that is not part of notvm; <a href="' + GH + '/blob/main/docs/directx-on-linux.md" rel="noopener">the feasibility study</a> says what it would take.',
        'A running Vulkan program cannot be suspended.',
        'A guest can tell that 3D is a virtual device (<a href="/realistic-hardware/">what still shows</a>).']) +
    '<h2>Faster in 1.0.0</h2>'
    '<p>Measured on 20 December 2026, before the 1.0.0 release, on builds of the code that became it: the project\u2019s Debian 13 lab machine with 2 virtual CPUs and 4 GiB, 1280&times;720, headless, on an M3 Max with macOS 26. Medians of three runs, before and after one change each.</p>' +
    table(['Test (score)', 'How it ran', 'Before', 'After'], [
        ['glmark2 (OpenGL)', 'on the efficiency cores', '460', '1,049'],
        ['vkmark, mailbox mode (Vulkan)', 'normal priority', '907', '1,465']]) +
    '<p>For OpenGL, the Mac\u2019s GPU now waits for one context\u2019s drawing before the next, where the processor used to. glmark2 varies 10 to 15% between runs, so read it as a doubling; no speed-up is claimed at normal priority, where there is no full \u201cbefore\u201d. For Vulkan, the GPU draws a program\u2019s finished pictures from the memory they are already in. The two rows ran under different conditions and are not to be compared with each other. The faster Vulkan path was not measured with 0 A.D. or Blender, or in a window on the Mac.</p>'
    '<p>Also in 1.0.0, a guest can hold 65,536 3D resources, up from 4,096, so games with thousands of textures work, and a fault that could stop the guest\u2019s screen changing for good is fixed.</p>'
    '<h2>One change, scene by scene</h2>'
    '<p>Measured on 15 December 2026 on an M3 Max with macOS 26: 4 guest cores, 4 GiB, Arch Linux ARM (Mesa 26.3, kernel 7.3.8) booted through UEFI, headless, with OpenGL through virglrenderer. '
    'Each figure is the median of three rounds of three seconds in one boot, over two boots a build; differences under about 5% are noise. '
    'The scenes draw OpenGL ES 3 off screen at 1280&times;720. <em>Synced</em> waits for the GPU after every frame, as glmark2 and vkmark do, so it measures the round trip between guest and GPU. '
    '<em>Free</em> waits after every eighth frame.</p>'
    '<p>These are notvm\u2019s own before and after for one change (the thread that runs the guest\u2019s GPU commands now waits for the GPU\u2019s fence instead of polling). They are not a comparison with any other virtual machine.</p>' +
    table(['Scene (frames a second)', 'Before', 'After', 'Change'], [
        ['Clear, synced', '2,320', '2,710', '+17%'], ['5,000 triangles, synced', '1,240', '1,350', '+9%'],
        ['Fragment shader, synced', '1,225', '1,400', '+14%'], ['1 MiB texture upload, synced', '1,715', '1,885', '+10%'],
        ['Clear, free', '18,590', '21,490', '+16%'], ['5,000 triangles, free', '9,580', '10,280', '+7%'],
        ['Fragment shader, free', '9,520', '10,420', '+10%'], ['1 MiB texture upload, free', '4,960', '5,090', '+3%']]) +
    '<p>Mean of the two boots\u2019 medians, rounded to five. The Mac\u2019s own floor for a clear that waits for the GPU is about 0.32 ms, against about 0.37 ms for notvm now.</p>'
    '<h3>Compute, next to the Mac itself</h3><p>On battery, on the same M3 Max, with the same programs built with clang on both sides:</p>' +
    table(['', 'Mac', 'notvm', 'notvm as a share'], [['GPU compute (Vulkan)', '6,742 GFLOPS', '6,523 GFLOPS', '97%'],
                                                   ['GPU memory copy', '124 GB/s', '118 GB/s', '95%'],
                                                   ['GPU round trips, empty work', '12,300 /s', '5,600 /s', '46%']]) +
    '<p>Full tables and caveats: <a href="' + GH + '/blob/main/docs/benchmarks.md" rel="noopener">benchmarks.md</a> and <a href="' + GH + '#speed" rel="noopener">the README\u2019s speed section</a>.</p>'
    '<h2>Apps tried</h2><p>On 18 December 2026, with 0.8.0 and a checkout of 0.9.0 in a Debian 13 guest: glmark2 ran its scenes off screen, and Firefox drew a WebGL 2 page on the guest\u2019s display. On 19 December, with builds of the code that became 1.0.0, SuperTuxKart ran its benchmark at 114 to 118 frames a second, 0 A.D. a recorded replay at 57.5, and Godot 4.8 its editor and a small project. More games were only started, to their menus. These were short single runs; see <a href="/compatibility/">what works</a>.</p>',
    related=['realistic-hardware', 'arch-linux-arm-on-mac', 'windows-11-arm-on-mac', 'compare/parallels'])

PAGES['snapshots-and-suspend'] = dict(
    title='Suspend, snapshots and clones for a Mac VM | notvm',
    desc='How notvm suspends a running virtual machine and resumes it later, takes disk snapshots, forks machines and exports them: what is saved and what is lost.',
    h1='Suspend, snapshots and clones',
    lead='Close a running machine and come back to every window where you left it. Snapshot a disk before an update and go back if it goes wrong.',
    crumb='Snapshots and suspend', blurb='Suspend and resume, snapshots, forks, templates and export.', kind='article', crumbs=[('How it works', '/#guides')],
    body='<h2>Suspend and resume</h2>'
    '<p>Suspending holds every processor, stops the devices\u2019 own work and writes the machine\u2019s state, memory included, to a file next to its disk. The next start of the same machine loads it and carries on, open windows and all. '
    'Measured on an M3 Max, an idle machine resumes in 0.4 seconds and one using 2 GB in 1.2.</p>' + ul([
        'A machine resumes only with the shape it was suspended with (memory, processors, devices) and with a disk that has not changed since. Otherwise notvm says why and does not start; discarding the saved state boots it afresh.',
        'Network connections that were open are lost, as when a laptop sleeps for a long time.',
        'A running Vulkan program cannot be suspended, and disposable machines cannot either.',
        'Tried: a Linux kernel boot through two suspends in a row, a firmware boot with screen, sound and TPM (the KDE login screen came back pixel for pixel), and a Windows 11 copy suspended three times in a row at its sign-in screen.']) +
    '<h2>Snapshots</h2>'
    '<p>With a machine shut down, a snapshot of its disk is instant and takes space only as the two drift apart. From the command line:</p>' +
    code('notvm snapshot disk.img save before-update\nnotvm snapshot disk.img list      # or tree\nnotvm snapshot disk.img restore before-update\nnotvm snapshot disk.img delete before-update') +
    ul(['The UEFI variables, the TPM state and a hidden machine\u2019s identity are saved and restored with the disk, so an encrypted Windows disk still unlocks.',
        'Nothing is thrown away unasked: <code>restore</code> first keeps what was there as the snapshot <code>before-restore</code>.',
        'A snapshot is of a machine that is shut down. To put a running one away, suspend it. A second disk is not included.',
        'The app shows when each snapshot was made, as a list or a timeline.']) +
    '<h2>Copies, forks, templates and export</h2>' + ul([
        '<code>duplicate</code> makes a second machine like a shut-down one, just as quickly.',
        '<code>fork</code>, from the command line only for now, does the same for a suspended machine and takes its memory along, so both carry on from the same moment. A copy that carries the memory has the same identity and network address. <code>--new-identity</code> leaves the memory behind and gives the copy an identity of its own.',
        'Forking a running machine was tried with a Debian 13 guest without a screen: both carried on. Not with a screen, a shared folder or Windows.',
        'A machine can be kept as a template, run as a throwaway copy that is deleted when it powers off, or exported as one <code>.notvm</code> file to open on another Mac.',
        'An export takes the machine\u2019s hardware identity, its setup screen choices and a second disk that notvm keeps, and says beforehand what it cannot take.']) +
    '<p>Details: <a href="' + GH + '/blob/main/docs/suspend-plan.md" rel="noopener">suspend and resume</a> and <a href="' + GH + '/blob/main/docs/command-line.md#snapshots" rel="noopener">snapshots</a> in the docs.</p>',
    related=['command-line', 'windows-11-arm-on-mac', 'debian-on-mac', 'compare'])

PAGES['realistic-hardware'] = dict(
    title='A virtual machine that looks like a laptop: what it hides | notvm',
    desc='What notvm makes a guest see (a laptop\u2019s names, serial numbers, firmware and battery), what the scorecard still finds, and its failures, left in.',
    h1='A virtual machine that looks like a real laptop',
    lead='notvm tries to make the system inside take its machine for a laptop. It does not manage that completely, and the project publishes a scorecard with its failures left in.',
    crumb='Realistic hardware', blurb='What the guest sees, and what a detector still finds.', kind='article', crumbs=[('How it works', '/#guides')],
    body='<h2>What the guest sees</h2>' + ul([
        'A ThinkPad X1 Carbon by default, or a Dell XPS, HP EliteBook, ASUS Zenbook, Framework or any name you type, with an NVMe drive, an Intel network card and ordinary USB. The names are shown on the machine\u2019s Hardware tab and can be changed.',
        'Profiles of three real Arm laptops (Surface Laptop 7, ThinkPad T14s Gen 6 and Dell XPS 13 9345) whose firmware tables agree with each other and with the processor.',
        'Nothing installed inside: no guest tools and no agent.',
        'A counter that starts at zero when the machine is switched on, so it does not show how long your Mac has been up, and serial numbers, a UUID and a network address of its own, so it does not look like every other notvm.',
        'A firmware setup screen on F2, a battery and a thermal zone, and a trackpad as a touchpad.',
        'From the command line only, a fingerprint reader answered by Touch ID. The Touch ID prompt itself has not been tried.']) +
    '<h2>New in machines made with 1.0.0</h2>' + ul([
        'With 3D on and the default ThinkPad, OpenGL and Vulkan name an Intel Iris Xe GPU where they named the Mac\u2019s. The names the Arm laptop profiles give have not been read in a guest.',
        'The firmware tables describe the laptop\u2019s three caches, a battery and a boot status, soldered LPDDR5 memory and a processor with no socket. The battery is 57 Wh, with a model and serial number.',
        'The NVMe drive answers as a Samsung drive does in more places, and it and the USB controller have a PCI Express capability, as devices built into the processor do.']) +
    '<p>A machine made before 1.0.0 keeps the hardware it had, the Mac\u2019s GPU name included, so that Windows\u2019 activation and a suspended machine see nothing change.</p>'
    '<h2>What it does not hide</h2>' + ul([
        'With 3D, <code>virgl</code> and <code>Venus</code> stay in the graphics names, the virtual GPU keeps its PCI ID <code>1af4:1050</code>, and Vulkan lists a CPU-type device.',
        'Timing is never quite like real hardware, and the chip itself still identifies as Apple\u2019s. The network card and keyboard stay as they are.',
        'A desktop needs a display adapter that a machine can tell is virtual (virtio, PCI vendor 1af4); its ID cannot be disguised because the guest\u2019s stock driver finds it by that number. The shared folder and the memory balloon are virtio too.',
        'It is a best-effort target, not a guarantee. If you need a machine that cannot be told from real hardware, notvm is not that.']) +
    '<h2>The scorecard, failures included</h2>'
    '<p><code>notvm scorecard</code> runs the usual virtualization detectors inside a running Linux machine over ssh and prints PASS, FAIL and INFO with the evidence for each. '
    'On 26 December 2026, with the 41 checks it has now, a new machine on 1.0.0\u2019s engine had 25 PASS, 9 FAIL and 7 INFO, and one made before 1.0.0 had 20, 14 and 7.</p>'
    '<p>The table is older: notvm 0.8.0, run on 17 December 2026 on an M3 Max with macOS 26, in a Debian 13 guest with 4 virtual CPUs, with the 30 checks the script had then. The laptop profiles have not been rerun since.</p>' +
    table(['Machine', 'PASS', 'FAIL', 'INFO'], [['Default', '17', '6', '7'], ['<code>--stealth</code>', '17', '6', '7'], ['<code>--stealth --gpu</code>', '14', '9', '7'],
                                                ['Surface Laptop 7 profile', '20', '3', '7'], ['ThinkPad T14s Gen 6 profile', '20', '3', '7'], ['Dell XPS 13 9345 profile', '20', '3', '7']]) +
    '<p>In that run the default machine\u2019s failures were: the processor record says Apple M2 Max, which a check lists as a giveaway; the claimed ThinkPad X1 Carbon is an Intel laptop and no such Arm laptop exists; the core count does not fit the claimed machine; the kernel log mentions Apple; and the disk\u2019s model, serial and size do not match what its name says. '
    'The three laptop profiles fix the first ones and still fail the other three. Every row\u2019s evidence is in <a href="' + GH + '/blob/main/docs/scorecard.md" rel="noopener">the scorecard</a>; the longer list is in <a href="' + GH + '/blob/main/docs/stealth.md" rel="noopener">the stealth notes</a>.</p>'
    '<p>The checks were not tuned to pass, and nothing was changed to make a number better.</p>',
    related=['3d-graphics', 'command-line', 'windows-11-arm-on-mac', 'compare'])

PAGES['x86-programs-on-arm-linux'] = dict(
    title='Run x86 programs in an ARM Linux VM on a Mac (box64) | notvm',
    desc='notvm guests are ARM only, but x86-64 Linux programs can run in them through box64 or FEX: how to set it up, what ran, what did not, and how slow it is.',
    h1='x86 programs in an ARM Linux virtual machine',
    lead='notvm runs ARM systems only. An x86-64 Linux program can still run inside one, slowly and not every program, through a user-space emulator that translates it as it runs.',
    crumb='x86 programs', blurb='box64 and FEX-Emu in an ARM Linux guest: what worked.', kind='article', crumbs=[('How it works', '/#guides')],
    body='<h2>How</h2><p>One command installs <a href="https://github.com/ptitSeb/box64" rel="noopener">box64</a> in a running Linux machine over ssh and registers it with the kernel, so an x86-64 program then starts by its name like any other. Nothing is installed in a guest unless you run it and say yes.</p>' +
    code('notvm guest x86-setup --ssh lab@127.0.0.1:2222 -i ~/key       # says what it would do, then asks\nnotvm guest x86-setup --ssh lab@127.0.0.1:2222 --check    # run a built-in x86-64 test program\nnotvm guest x86-setup --ssh lab@127.0.0.1:2222 --remove   # take it off again') +
    ul(['box64 is the default engine, installed from the distribution\u2019s own signed packages: Debian 13 has box64 0.3.4 in main. If the guest\u2019s sources have no box64 the script stops and says so, rather than downloading one.',
        'FEX-Emu is the other engine, for Ubuntu guests only (<code>--engine fex --rootfs</code>). It was not run: there was no Ubuntu guest when this was written.',
        'The guest needs ssh with key login and passwordless sudo. It is the command line only for now; there is no button in the app.']) +
    '<h2>What ran</h2><p>Tried on 18 December 2026 with notvm 0.8.0 and box64 0.3.4, in a Debian 13 guest with 2 virtual CPUs and 4 GiB on an M3 Max. Single runs, not benchmarks, and not rerun with newer versions.</p>' +
    table(['Program', 'Result', 'Timing'], [
        ['The setup itself', 'works', '19 s the first time (apt over the network)'],
        ['GNU hello 2.10 (amd64 package)', 'works', '6 ms'],
        ['ripgrep 14.1.1 (amd64)', 'works', '80 ms for a search of /usr/share/doc and /usr/share/man'],
        ['xz 5.8.1 (amd64)', 'works with <code>BOX64_EMULATED_LIBS=liblzma.so.5</code>; aborts without', '18.9 s against 9.8 s for the guest\u2019s own ARM xz: about half the speed'],
        ['jq 1.7.1 (amd64)', 'does not work with box64 0.3.4', 'box64\u2019s libm wrapper lacks functions jq\u2019s library uses; a newer box64 may have them']]) +
    '<h2>Not tried</h2>' + ul(['FEX-Emu at all.', 'Programs with a window and Wine. Steam was only started: its 32-bit starter program runs under box64, then stops, and no window was seen.', 'A guest with 16 KiB pages (box64 and FEX are built for 4 KiB).']) +
    '<p>Full notes: <a href="' + GH + '/blob/main/docs/x86-programs.md" rel="noopener">x86-programs.md</a>. For whole x86 systems you want an emulator: see <a href="/compare/utm/">notvm next to UTM</a>.</p>',
    related=['debian-on-mac', 'ubuntu-on-apple-silicon', 'compare/utm', 'command-line'])

PAGES['networking'] = dict(
    title='Mac VM networking: port forwarding, bridged, host-only | notvm',
    desc='How a notvm machine gets its network: NAT with port forwarding and IPv6, host-only, bridged through vmnet, and private networks between machines.',
    h1='Networking and port forwarding',
    lead='A notvm machine has its own network by default, and the options below change it: forward a port in, keep it off the internet, put it on your own network, or join machines together.',
    crumb='Networking', blurb='NAT, port forwarding, IPv6, host-only, bridged and private networks.', kind='article', crumbs=[('How it works', '/#guides')],
    body='<h2>The default network</h2>' + ul([
        'The machine sits behind notvm\u2019s NAT and reaches the internet through your Mac. Its address is its own, made for each machine.',
        'A port forward opens a port on your Mac\u2019s loopback address to a port in the machine, for example <code>--forward 2222:22</code> for ssh; <code>notvm ctl &lt;disk&gt; forward 8080:80</code> opens one while it runs. The app has a Ports row with a copy-able ssh command, and <code>notvm ssh &lt;machine&gt;</code> logs in.',
        'IPv6 works: the machine makes its own IPv6 address and, if your Mac has IPv6, goes out through it. A machine cannot reach your Mac\u2019s own services, except, over IPv4, the ones you name with <code>--host-port</code>.',
        'You can cap a machine\u2019s network speed, and <code>--pcap</code> records everything it sends and receives for Wireshark. The capture holds whatever the guest sent, passwords of unencrypted services included.']) +
    '<h2>Other networks</h2><p>The first three are chosen on the command line only for now; the app has no switch for them.</p>' + ul([
        '<strong>Host-only</strong> (<code>--host-only</code>): nothing beyond your Mac. No traffic goes to the internet or your local network, and no names are looked up. Tried with a Debian 13 guest that could not get out even with a default route added by hand.',
        '<strong>Bridged</strong> (<code>--bridge en0</code>): the machine asks your router for an address and appears on your network as another machine. It uses Apple\u2019s vmnet and needs <code>sudo</code>; it has not been run against a real network.',
        '<strong>Between machines</strong> (<code>--vm-network &lt;directory&gt;</code>): machines started with the same directory share a private network, with no internet and no Mac. Tried between two Debian 13 guests with ping, TCP and UDP over IPv4 and IPv6.',
        '<strong>No network at all</strong> (<code>--no-net</code>, also in the app), for a machine that should be on its own.',
        'macOS machines do not have host-only networking.']) +
    '<h2>Limits</h2>' + ul(['notvm cannot take over your Mac\u2019s built-in Wi-Fi or Bluetooth: macOS does not allow it, so the machine shares your Mac\u2019s connection. A USB device can be handed to a machine, which then controls it itself.',
                            'Windows has no driver for the Intel network card, so a Windows machine uses a USB network adapter that Windows drives itself.']) +
    '<p>More in <a href="' + GH + '/blob/main/docs/command-line.md#network" rel="noopener">the network section of the command-line docs</a>.</p>',
    related=['command-line', 'debian-on-mac', 'windows-11-arm-on-mac', 'freebsd-openbsd-on-apple-silicon'])

PAGES['command-line'] = dict(
    title='notvm command line: run, ctl, snapshot, ssh and scorecard | notvm',
    desc='What the notvm command can do from a terminal: start machines, control them while they run, snapshot, fork, record the screen, ssh in and run the scorecard.',
    h1='The notvm command line',
    lead='Everything the app does, and more, from a terminal. Installing with Homebrew puts the <code>notvm</code> command on your path.',
    crumb='Command line', blurb='Start, control, snapshot and script machines.', kind='article', crumbs=[('How it works', '/#guides')],
    body='<h2>The common commands</h2>' + code(
        'notvm run Debian                        # a machine of the app, by its name\nnotvm run windows.toml                  # or from an options file\nnotvm ps                                # the machines that are running\n'
        'notvm ssh Debian                        # log in to a machine of the app\nnotvm ctl disk.img shutdown             # press its power button (also: status, stop)\n'
        'notvm ctl disk.img suspend              # save it to the disk and end the process\nnotvm ctl disk.img forward 8080:80      # open a port while it runs\n'
        'notvm ctl disk.img record out.mp4 --sound   # write the screen to an MP4\nnotvm snapshot disk.img save before-update\nnotvm scorecard                         # what a virtualization detector still sees\n'
        'notvm guest x86-setup --check           # x86 programs in a Linux guest\nnotvm report Debian                     # gather a report for a bug, to look through and attach yourself') +
    '<h2>An options file</h2><p>A machine\u2019s options can be kept in a file, one <code>name = value</code> a line:</p>' +
    code('# windows.toml\nfirmware = "artifacts/notvm-efi.fd"\ndisk = "artifacts/win11.img"\ncpus = 6\nmem = 8192\nsecure-boot = true\nwindow = true\nforward = ["2222:22"]') +
    '<h2>What it covers</h2>' + ul([
        'Starting and stopping machines, a screen, keyboard layouts, immersive mode, sound, microphone and camera, shared folders, clipboard and printing.',
        'Networking: forwards, and every other kind of network (<a href="/networking/">networking</a>).',
        'Disks: images made by other programs (qcow2, VMDK, raw), flushes and snapshots (<a href="/snapshots-and-suspend/">snapshots and suspend</a>).',
        'USB devices, and the trackpad as a touchpad.',
        'Time: start a machine at a chosen date, or block time servers.',
        'Which systems were tried, and how each went: <a href="/compatibility/">what works</a>.']) +
    '<h2>Only here, for now</h2><p>The app has no button for these yet:</p>' + ul([
        '<a href="' + GH + '/blob/main/docs/encryption.md" rel="noopener">Encrypted disks</a> (AES-256-XTS under a password). Such a machine cannot be suspended or forked.',
        'A <a href="/snapshots-and-suspend/">fork</a> of a machine, even a running one.',
        '<a href="/networking/">A private network</a> between machines, one with nothing beyond your Mac, or a place on your own network.',
        'A game controller, a serial port, and disk images plugged in while the machine runs.',
        'A <a href="' + GH + '/blob/main/docs/fingerprint.md" rel="noopener">fingerprint reader</a> answered by Touch ID. The Touch ID prompt itself has not been tried.',
        '<a href="/x86-programs-on-arm-linux/">x86-64 programs</a> in a Linux machine, and the <a href="/realistic-hardware/">scorecard</a>.']) +
    '<p>The full reference is <a href="' + GH + '/blob/main/docs/command-line.md" rel="noopener">docs/command-line.md</a>, and building from source is in <a href="' + GH + '/blob/main/docs/developing.md" rel="noopener">developing.md</a>.</p>',
    related=['install', 'snapshots-and-suspend', 'networking', 'docs'])

# ---------------------------------------------------------------- compare
NOTE = ('<p class="fine">What this page says about notvm comes from the project\u2019s own README and docs. What it says about other products is public information as we understand it on 21 December 2026; '
        'check each product\u2019s own site before you decide, as prices, licences and features change.</p>')
NOTVM_LIMITS = ['ARM guests only: no Intel (x86) systems, and x86-64 programs only inside Linux, slowly.',
                'Windows 11 installs and runs to the desktop, and little beyond that has been tested; on a machine made by 1.0.0 only the start of the installer was tried. There is no Windows graphics acceleration.',
                'Experimental 3D, Linux only. No multiple monitors yet.',
                'It is new: the first release was on 12 December 2026, and the latest is ' + VERSION + '. It is one developer\u2019s project, written from scratch.',
                'It cannot hide completely that it is a virtual machine.']

PAGES['compare'] = dict(
    title='notvm vs UTM, Parallels, VMware Fusion: Mac VM comparison | notvm',
    desc='A fair comparison of notvm with UTM, Parallels Desktop, VMware Fusion and Apple\u2019s Virtualization framework for running Linux and Windows on Apple silicon.',
    h1='notvm next to UTM, Parallels and VMware Fusion',
    lead='Which virtual machine app for a Mac with Apple silicon? This is a fair look at where notvm fits, written from facts, with notvm\u2019s limits stated first.',
    crumb='Compare', blurb='notvm next to UTM, Parallels, VMware Fusion and Apple\u2019s framework.', kind='article',
    body='<h2>What notvm cannot do</h2>' + ul(NOTVM_LIMITS) + '<h2>At a glance</h2>' + table(
        ['', 'notvm', 'UTM', 'Parallels Desktop', 'VMware Fusion'], [
            ['Price and licence', 'Free, MIT', 'Free open source; a paid copy is also sold in the App Store', 'Commercial, paid', 'VMware (Broadcom); see its site for current terms'],
            ['Engine', 'Its own, written in Rust on Apple\u2019s Hypervisor.framework', 'QEMU, or Apple\u2019s Virtualization framework', 'Its own', 'Its own'],
            ['ARM Linux guests', 'Yes', 'Yes', 'Yes', 'Yes'],
            ['Windows 11 ARM', 'Installs and runs to the desktop; little else tested', 'Yes', 'Yes', 'Yes'],
            ['Intel (x86) guests', 'No', 'Yes, by emulation, slowly', 'No', 'No'],
            ['3D graphics', 'Linux only, experimental', 'Yes (virtio-gpu); see its site', 'Direct3D 11 and OpenGL, per Parallels', 'See its site'],
            ['Suspend, snapshots, clones', 'Yes', 'Yes', 'Yes', 'Yes'],
            ['Guest looks like a laptop', 'The aim, with a published scorecard of what still shows', 'Not a goal', 'Not a goal', 'Not a goal'],
            ['Nothing installed in the guest', 'Yes (optional small scripts)', 'Optional', 'Guest tools are the usual route', 'Guest tools are the usual route']]) +
    '<p>The cells for the other products are summaries and are not complete; each product\u2019s own page is the authority. Each comparison has a page of its own:</p>' +
    ul(['<a href="/compare/utm/">notvm and UTM</a>', '<a href="/compare/parallels/">notvm and Parallels Desktop</a>', '<a href="/compare/vmware-fusion/">notvm and VMware Fusion</a>',
        '<a href="/compare/apple-virtualization-framework/">notvm and Apple\u2019s Virtualization framework</a>']) +
    '<h2>When to choose which</h2>' + ul([
        'You need an Intel (x86) system, or another processor architecture: UTM emulates them, and notvm cannot.',
        'You want Windows with the most mature graphics and desktop integration: a commercial product such as Parallels or Fusion is the more tested route today.',
        'You want ARM Linux or BSD in a free, open-source app, with suspend and snapshots, and a guest that reports itself as a laptop: that is what notvm is for.']) + NOTE,
    related=['compare/utm', 'compare/parallels', 'compare/vmware-fusion', 'compare/apple-virtualization-framework', 'install'])

PAGES['compare/utm'] = dict(
    title='notvm vs UTM: a free Mac virtual machine comparison | notvm',
    desc='notvm and UTM compared fairly: both are free and open source. UTM also emulates x86 with QEMU; notvm is ARM only and aims to look like a laptop.',
    h1='notvm and UTM',
    lead='UTM is the established free virtual machine app for Macs. notvm is a newer, narrower one. Here is where they differ, and where UTM is the better choice.',
    crumb='notvm and UTM', blurb='Both free and open source; UTM emulates x86, notvm is ARM only.', kind='article', crumbs=[('Compare', '/compare/')],
    body='<h2>Where UTM is the better choice</h2>' + ul([
        'Intel (x86) systems and other architectures: UTM runs them by emulation with QEMU, slowly. notvm runs ARM guests only.',
        'Maturity: UTM has been used on these Macs far longer, and has Windows 3D driver work that notvm does not.',
        'More ways to start a machine, from virtualization to full emulation.']) +
    '<h2>Where notvm differs</h2>' + ul([
        'Engine: notvm is written from scratch in Rust on Apple\u2019s Hypervisor.framework, without QEMU or Virtualization.framework for its Linux and Windows machines.',
        'The guest\u2019s view: notvm\u2019s aim is a machine that takes itself for a real laptop, with laptop firmware, serial numbers of its own and a published scorecard (<a href="/realistic-hardware/">realistic hardware</a>).',
        'Nothing installed in the guest, suspend and resume with everything open, snapshots, templates and one-file export.']) +
    table(['', 'notvm', 'UTM'], [['Licence', 'MIT', 'Open source (see its site); a paid App Store copy also exists'],
                                 ['Engine', 'Hypervisor.framework, own VMM', 'QEMU, or Virtualization framework'],
                                 ['x86 guests', 'No', 'Yes, emulated'], ['Windows 11 ARM', 'Runs to the desktop; little else tried', 'Yes'],
                                 ['Windows 3D', 'No', 'See UTM\u2019s site'], ['Linux 3D', 'Experimental', 'See UTM\u2019s site']]) +
    '<h2>notvm\u2019s limits</h2>' + ul(NOTVM_LIMITS) + NOTE,
    related=['compare', 'x86-programs-on-arm-linux', 'windows-11-arm-on-mac', 'realistic-hardware'])

PAGES['compare/parallels'] = dict(
    title='notvm vs Parallels Desktop: a free alternative for Mac | notvm',
    desc='notvm compared fairly with Parallels Desktop: notvm is free, open source and ARM only; Parallels is a commercial product with more mature Windows support.',
    h1='notvm and Parallels Desktop',
    lead='Parallels Desktop is a commercial virtual machine product for the Mac. notvm is free and open source, and far younger. This page says what each is for.',
    crumb='notvm and Parallels', blurb='Free and open source against a commercial product.', kind='article', crumbs=[('Compare', '/compare/')],
    body='<h2>Where Parallels is the better choice</h2>' + ul([
        'Windows as a daily system: Parallels is a commercial product with years of work on Windows integration and graphics. notvm\u2019s Windows support is early and has no graphics acceleration.',
        'Support: a company stands behind it.']) +
    '<h2>Where notvm differs</h2>' + ul(['It is free and MIT licensed, with the source on GitHub.',
                                          'It is built for Linux and BSD guests first, with the guest reporting itself as a laptop (<a href="/realistic-hardware/">what it reports</a>).',
                                          'Nothing has to be installed in the guest.']) +
    table(['', 'notvm', 'Parallels Desktop'], [['Price', 'Free', 'Paid'], ['Source', 'Open (MIT)', 'Closed'],
                                               ['Windows 11 ARM', 'Runs to the desktop; little else tried', 'Yes'],
                                               ['3D', 'Linux only, experimental', 'Direct3D 11.1 and OpenGL 4.3, and no Direct3D 12, as Parallels says (noted in notvm\u2019s graphics plan, December 2026)'],
                                               ['x86 guests', 'No', 'No']]) +
    '<h2>notvm\u2019s limits</h2>' + ul(NOTVM_LIMITS) + NOTE,
    related=['compare', 'windows-11-arm-on-mac', '3d-graphics', 'compare/vmware-fusion'])

PAGES['compare/vmware-fusion'] = dict(
    title='notvm vs VMware Fusion: Mac virtual machine comparison | notvm',
    desc='notvm compared fairly with VMware Fusion on Apple silicon: free and open source and ARM only, against an established product with broader guest support.',
    h1='notvm and VMware Fusion',
    lead='VMware Fusion is VMware\u2019s virtual machine app for the Mac; notvm is a free, open-source one. A short, fair comparison.',
    crumb='notvm and VMware Fusion', blurb='An established product and a young free one.', kind='article', crumbs=[('Compare', '/compare/')],
    body='<h2>Where Fusion is the better choice</h2>' + ul([
        'You already use VMware in your work, or share machines with others who do.',
        'You want an established product for Windows and Linux guests. notvm\u2019s Windows support is early.']) +
    '<h2>Where notvm differs</h2>' + ul(['Free, MIT licensed and open source.', 'No guest tools: nothing is installed in the system inside.',
                                          'Aims at a guest that takes itself for a laptop (<a href="/realistic-hardware/">realistic hardware</a>).']) +
    '<h2>What they share</h2>' + ul(['Both run ARM guests on Apple silicon and neither runs Intel (x86) systems.',
                                      'notvm can copy in a disk from another program (qcow2, VMDK or a raw image dropped on its window). Images written by QEMU\u2019s <code>qemu-img</code> came across byte for byte; none from VMware or VirtualBox has been tried.']) +
    '<h2>notvm\u2019s limits</h2>' + ul(NOTVM_LIMITS) + '<p>VMware\u2019s licence terms have changed over the years, so check VMware\u2019s own page for what applies to you now.</p>' + NOTE,
    related=['compare', 'compare/parallels', 'compare/utm', 'windows-11-arm-on-mac'])

PAGES['compare/apple-virtualization-framework'] = dict(
    title='notvm vs Apple\u2019s Virtualization framework: benchmarks | notvm',
    desc='notvm\u2019s own engine next to Apple\u2019s Virtualization framework on the same Mac: the measured figures with their conditions, and what each can do.',
    h1='notvm and Apple\u2019s Virtualization framework',
    lead='Apple\u2019s Virtualization framework is a programming interface that several Mac virtual machine apps use. notvm\u2019s Linux and Windows machines do not: they run on Apple\u2019s lower-level Hypervisor.framework with notvm\u2019s own virtual machine monitor.',
    crumb='notvm and Apple\u2019s framework', blurb='The same Linux on the same Mac, measured.', kind='article', crumbs=[('Compare', '/compare/')],
    body='<h2>Measured</h2><p>The same Linux on the same Mac (M3 Max, 4 cores, 4 GiB, median of three runs), on 12 December 2026 with an early build of notvm. It has not been measured again on 1.0.0.</p>' + table(
        ['', 'notvm', 'Apple'], [['Start to login prompt', '6.9 s', '7.0 s'], ['SHA-256, one core', '2,916 MB/s', '2,949 MB/s'],
                                 ['AES-256-GCM, four cores', '28.0 GB/s', '27.8 GB/s'], ['Python loop', '1.28 s', '1.29 s'], ['2000 process starts', '0.47 s', '0.48 s'],
                                 ['Disk write, 1 GiB', '1.7 GB/s', '1.7 GB/s'], ['Disk read, 1 GiB', '8.2 GB/s', '6.0 GB/s'],
                                 ['4 KiB disk reads, one at a time', '118,000 /s', '23,000 /s'], ['4 KiB disk writes, each flushed', '1,700 /s', '6,700 /s']]) +
    '<p>The disk reads are of data the Mac already had in memory; reads from the drive itself are slower. The last row is slower on purpose: notvm puts a write barrier after each flushed write so a machine\u2019s files survive if the Mac crashes. The two products were not compared for graphics or on other Macs. Tables, caveats and the scripts are in <a href="' + GH + '#speed" rel="noopener">the README</a> and <a href="' + GH + '/blob/main/docs/benchmarks.md" rel="noopener">benchmarks.md</a>.</p>'
    '<h2>Where Apple\u2019s framework is the better choice</h2>' + ul([
        'macOS guests. notvm\u2019s own macOS machines use Apple\u2019s Virtualization framework themselves (not proven: no installation of macOS has finished in a test), so they lack notvm\u2019s snapshots, suspend, hardware names and USB passthrough.',
        'A framework you build your own app on, with Apple supporting it.']) +
    '<h2>Where notvm\u2019s own engine differs</h2>' + ul(['It chooses the virtual hardware: laptop firmware, an NVMe drive, serial numbers of its own, a firmware setup screen.',
                                                           'Suspend with memory saved, snapshots and export for its Linux and Windows machines, and forks from the command line.']) +
    '<h2>notvm\u2019s limits</h2>' + ul(NOTVM_LIMITS) + NOTE,
    related=['compare', 'compare/utm', '3d-graphics', 'realistic-hardware'])

# ---------------------------------------------------------------- install, docs, changelog
PAGES['install'] = dict(
    title='Install notvm on a Mac: download or Homebrew | notvm',
    desc='How to install notvm, a free virtual machine for Macs with Apple silicon: open the download and drag it to Applications, or use Homebrew. Requirements included.',
    h1='Install notvm',
    lead='notvm is a free Mac app. Open the download and drag it to Applications, or install it with Homebrew.',
    crumb='Install', blurb='The download, Homebrew, and the first run.', kind='howto',
    supply='A Mac with Apple silicon (M1 or newer) on macOS 26',
    steps=[('Download notvm', 'Get the latest <code>.dmg</code> from <a href="' + GH + '/releases/latest" rel="noopener">the releases page</a>. It is signed and notarized.'),
           ('Drag it into Applications', 'Open the download and drag notvm into the Applications folder. The first time you open it, a short welcome shows you around.'),
           ('Pick a system', 'Choose <strong>Get an Installer</strong> and pick Debian, Ubuntu Server, Fedora Server, Alpine, Arch Linux ARM, FreeBSD or OpenBSD. notvm shows how large the download is before fetching it. For Windows 11 ARM you bring your own installer and licence.'),
           ('Press Start', 'The installer starts in the machine\u2019s window. Answer its questions there. Your new laptop is booting.')],
    body=NEED + '<h2>With Homebrew</h2><p>This installs the app and also puts the <code>notvm</code> command on your path:</p>' +
    code('brew install --cask ethandadev/tap/notvm') + '<h2>Requirements</h2>' + ul([
        'An M1 or newer Mac, running macOS 26.', 'Disk space for each system you run: the app shows the download\u2019s size and how much the Mac has free, and does not begin one that would not fit.',
        'An ARM64 installer. New Machine warns about an image whose name says it is built for Intel (amd64, x86_64 or x64); it does not block it.']) +
    '<h2>Steps</h2><!--steps-->' + '<h2>Updating</h2><p><strong>Check for Updates\u2026</strong>, in the notvm menu, asks for the newest release and offers to install it. notvm can also look once a day by itself: it asks you about that once, after the welcome, and <strong>Settings &#9656; General</strong> changes your answer. '
    'A check is one anonymous request to GitHub for the newest release, with nothing else sent. An update is installed only if it is signed by the same developer as your copy, notarized by Apple and newer, and not while a machine is running. If you installed notvm with Homebrew, updating from the app is fine.</p>'
    '<h2>Next</h2>' + ul(['<a href="/debian-on-mac/">Run Debian</a>, <a href="/ubuntu-on-apple-silicon/">Ubuntu</a>, <a href="/fedora-on-apple-silicon/">Fedora</a> or <a href="/windows-11-arm-on-mac/">Windows 11 ARM</a>',
                          '<a href="/command-line/">The command line</a>', '<a href="/changelog/">What changed in each release</a>']),
    related=['windows-11-arm-on-mac', 'debian-on-mac', 'command-line', 'compare'])

DOCS = [
    ('Start here', [('README.md', 'README', 'What notvm is, how to start, what it can do and what it cannot.'),
                    ('ROADMAP.md', 'Roadmap', 'What is planned and what comes first.'),
                    ('SUPPORT.md', 'Support', 'How to get help.'), ('SECURITY.md', 'Security policy', 'How to report a security problem privately.'),
                    ('CONTRIBUTING.md', 'Contributing', 'How to help with the project.'), ('NOTICE.md', 'Third-party notices', 'Licences of the libraries notvm bundles.')]),
    ('Using notvm', [('docs/command-line.md', 'Command line', 'Everything the app does, and more, from a terminal.'),
                     ('docs/app-extras.md', 'App extras', 'Small per-machine conveniences in the app, each off or invisible until used.'),
                     ('docs/immersive.md', 'Immersive mode', 'A machine takes a whole display and the whole keyboard.'),
                     ('docs/sharing.md', 'Sharing', 'Clipboard, files and printing between the Mac and a machine.'),
                     ('docs/touchpad.md', 'The trackpad as a touchpad', 'Scrolling, pinch and swipes in the guest.'),
                     ('docs/fingerprint.md', 'Touch ID as a fingerprint reader', 'The guest asks for a finger and the Mac asks for Touch ID. Command line only for now.'),
                     ('docs/encryption.md', 'Disk encryption', 'Keeping a machine\u2019s disk encrypted in notvm\u2019s own format. Command line only for now.'),
                     ('docs/sandbox.md', 'The sandbox', 'The macOS sandbox around a machine\u2019s process.'),
                     ('docs/setup-screen.md', 'The setup screen', 'The firmware setup screen shown when you press F2.'),
                     ('docs/suspend-plan.md', 'Suspend and resume', 'How a running machine is saved and what can be suspended.'),
                     ('docs/compatibility.md', 'What works', 'Systems, apps and games tried, with results and caveats.')]),
    ('Looking like a laptop', [('docs/stealth.md', 'Stealth notes', 'How the guest is made to look like a real arm64 machine, and what still shows.'),
                               ('docs/scorecard.md', 'The scorecard', 'Virtualization detectors run against a machine, failures left in.'),
                               ('docs/firmware.md', 'UEFI firmware', 'The firmware notvm boots guests with.')]),
    ('Graphics', [('docs/benchmarks.md', 'Graphics benchmarks', 'What changes to the graphics path did, with conditions.'),
                  ('docs/graphics-plan.md', 'Graphics plan', 'The order graphics work is planned in.'),
                  ('docs/vulkan-plan.md', 'Vulkan in the guest', 'The plan and the current status of Vulkan.'),
                  ('docs/gl-on-angle.md', 'OpenGL past 4.1', 'A spike on newer OpenGL in a Linux guest.'),
                  ('docs/windows-3d.md', 'Windows 3D and DirectX', 'What it would take to get 3D in Windows guests (research).'),
                  ('docs/directx-on-linux.md', 'DirectX on a Linux guest', 'Whether Direct3D games could run in a Linux guest (a feasibility study).'),
                  ('docs/monitors-plan.md', 'Multiple monitors', 'What it needs (not done).')]),
    ('x86 and other systems', [('docs/x86-programs.md', 'x86 programs in an ARM guest', 'Running x86-64 Linux programs through box64 or FEX-Emu.')]),
    ('How it is built', [('docs/architecture.md', 'Architecture', 'How notvm is put together, and the guest\u2019s memory map.'),
                         ('docs/status.md', 'Status', 'What has been built, stage by stage.'),
                         ('docs/developing.md', 'Developing', 'Building notvm from source.'),
                         ('docs/lab-vm.md', 'The lab machine', 'The Debian 13 machine notvm\u2019s tests use.'),
                         ('docs/security-review.md', 'Security review', 'The review of notvm and what came of its findings.')]),
]

PAGES['docs'] = dict(
    title='notvm documentation: every guide and reference page | notvm',
    desc='An index of notvm\u2019s documentation on GitHub: the command line, graphics, snapshots, stealth notes, benchmarks, security and how it is built.',
    h1='notvm documentation',
    lead='The project\u2019s docs live on GitHub, next to the code. This page lists every one with a line about what it covers.',
    crumb='Docs', blurb='Every documentation page, with a one-line summary.', kind='collection', body='', related=['install', 'command-line', 'changelog'])

PAGES['changelog'] = dict(
    title='notvm changelog: release notes for every version | notvm',
    desc='What changed in each notvm release, from ' + OLDEST + ' to ' + VERSION + ', with the release notes for each.',
    h1='notvm changelog',
    lead='The release notes for every published version of notvm, newest first. The latest release is ' + VERSION + '.',
    crumb='Changelog', blurb='Release notes for every version.', kind='web', body='', related=['install', 'docs'])

# ---------------------------------------------------------------- what works
# The list itself is made by scripts/gen-compat.py from docs/compat/ and docs/compatibility.md.
PAGES['compatibility'] = dict(
    title='What works in notvm: systems, programs and games tried | notvm',
    desc='Which systems, programs and games work in a notvm virtual machine on a Mac, which have issues or do not work, the version each was tried with, and what was not tried.',
    h1='What works in notvm',
    lead='The systems, programs and games that were tried, how each went, and with which version. What isn\u2019t listed wasn\u2019t tried.',
    crumb='What works', blurb='Systems, programs and games tried, with the result of each.', kind='web', body='', script='compat.js',
    published='2026-12-30', related=['install', 'debian-on-mac', '3d-graphics', 'docs'])

# ---------------------------------------------------------------- the film
# From the film itself. site/film.mp4 is an H.264 copy, since not every browser plays the app's HEVC one:
#   ffmpeg -i notvm-film.mp4 -c:v libx264 -preset veryslow -crf 26 -pix_fmt yuv420p -c:a aac -b:a 128k -movflags +faststart film.mp4
FILM = 'notvm in 53 seconds: a virtual machine for the Mac that thinks it\u2019s a laptop, from opening the lid to suspend, snapshots, immersive mode and speed.'
PAGES['film'] = dict(
    title='The notvm film: a virtual machine in 53 seconds | notvm',
    desc='Watch notvm in 53 seconds: Linux and Windows 11 on a Mac, in a virtual machine that thinks it is a laptop.',
    h1='The film',
    lead='A virtual machine that thinks it\u2019s a laptop, in 53 seconds. There is music and no speech.',
    crumb='Film', blurb='notvm in 53 seconds.', kind='web', cls=' film-page', published='2026-12-26',
    og=('/img/film.jpg', 'image/jpeg', 1280, 720, 'A laptop on black, under the words It just thinks it is.'),
    video={'name': 'The notvm film', 'description': FILM, 'thumbnailUrl': 'https://notvm.ethandadev.com/img/film.jpg', 'uploadDate': '2026-12-26T00:00:00Z',
           'duration': 'PT53S', 'contentUrl': 'https://notvm.ethandadev.com/film.mp4', 'inLanguage': 'en'},
    body='<div class="player"><video controls playsinline preload="none" poster="/img/film.webp" width="1920" height="1080" aria-label="The notvm film, 53 seconds">'
    '<source src="/film.mp4" type="video/mp4"><a href="/film.mp4">Download the film</a></video></div>',
    related=['install', 'realistic-hardware', 'snapshots-and-suspend', 'compare/apple-virtualization-framework'])

FAQ = [
    ('What is notvm?', 'notvm is a free, open-source virtual machine app for Macs with Apple silicon. It runs ARM Linux (Debian, Ubuntu, Fedora, Alpine and Arch Linux ARM), FreeBSD, OpenBSD and Windows 11 ARM, and tries to make the system inside believe it is running on a real laptop.'),
    ('Is notvm free?', 'Yes. notvm is free and open source under the MIT licence, and the source is on <a href="https://github.com/ethandadev/notvm" rel="noopener">GitHub</a>.'),
    ('Which Macs does it run on?', 'Any Mac with Apple silicon (an M1 or newer) on macOS 26.'),
    ('Can I run Windows 11 on a Mac with notvm?', 'Yes, Windows 11 for ARM. You bring your own Windows installer and licence. It installs with a TPM and Secure Boot and runs to the desktop; little beyond that has been tested, and on a machine made by 1.0.0 only the start of the installer was tried. Its graphics are not accelerated. <a href="/windows-11-arm-on-mac/">The Windows 11 ARM guide</a> has the details.'),
    ('Can notvm run Intel (x86) Windows or Linux?', 'No. Machines are ARM only. x86-64 Linux programs can run inside a Linux machine through box64, slowly and not all of them. <a href="/x86-programs-on-arm-linux/">What ran and what did not</a>.'),
    ('Which Linux systems can I run?', 'From inside the app you can download installers for Debian, Ubuntu Server, Fedora Server, Alpine, Arch Linux ARM, FreeBSD and OpenBSD. In testing, Debian, Ubuntu Server, Fedora KDE Plasma, Alpine, Kali, Void, NixOS, Chimera, Rocky Linux and Gentoo were installed, as were FreeBSD and OpenBSD, and Arch Linux ARM was used from a disk made by the project\u2019s scripts. See <a href="/compatibility/">what works</a> and the guides for <a href="/debian-on-mac/">Debian</a>, <a href="/ubuntu-on-apple-silicon/">Ubuntu</a>, <a href="/fedora-on-apple-silicon/">Fedora</a> and <a href="/arch-linux-arm-on-mac/">Arch</a>.'),
    ('Do I have to install anything inside the virtual machine?', 'No guest tools and no agent are needed. A small optional script lets you copy and paste text between the Mac and a machine, and you run it yourself if you want it.'),
    ('Is notvm an alternative to UTM, Parallels or VMware Fusion?', 'For ARM Linux and BSD guests it can be, and it is free. It cannot run Intel systems as UTM can, and its Windows support is far younger than the commercial products\u2019. <a href="/compare/">A fair comparison</a> states the limits.'),
    ('Does notvm hide completely that it is a virtual machine?', 'No. In Linux, <code>systemd-detect-virt</code> and <code>virt-what</code> find nothing, but a closer look does: of the 41 checks in notvm\u2019s own scorecard, a new machine passes 25 and fails 9, and 7 only inform. Timing gives it away too, and 3D is a virtual device by name. <a href="/realistic-hardware/">What it hides and what it does not</a>.'),
    ('How fast is it?', 'On an M3 Max with 4 cores and 4 GiB, the same Linux started to a login prompt in 6.9 seconds on notvm and 7.0 on Apple\u2019s Virtualization framework, and read a 1 GiB file that the Mac already had in memory at 8.2 GB/s against 6.0. That was measured on 12 December 2026 with an early build, not on 1.0.0. Flushed disk writes are slower on purpose (1,700 a second against 6,700), so files survive if the Mac crashes. <a href="/compare/apple-virtualization-framework/">All the numbers and conditions</a>.'),
    ('How do I install notvm?', 'Open the download from the <a href="https://github.com/ethandadev/notvm/releases/latest" rel="noopener">releases page</a> and drag notvm to Applications, or run <code>brew install --cask ethandadev/tap/notvm</code>. <a href="/install/">Install guide</a>.'),
    ('Can a virtual machine use my Mac\u2019s GPU?', 'Linux machines can have 3D graphics on your Mac\u2019s GPU through OpenGL and Vulkan. It is experimental and off by default, and there is no Windows graphics acceleration. <a href="/3d-graphics/">3D graphics, with benchmark figures</a>.'),
]


def GROUPS(rel=''):
    return [
        ('Guides', [('Debian', '/debian-on-mac/'), ('Ubuntu', '/ubuntu-on-apple-silicon/'), ('Fedora', '/fedora-on-apple-silicon/'), ('Arch Linux ARM', '/arch-linux-arm-on-mac/'),
                    ('Alpine', '/alpine-linux-on-mac/'), ('FreeBSD and OpenBSD', '/freebsd-openbsd-on-apple-silicon/'), ('Windows 11 ARM', '/windows-11-arm-on-mac/')]),
        ('How it works', [('3D graphics', '/3d-graphics/'), ('Snapshots and suspend', '/snapshots-and-suspend/'), ('Realistic hardware', '/realistic-hardware/'),
                          ('x86 programs', '/x86-programs-on-arm-linux/'), ('Networking', '/networking/'), ('Command line', '/command-line/')]),
        ('Compare', [('All comparisons', '/compare/'), ('notvm and UTM', '/compare/utm/'), ('notvm and Parallels', '/compare/parallels/'), ('notvm and VMware Fusion', '/compare/vmware-fusion/'),
                     ('notvm and Apple\u2019s framework', '/compare/apple-virtualization-framework/')]),
        ('Project', [('Install', '/install/'), ('What works', '/compatibility/'), ('The film', '/film.html'), ('Docs', '/docs/'), ('Changelog', '/changelog/'), ('Release feed', '/feed.xml'), ('Source on GitHub', GH), ('Releases', GH + '/releases')]),
    ]
