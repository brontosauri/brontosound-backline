# Releasing

The version is `[workspace.package] version` in `Cargo.toml`, shared by every crate. Tags are
`vX.Y.Z`.

## Cut a release

Install [Commitizen](https://commitizen-tools.github.io/commitizen/) once
(`pipx install commitizen` or `uv tool install commitizen`), then on a clean `master`:

```sh
cz bump            # version from the commits, CHANGELOG.md, release commit, tag
git push --follow-tags
```

`cz bump --dry-run` shows what would happen. The bump follows Conventional Commits:
`fix:` is a patch, `feat:` a minor, `BREAKING CHANGE` (or `feat!:`) a major. Before 1.0
(`major_version_zero`) a breaking change bumps the minor. Config: [.cz.toml](../../.cz.toml).

## Licences

Backline is GPL-3.0-or-later ([LICENSE](../../LICENSE)). The vendored Soundcraft crates stay
MIT OR Apache-2.0 ([vendor/soundcraft/](../../vendor/soundcraft/README.md)); both licences let
them ship inside a GPL program. A binary package must carry `LICENSE`,
`vendor/soundcraft/NOTICE`, `vendor/soundcraft/LICENSE-MIT`, and the licence notices of the
crates.io dependencies (MIT, Apache-2.0, MPL-2.0 for Symphonia, ISC and BSD-3-Clause for AWS-LC,
 CDLA-Permissive-2.0 for the root certificates, ...).
