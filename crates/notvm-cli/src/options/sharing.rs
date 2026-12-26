//! What the Mac and the guest pass to each other over the network and folders: shares, the clipboard
//! helper and printing.

use super::{refuse, Args};

/// Take `k` if it is one of this group's options, reading its value with `val`.
pub(super) fn take(a: &mut Args, k: &str, val: &mut dyn FnMut() -> String) -> bool {
    match k {
        "--share" => a.share = Some((val(), false)),
        "--share-ro" => a.share = Some((val(), true)),
        "--share-quota" => a.share_quota = Some(mebibytes(&val()).unwrap_or_else(|| refuse(k))),
        "--share-file-max" => {
            a.share_file_max = mebibytes(&val()).map_or_else(|| refuse(k), |v| if v == 0 { u64::MAX } else { v })
        }
        "--helper" => a.helper = true,
        "--printing" => a.printing = true,
        "--print-on" => a.print_on = Some(val()),
        "--print-open" => a.print_open = true,
        "--web-share" => a.web_share = Some((val(), false)),
        "--web-share-ro" => a.web_share = Some((val(), true)),
        _ => return false,
    }
    true
}

/// A number of MiB as bytes, or `None` if it is not a number or too big to count in bytes.
pub(super) fn mebibytes(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok()?.checked_mul(1 << 20)
}
