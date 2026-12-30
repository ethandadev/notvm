# Disk encryption

A machine's disk can be kept encrypted, in notvm's own format, `.nenc`. The guest sees an ordinary drive; the file on
the Mac holds only ciphertext. This is about the disk file at rest: a stolen or copied file, a backup, a drive taken out
of a Mac. It is not protection against someone who can run programs as you while the machine runs.

## Using it

```sh
notvm img create --encrypt work.nenc --size 64        # a new, empty disk; asks for a password twice
notvm img import disk.img work.nenc                   # an encrypted copy; disk.img is left as it was
notvm img passwd work.nenc                            # change the password
notvm img info work.nenc
notvm --firmware <edk2.fd> --disk work.nenc --window  # asks for the password in the terminal
```

The disk in a copy imported this way is 500 GB to the guest, or the size of the disk it was copied from if that is
larger. The size is kept in the file, and `disk_bytes` of a profile does not change it. So a copy of a machine that the
app made with a smaller disk is 500 GB.

Tried with a Debian 13 guest on an imported disk: it boots, keeps what it writes across restarts, trims, and boots
with the new password after `img passwd`. It was suspended and resumed, forked while it ran, put back to a snapshot,
duplicated, converted to a new key, exported and imported, and sent suspended to another library on the same Mac, where
it carried on. notvm was killed eight times while the guest wrote files and UEFI variables, and nothing the guest had
been told was written was lost (cutting the Mac's own power was not tried). A search of the disk, its snapshot, the
variables, the TPM's state, the suspended memory and the export for text the guest held in each of them found none, and
found it in an unencrypted copy's disk, variables, TPM state and suspended memory. Windows, and a guest that unlocks its own disk with the TPM, have
not been tried.

A disk is encrypted because its name ends in `.nenc`, as a `.ndisk` is copy-on-write because of its name. Nothing is
ever encrypted in place, and no source is removed: after `import`, the plaintext disk is still there, and deleting it is
yours to decide. Deleting does not reliably erase what an SSD held, and APFS snapshots and Time Machine may keep it.
FileVault is what covers that.

`notvm img convert work.nenc plain.img` writes a plaintext copy, because you asked for one.

## In the app

New Machine has “Encrypt the disk” for a disk the app makes empty: with your own installer image, with one that notvm
downloads, or with none. For a downloaded one the password is held in memory until the disk is made. Starting
such a machine asks for the password. “Keep it in my Keychain” saves it there (service `notvm disk`, the machine's
number as the account) once it has opened the disk; without that it is kept nowhere. A saved password that does not
open the disk stays saved, as an older snapshot may need it, and another is asked for. A start with nobody to ask, from Shortcuts or with the app, needs a saved one. The app forgets a
saved password when its machine’s disk goes to the Trash, and the second disk’s when the machine is given another
second disk or none; a machine that is removed and its disks kept keeps both. “Change Disk
Password…” is in the machine's menu. The app hands the password to notvm on standard input, a line each, and refuses one that is not one
line or is longer than 1024 bytes. A script that writes there itself has to see to that: what is left after the last
password goes to the machine's console, as that is how input is piped to it on purpose. A pipe does not say which bytes
were written together, so notvm cannot tell the two apart.

A machine's second disk can be an encrypted one: chosen like any other, or made under Extras with “Make a new encrypted
64 GB second disk…”. Its password is asked for by the file's name and kept apart from the first disk's (the same
Keychain service, the machine's number and `.second` as the account). “Change Disk Password…” is for the first disk
only, and says which that is where the second one is encrypted too; `notvm img passwd` changes the second's.

## The password

It is never an argument or an environment variable, which other programs can read. It is taken from:

- the terminal, without echo (the default);
- `--password-stdin`: one line of standard input for each password needed, in the order old, new;
- `--password-keychain <account>`: the generic password of service `notvm disk` and that account in your Keychain,
  for the existing disk's password. Add it with `security add-generic-password -s "notvm disk" -a <account> -w`.

A new password has at least 8 characters. There is no recovery: a lost password is a lost disk.

The process you start reads the password, derives the key, and hands the key (not the password) to the process that
runs the machine through a pipe.

## Beside the disk

The UEFI variables (`<disk>.nvram`, or the `--nvram` file), the TPM's state (`<disk>.tpm`) and the memory of a
suspended machine (`<disk>.suspend`) hold secrets of the machine, and are encrypted and authenticated with keys made
from the disk's. So an encrypted disk's machine can be suspended and forked.

A machine made with 1.1 or older has its `.nvram` and `.tpm` sealed the first time it starts, after the password, and the
disk's header then says so. From then on a file in the clear in their place is refused: move it away to start with an
empty one. A `--nvram` file is sealed too, so do not give an encrypted disk a file that other machines use.
`--disposable` seals nothing. A suspended state is resumed only beside the variables and TPM it was saved with (with
`--nvram`, the variables are not checked).

**1.1 and older cannot run a machine whose files have been sealed**: they take the variables for damaged ones and write new
ones over them.

Each sealed file or state has its own 32-byte random salt. An AES-256 key for encryption and another key for
authentication are HMAC-SHA256 under the data key of a label, what the file is, and the salt. After the salt come
chunks of at most 1 MiB: a 4-byte length (the top bit set on the last chunk), the data under AES-256-CTR (NIST SP
800-38A, the chunk's number in the upper half of the counter), and HMAC-SHA256 of the chunk's number, the length and
the ciphertext. Nothing is used before its HMAC has been checked, and a file cut short lacks its last chunk.

| file | what |
| --- | --- |
| `.tpm` | `NOTVMSLD`, then the salt and chunks; written beside and renamed over |
| `.nvram` | the same with a write counter before the 1 MiB of flash, kept twice (at 0 and at 1088 KiB) and written in turn: a write that is cut off leaves the one before |
| `.fingerprint` | `NOTVMSLD`, then the salt and chunks, with keys of its own; written beside and renamed over. One that 1.5 or older left in the clear is read, and sealed at the next start |
| `.suspend` | `notvmsus`, version 8 (with 0x100, 0x200 or 0x400 added for newer hardware, and 0x800 by 1.6), then the salt and chunks around what an unencrypted disk's file holds, the number of monitors, and a digest of the variables and of the TPM's state; written beside and renamed over |

A disk that is not encrypted suspends to versions 4 to 7, with the same additions. Those and the older ones are still read, and are
refused beside an encrypted disk.

## A second disk

`--second-disk data.nenc` works too. Its password is asked for after the first disk's (with `--password-stdin`, the
next line; with `--password-keychain`, the same item). The variables, TPM and memory are sealed with the first
disk's key, so with an encrypted second disk and a first disk that is not encrypted, suspend and fork are refused. The
app says so where the disk is chosen.

## Cryptography

All of it is Apple's CommonCrypto. notvm computes no cipher and no hash of its own.

- **Data key**: 64 random bytes made with the disk (`CCRandomGenerateBytes`): two AES-256 keys, for AES-XTS.
- **Data**: AES-256-XTS (IEEE 1619), in 512-byte data units; the tweak is the sector's number on the guest's disk.
- **Password**: PBKDF2-HMAC-SHA512 with a random 32-byte salt and a round count measured on this Mac to take about a
  second, never less than 600,000. It gives 64 bytes, one block of SHA-512: the first 32 wrap the data key, the last 32
  authenticate the header.
- **Wrapped key**: AES key wrap (RFC 3394).
- **Header**: HMAC-SHA256 over every field, the wrapped key included.

XTS is the one call that is not public API: `CCCryptorEncryptDataBlock` with `kCCModeXTS` is exported by
libcommonCrypto and declared in Apple's `CommonCryptorSPI.h`. notvm checks a published test vector before it uses it,
and refuses to open the disk if the result differs.

## The file

| offset | what |
| --- | --- |
| 0 | header |
| 4096 | the same header again |
| 64 KiB | one bit for each 64 KiB cluster of the disk: whether it holds data |
| 8 MiB | cluster *n* at 8 MiB + *n* x 64 KiB; a hole where nothing was written |

A cluster without its bit reads as zeros. On APFS the file is as long as the whole disk from the start, or from the machine's
first write if notvm 1.1 or before made it: a write far past the end of a shorter one can fill the gap with zeros. That
length takes no room. The file stays sparse, and TRIM gives space back. Data is on the drive before
the bit that says so, as with `.ndisk`.

The header, little-endian: magic `NOTVMENC`; version (1); sector size (512); cluster size (65536); key derivation (1:
PBKDF2-HMAC-SHA512); rounds; flags (bit 0: what is beside the disk is sealed); disk size (8 bytes); salt (32); wrapped data key (72); HMAC (32).

Either copy of the header opens the disk, so that one damaged block does not lose it. A header that was changed fails
its HMAC, which cannot be told from a wrong password. A header asking for more than 20 million rounds (a second's worth on a Mac is a few
million) is refused with an error that says so, before any work is done.

## Changing the password

The data key stays; it is wrapped again with a new salt, and both headers are rewritten, one after the other. If the
power goes between the two, the disk opens with either password until a machine is next started on it with the new one,
which writes the first copy over the second (or until `passwd` is run again).

Whoever kept a copy of the old file (a backup, a snapshot, `notvm snapshot`) can open **that copy** with the old
password, and, having the data key from it, could read later versions of this disk too. After a password has leaked,
make a new disk with a new key: `notvm img convert work.nenc new.nenc`.

## What is not protected

Read this before relying on it.

- **A TPM that unlocks the guest.** A guest that unlocks its own disk with the TPM (BitLocker, or LUKS with a TPM)
  has given that key to whoever can run this machine, which takes the password of the disk here.
- **Files beside the disk that are not listed above**: `.identity`, `.setup`, snapshot names and the like.
- **A `.fingerprint` put in the clear.** The file holds the templates of the fingerprint reader of `--fingerprint`:
  the names and IDs that the system in the machine enrolled, which can include a user name, and no image of a finger.
  One found in the clear is still taken and sealed, as 1.5 and older wrote it so. Somebody who can write to the
  machine's folder can use that:
  - They can put templates of their own in place of yours, or add some. The reader then holds the entries they chose,
    under the names and IDs they chose, and names one of them as matched when Touch ID on this Mac (or `notvm ctl <disk>
    finger`) says yes. What a login in the machine makes of that depends on its system, which keeps its own record of
    who enrolled. We have not tried it.
  - They can take entries away, or damage the file, so that fingerprints have to be added again.
  They cannot get a match without that yes, and they learn no password of the disk from it.
  To close this, the disk's header would need a flag saying that the file has been sealed, as it has for the variables
  and the TPM's state. It has none yet, and old snapshots hold the file in the clear. A `.fingerprint` that cannot be
  read or unsealed does not stop the machine: it is put aside as `.fingerprint.unreadable`, and the fingerprints are
  to be added again.
- **Fingerprints after going back to 1.5.** 1.5 and older cannot read a sealed `.fingerprint` and start the machine with
  no fingerprints. The file is left alone until the system in the machine adds or removes one. 1.5 then writes its own
  list over it, in the clear: what was sealed is gone, and the new one lies unencrypted beside the disk until 1.6 or
  newer starts the machine and seals it.
- **Copies from before.** Variables and TPM state that 1.1 and older wrote in the clear are replaced by sealed ones, not erased
  from the drive, and backups and snapshots taken earlier still hold them.
- **Older copies put back.** Whoever can write to your files can put back an older `.nvram`, `.tpm` or `.fingerprint`
  of the same disk, sealed as it was: that rolls the variables or the TPM back, or brings back fingerprints that were
  taken out. A suspended machine notices, and does not resume.
  Someone who also has a copy of the disk's header from before its files were sealed can put that back, and then
  variables and a TPM state of their own choosing are accepted.
- **While it runs**, the data key and the guest's memory are in notvm's memory. macOS may swap it (its swap is
  encrypted). A program running as you with debugging rights can read it.
- **No authentication of the disk's data.** XTS does not notice changes. Someone who can write to the file can garble sectors, put
  back older contents of a sector, or clear bits of the cluster map so that parts read as zeros.
- **What shows**: the disk's size, which 64 KiB clusters are in use, and which changed between two copies.
- **Around the disk**: the shared folder, the clipboard, printing, screenshots, recordings, `--pcap` and the console
  are all outside it. The pictures the app takes by itself to show a machine's screen are not kept for one with an
  encrypted disk, first or second: each is deleted as soon as it has been read.

## Not supported

A `.nenc` disk cannot be a USB drive or the image under a `.ndisk`. In the app, a machine that is made from another
program's disk cannot be encrypted as it is made. `notvm img passwd` and `img grow` are refused while a machine is suspended on
the disk, as it would not resume on a changed one; of a second disk they do not know that. `img convert` to a new `.nenc` makes a new key, and `img import` and
`img convert` seal or open the `.nvram` and `.tpm` for the new disk. A suspended state is not carried over.
