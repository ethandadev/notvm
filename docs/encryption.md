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
with the new password after `img passwd`.

A disk is encrypted because its name ends in `.nenc`, as a `.ndisk` is copy-on-write because of its name. Nothing is
ever encrypted in place, and no source is removed: after `import`, the plaintext disk is still there, and deleting it is
yours to decide. Deleting does not reliably erase what an SSD held, and APFS snapshots and Time Machine may keep it.
FileVault is what covers that.

`notvm img convert work.nenc plain.img` writes a plaintext copy, because you asked for one.

## The password

It is never an argument or an environment variable, which other programs can read. It is taken from:

- the terminal, without echo (the default);
- `--password-stdin`: one line of standard input for each password needed, in the order old, new;
- `--password-keychain <account>`: the generic password of service `notvm disk` and that account in your Keychain,
  for the existing disk's password. Add it with `security add-generic-password -s "notvm disk" -a <account> -w`.

A new password has at least 8 characters. There is no recovery: a lost password is a lost disk.

The process you start reads the password, derives the key, and hands the key (not the password) to the process that
runs the machine through a pipe.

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

A cluster without its bit reads as zeros. The file stays sparse, and TRIM gives space back. Data is on the drive before
the bit that says so, as with `.ndisk`.

The header, little-endian: magic `NOTVMENC`; version (1); sector size (512); cluster size (65536); key derivation (1:
PBKDF2-HMAC-SHA512); rounds; 4 unused bytes; disk size (8 bytes); salt (32); wrapped data key (72); HMAC (32).

Either copy of the header opens the disk, so that one damaged block does not lose it. A header that was changed fails
its HMAC, which cannot be told from a wrong password. A header asking for more than 20 million rounds (a second's worth on a Mac is a few
million) is refused with an error that says so, before any work is done.

## Changing the password

The data key stays; it is wrapped again with a new salt, and both headers are rewritten, one after the other. If the
power goes between the two, the disk opens with either password until `passwd` is run again.

Whoever kept a copy of the old file (a backup, a snapshot, `notvm snapshot`) can open **that copy** with the old
password, and, having the data key from it, could read later versions of this disk too. After a password has leaked,
make a new disk with a new key: `notvm img convert work.nenc new.nenc`.

## What is not protected

Read this before relying on it.

- **UEFI variables** (`<disk>.nvram`) are plaintext: boot entries, disk identifiers, Secure Boot keys.
- **TPM state** (`<disk>.tpm`) is plaintext. A guest that unlocks its own disk with the TPM (BitLocker, or LUKS with a
  TPM) has given the key away to whoever has this file. The encryption here does not depend on the TPM.
- **The machine's memory** cannot be written down: an encrypted disk's machine cannot be suspended or forked, since
  the file would hold the disk's contents and keys in the clear.
- **While it runs**, the data key and the guest's memory are in notvm's memory. macOS may swap it (its swap is
  encrypted). A program running as you with debugging rights can read it.
- **No authentication of data.** XTS does not notice changes. Someone who can write to the file can garble sectors, put
  back older contents of a sector, or clear bits of the cluster map so that parts read as zeros.
- **What shows**: the disk's size, which 64 KiB clusters are in use, and which changed between two copies.
- **Around the disk**: the shared folder, the clipboard, printing, screenshots, recordings, `--pcap` and the console
  are all outside it.

## Not supported

A `.nenc` disk cannot be a second disk, a USB drive or the image under a `.ndisk`, and the app does not ask for a
password, so it cannot start such a machine.
