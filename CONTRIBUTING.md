# Contributing

Thanks for helping out! Quick rules:

1. `just lint` and `just test` must pass.
2. Keep commits small, one logical change each, with [Conventional Commits](https://www.conventionalcommits.org/) messages
   (`feat(nvme): ...`, `fix(fdt): ...`, `docs: ...`, `chore: ...`).
3. Device models go in `crates/notvm-devices`, hypervisor-specific code in `crates/notvm-hv`.
4. Never commit guest images, ISOs or kernels. Add a `scripts/fetch-*.sh` instead.

## Reporting bugs

Use the [bug report form](https://github.com/ethandadev/notvm/issues/new?template=bug_report.yml) and attach a
`notvm report`. Security problems go through [SECURITY.md](SECURITY.md).
