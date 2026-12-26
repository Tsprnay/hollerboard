# Security

Please do not open a public issue for a vulnerability. Use
[Report a vulnerability](https://github.com/Tsprnay/hollerboard/security/advisories/new) instead.

The most sensitive parts are the library that runs inside the Windows audio service
(`crates/mic-effect`, `crates/link`), the setup that runs with administrator rights
(`src/effect/setup.rs`), and downloads from links (`src/download.rs`).

Only the latest release gets fixes.
