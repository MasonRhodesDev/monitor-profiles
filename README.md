# monitor-profiles

`monitor-profiles` is a neutral source of truth for monitor layouts shared between a compositor session manager and a login screen, because neither component can read the other's configuration dialect.

## Format

- `description`: string, default `""`. Human-readable profile summary.
- `match`: array of strings, required and non-empty. EDID description prefixes that must all be connected.
- `edp`: `"auto" | "enable" | "disable"`, default `"auto"`. Controls whether the internal panel follows lid state or is pinned.
- `gpu`: `"auto" | "igpu" | "dgpu"`, default `"auto"`. Selects the preferred render GPU.
- `hooks`: array of strings, default `[]`. Session hooks retained by the neutral model.
- `priority`: integer, default number of `match` entries. Overrides profile selection precedence.
- `[[monitor]]`: repeated monitor table.
  - `output`: string, required. A connector name or `desc:` EDID-description prefix.
  - `mode`: string, default preferred mode. A `WIDTHxHEIGHT` mode with optional `@REFRESH`.
  - `scale`: positive number, default `1.0`. This is a **target** and is snapped to the nearest compositor-valid fractional scale for the mode.
  - `position`: two-integer array, optional. Explicit logical `[x, y]`; by default positions are derived left-to-right as a row.
  - `transform`: integer `0..=7`, default `0`. Wayland output transform; odd transforms are portrait.
  - `enabled`: boolean, default `true`. Whether the output is enabled.
- `[[workspace]]`: repeated workspace table.
  - `workspace`: string, required. Workspace identifier.
  - `monitor`: string, required. Monitor selector to pin it to.
  - `default`: boolean, default `false`. Marks the workspace as the default on that monitor.

## Worked example

`dual-4k.toml`:

```toml
description = "Dual Dell S2725QC 4K @ 120Hz + built-in, side-by-side, target 150%."
match = [
    "desc:Dell Inc. DELL S2725QC 5DGMS84",
    "desc:Dell Inc. DELL S2725QC FFJMS84",
]
edp = "auto"

# Scales are targets: 1.5 is invalid for the 2560x1600 panel, so it resolves
# to 1.6 (the nearest scale yielding an integer logical size). Positions are
# derived left-to-right from logical widths — 0, 2560, 5120.
[[monitor]]
output = "desc:Dell Inc. DELL S2725QC 5DGMS84"
mode = "3840x2160@120"
scale = 1.5

[[monitor]]
output = "desc:Dell Inc. DELL S2725QC FFJMS84"
mode = "3840x2160@120"
scale = 1.5

[[monitor]]
output = "eDP-2"
mode = "2560x1600@165"
scale = 1.5

[[workspace]]
workspace = "1"
monitor = "desc:Dell Inc. DELL S2725QC 5DGMS84"
default = true
```

## Matching

All profile matches must hit. Each hit is a prefix match against an EDID description (with an optional `desc:` prefix). Eligible profiles tie-break by priority, then match count, then name, all descending.

## Usage

```rust
use std::path::Path;
use monitor_profiles::{load_dir, resolve, select, ConnectedOutput};

let (profiles, diagnostics) = load_dir(Path::new("profiles"));
let connected: Vec<ConnectedOutput> = obtain_connected_outputs();
let signature = connected.iter().map(|o| o.description.clone()).collect::<Vec<_>>();
if let Some(profile) = select(&signature, &profiles) {
    let layout = resolve(profile, &connected);
    apply(layout);
}
```

The `hyprland-render` feature is the Hyprland adapter: it generates apply
artifacts and compiles the one-shot `legacy` migrator. It is off by default
so the default library parse/serialize stay TOML-only.

## Writing

`to_toml(&Profile) -> String` is the canonical serializer. TOML under
`/etc/monitor-profiles/` (shared) and optional `~/.config/hypr/profiles/*.toml`
(per-user overrides) is the only hand-edited source of truth. Generated
`.lua`/`.conf` are Hyprland apply artifacts — do not edit them.

## CLI

```sh
cargo build --release --features cli
./target/release/monitor-profiles list
./target/release/monitor-profiles validate /etc/monitor-profiles
./target/release/monitor-profiles show ultrawide-with-secondary
./target/release/monitor-profiles migrate path/to/legacy.lua
./target/release/monitor-profiles render ultrawide-with-secondary
./target/release/monitor-profiles save desk edited.toml
```

`save NAME [FILE]` reads TOML from `FILE`, or from stdin when `FILE` is `-` or
omitted, and writes it as the per-user override
`$XDG_CONFIG_HOME/hypr/profiles/NAME.toml` (or `$HOME/.config/hypr/profiles/`
when `XDG_CONFIG_HOME` is unset). It never writes the system directory. If
neither variable holds an absolute path, it exits non-zero and writes nothing.

The content must parse with no warnings and at least one monitor, so a broken
edit can never replace a working profile. The write is atomic because a temp
file in the same directory is synced, parsed back, and only then renamed over
the target. An existing file keeps its permissions. A profile path that is a
symlink is refused rather than followed, so a save can never land outside the
user directory. Library callers get the same behavior from
`save_profile_toml(dir, name, text)` and `user_profiles_dir()`.

## Migration

`legacy::to_profile` (feature `hyprland-render`) converts old `#@` / `--@`
dialect files **once**. It is deprecated as a profile *source* — after
migrate, edit TOML only. `.conf` bodies convert cleanly; `mon.row` /
`hl.monitor` Lua bodies convert through a best-effort scan.

## License

MIT.
