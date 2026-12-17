# Security

notvm runs systems that may be hostile, so a way for a machine to reach further than it should is taken seriously.

## Supported versions

Only the latest release is fixed. Please update before reporting.

## Reporting a problem

Please do not open a public issue. Use
[Report a vulnerability](https://github.com/ethandadev/notvm/security/advisories/new). Say who the attacker is (the
system in a machine, another user of the Mac, something on the network), what they gain, and how to reproduce it.
A `notvm report` helps; look through it first.

If that page is not available, open an issue that only asks for a private contact, with no details.

## In scope

- A guest running code on the Mac, or reading or writing files outside what was shared with it.
- A shared folder reaching outside itself.
- Code in a machine's process reading or writing a file outside what the machine was given, in a machine that is
  sandboxed (see [docs/sandbox.md](docs/sandbox.md) for which are).
- A web page or another computer reaching notvm's helper, printing or web-share services.
- Another user of the Mac reaching a machine's control or serial socket, logs or reports.
- `--gdb` reachable from anywhere but this Mac.
- A diagnostics report containing something it says it removes.

## Not security problems

- A guest being able to tell that it is virtual (limits are in the [README](README.md#what-it-cant-do)).
- Anything that needs someone already in control of your Mac account.
