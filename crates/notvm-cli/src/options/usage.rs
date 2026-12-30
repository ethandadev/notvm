//! The usage text, and what is said when it is asked for or an option is not understood.

use crate::{completions, control, guest, img, report, scorecard, snapshot, ssh};

pub(crate) const USAGE: &str = "usage: notvm --kernel <Image> [--initrd <file>] [--cmdline <str>] [--mem <MiB>] [--cpus <n>] [--disk <raw, .ndisk or .nenc image> [--disposable] [--discard-state] [--password-stdin | --password-keychain <account>]] [--second-disk <raw, .ndisk or .nenc image>] [--firmware <edk2.fd> [--nvram <file>] [--no-tpm] [--secure-boot]] [--no-net] [--nested] [--local-clock] [--clock <RFC 3339 date> [--clock-run running|frozen]] [--block-ntp] [--no-serial-console] [--serial-socket <path>] [--serial-device </dev/cu.name> [--serial-baud <rate>]] [--no-usb-display] [--fingerprint [--fingerprint-ctl-only]] [--net-down <Mbit/s>] [--net-up <Mbit/s>] [--background] [--cores any|performance|efficiency] [--battery-saver] [--gdb <port or socket path> [--gdb-wait]] [--nic intel|usb|virtio] [--pointer tablet|mouse|touchpad] [--guest-layout us|gb|de|fr|fr-windows|es|es-windows|jp] [--unicode-input ctrl-shift-u|off] [--forward <host port>:<guest port>]... [--host-port <port>]... [--host-only] [--vm-network <directory>] [--bridge <interface>] [--pcap <file>] [--no-usb] [--no-audio] [--microphone] [--camera] [--gamepad] [--gamepad-kind hid|xinput] [--light-sensor] [--fan-noise] [--share DIR | --share-ro DIR [--share-quota <MiB>] [--share-file-max <MiB>]] [--web-share DIR | --web-share-ro DIR] [--helper] [--printing [--print-on <printer>|default] [--print-open]] [--usb <vendor>:<product>|list]... [--usb-image <file>]... [--gpu [--monitors <1-4>]] [--balloon] [--screen <W>x<H> [--dpi <n>]] [--refresh <50-120>] [--screenshot <file.png>] [--window [--title <name>] [--fullscreen] [--immersive] [--immersive-display <name>] [--fill-notch] [--shortcuts immersive=ctrl+option+return,pause=ctrl+option+p,shutdown=ctrl+option+q] [--command-key super|control|alt|auto] [--command-as-control] [--keys-by-character]] [--timings] [--verbose] [--mac aa:bb:cc:dd:ee:ff] [--profile <file>] [--midr apple|profile] [--stealth] [--sandbox | --no-sandbox] [--setup-screen | --no-setup-screen]
       notvm run <machine file> [options]   or   notvm run <name of a machine in the app>
       notvm snapshot <disk> save|restore|delete|duplicate|fork|list|tree …
       notvm img create|convert|import|info|grow|passwd ...
       notvm ps
       notvm completions zsh|bash|fish
       notvm report [<machine or disk>] [options]
       notvm ssh [<user>@]<machine> [-- <ssh arguments>]
       notvm scorecard --ssh <user>@<host>[:<port>] | <disk> --user <name> [options]
       notvm guest x86-setup --ssh <user>@<host>[:<port>] | <disk> --user <name> [--engine box64|fex] [--yes]
       notvm --version
       notvm --help   or   notvm <command> --help
       notvm ctl <disk> status|address|ports|helper|memory|front-monitor|mute|volume|unplugged|shutdown|stop|pause|resume|suspend|fork|attach|detach|usb-stick|replug|pressure|immersive|on-top|live-screen|command-key|log|resize|type|key|click|doubleclick|rightclick|forward|send|move|push|screenshot|record|gamepad|touch|finger …";

/// Say which option was not understood. The line about it comes last, where the app looks for a reason.
pub(crate) fn refuse(option: &str) -> ! {
    eprintln!("{USAGE}");
    eprintln!("notvm: {option} is not an option, or what follows it is not something it takes");
    std::process::exit(2);
}

pub(crate) fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

/// The text to print when help is asked for: all of notvm's, or that of the command before it. Only right after the
/// command: further on, the word may be a machine's name or an argument for ssh.
pub(crate) fn help_for(arguments: &[String]) -> Option<&'static str> {
    let asks = |word: &str| matches!(word, "--help" | "-h");
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words[..] {
        ["help"] => Some(USAGE),
        [word, ..] if asks(word) => Some(USAGE),
        ["help", command] => usage_of(command),
        [command, word, ..] if asks(word) => usage_of(command),
        _ => None,
    }
}

fn usage_of(command: &str) -> Option<&'static str> {
    Some(match command {
        "snapshot" => snapshot::USAGE,
        "ctl" => control::USAGE,
        "img" => img::USAGE,
        "report" => report::USAGE,
        "scorecard" => scorecard::USAGE,
        "guest" => guest::USAGE,
        "ssh" => ssh::USAGE,
        "completions" => completions::USAGE,
        "run" | "ps" => USAGE,
        _ => return None,
    })
}
