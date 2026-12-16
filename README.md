# Monix

NixOS and nix-darwin configuration for five machines, in one flake. Most of it wires up
software other people wrote, and that is not described here. This README
covers what was built: the flake's module system, an AI agent setup with its
own memory, a desktop shell, a household bot with a computer of its own, and
a NAS backup that proves its restores.

| Host  | Machine                  | Role |
|-------|--------------------------|------|
| water | Threadripper workstation | Home server, AI system, desktop |
| fire  | Gaming desktop           | Workstation, local inference |
| earth | Framework 13             | Laptop |
| air   | Cloud VPS                | Public sites, tailnet DNS filtering |
| metal | MacBook Air (nix-darwin) | macOS laptop, Apple builds |

Private services are reachable only over Tailscale.

## Platform

All hosts live in one flake (four NixOS machines plus `metal` on nix-darwin,
and five in-tree Rust crates). The layout follows the dendritic pattern, and
most of what makes it work is a few dozen lines of plumbing.

### No import list

`flake.nix` names no modules. It calls flake-parts' `mkFlake` with the repo's
own extended `lib`, and imports every `*.mod.nix` that
`lib.filesystem.listFilesRecursive` finds. Adding a file adds it to the
flake; deleting it removes it. A file's directory is for people only.

Every file is a flake-parts module, and a single file can contribute to
several outputs at once: `hyprland.mod.nix` defines both the compositor
(`nixosModules.hyprland`) and the session (`homeModules.hyprland`). Files are
grouped by concern, not by target, so there is no `home/` tree.

### Aspects and bundles

A module registers an *aspect* and, on the next line, joins a *bundle*:

```nix
flake.nixosModules.frigate = { ... };
flake.nixosModules.lab = self.nixosModules.frigate;
```

The bundles are `default`, `desktop`, `hyprland`, `dev`, `gaming`, `creative`,
`lab` (`seat` and `cockpit`), `web`, and `apple-build`. Bundles do not import
each other (aside from `lab` composing `seat` and `cockpit`), and none exists
without a real member and a real host importing it.

This needs flake-parts' module collections to behave differently, which
`options/flake-outputs.mod.nix` arranges:

- `nixosModules` and `homeModules` are retyped as lazy attrsets of deferred
  modules, so many files can define the same attribute and the definitions
  merge into one bundle.
- Each definition is keyed by its file and name. An aspect reached through two
  bundles is applied once, so list options are not concatenated twice.
- Every `homeModules.X` is mirrored into `nixosModules.X` as an import of the
  primary user's home. Importing the `hyprland` bundle brings both halves.
  Any other managed user lists its home bundles by name; nothing is gated on
  a username.

There are no per-service `enable` flags. A service applies its config
unconditionally, and a host runs it because it imported the bundle. Only
real per-host facts, such as whether the machine has a UPS, are options.

### Hosts

`lib.ship.host "fire" module` returns a flake-parts module that defines
`nixosConfigurations.fire`, adds the `default` bundle and sets the hostname.
The host file is the machine: its bundle list, `primaryUser`, kernel modules,
firmware, disk layout (disko) and its own secrets, which live beside it in
`hosts/<name>/`. Fire's file is a list of ten bundles and aspects plus its hardware.

### One lib everywhere

`lib/default.nix` extends nixpkgs' lib with `lib.ship`. Hosts are built with
the extended lib's `nixosSystem`, which passes the same lib through the
fixpoint, so flake, NixOS and Home Manager modules all see `lib.ship` without
relative imports. `keys.nix` is the single source of SSH keys, read both by
the agenix CLI and, as `lib.ship.keys`, by the modules that grant SSH access.

### Policies in the plumbing

- **Unfree by name.** There is no `allowUnfree`. A module that installs an
  unfree package adds its name to `unfreePackages` next to the package, and
  `allowUnfreePredicate` admits exactly that list.
- **Style** is in `AGENTS.md`: full `lib` paths, no `rec`, no blanket `with`.
  `builtins.`, `with lib`, `rec {`, and `with pkgs;` fail the flake check.

### lib.ship

`lib/` is the shared library, available in every module as `lib.ship`:

- **Hardening presets** (`hardened.nix`): systemd sandboxing profiles named
  for who the service is. `tenant` is a network service holding untrusted
  input, `rootSensor` a root job that only reads system state, `vendor`
  closed-source software that gets what it needs and no more. A service
  takes a preset and overrides single keys, so the exceptions are visible.
- **Network fences** (`network-fences.nix`): named address sets for
  `IPAddressAllow`/`IPAddressDeny`, applied by name to services and to
  whole user slices. Loopback is a /24, not 127/8: systemd's allow list
  beats its deny list, so the narrower range is what keeps the AI seat's
  own loopback addresses outside it and the seat off other local services.
- **Topology** (`topology.nix`): the AI system's users, uids, paths and
  addresses in one place, so the seat and the hosts it reaches agree.

### Checks

`nix flake check` builds every in-tree Rust crate through `lib.ship.rustTool`,
which runs its tests and `clippy -D warnings` as part of the build. It also
runs nixfmt, rustfmt, tomlfmt, and the style check, and verifies the agenix
rulebook: every `.age` file has a rule, and every rule points at a tracked file.

### switcharoo

Hosts deploy with `switcharoo`, which starts the root unit
`switcharoo.service` (`modules/core/switcharoo.mod.nix`). It fetches `main`
from a git remote, never a working tree: GitHub, or on Water the NAS
mirror, so a GitHub outage can't block a deploy there. It activates the new
system with `test`, waits for the jobs to settle, and rolls back if
activation failed, a unit newly failed, or a required unit isn't running.
On NixOS only a healthy system becomes the boot default. Running as a unit, a switch
finishes even when the SSH session that started it dies; a switch over SSH
that died halfway once left Air without DNS and with a stale sudo.

polkit lets the primary user and the AI seat start it without a password.
Commits touching access, keys or the deploy module itself are fenced:
`switcharoo --approve` deploys them and asks for a wheel password.

## Desktop

The session is Hyprland; everything around it except the shell is stock.

### Kestrel shell

Kestrel is a Quickshell (QML) shell written for this repo, about 9,000
lines in `modules/desktop/shell/` over some 200 commits. It replaces a
desktop environment rather than theming one. The rule is that everything is
reachable from the bar, by keyboard or mouse, and no menu opens a separate
window.

The code is split three ways. *State* singletons own system data (audio,
network, Bluetooth, displays, input, power, notifications, privacy).
*Services* own behaviour, and one `BarModeService` decides which menu is
open on which screen and whether it takes the keyboard, so menus can't stack
or fight over focus. *Popouts* are views that slide out of the bar and close
on Esc or a click outside. Keybinds reach the same services over Quickshell
IPC, so a key and a click take the same path.

- **Menus**: a Pear system menu, Edit, Tools, View, Launch, Find, Clipboard,
  Emoji and a clock with calendar.
- **Settings**: one narrow panel with Audio, Bluetooth, Display (with a live
  preview of the monitor layout), Input (per-mouse settings), Network and
  Power.
- **Status**: notification ticker, privacy indicators for microphone, camera
  and screen sharing, media controls, tray, battery and a power-profile
  carousel.
- **Services**: launcher, on-screen display for volume and brightness, night
  mode, session menu.

## AI

### The seat

Coding agents (Claude Code, Codex, OpenCode, Muse Code) run in `bridge`, one
unprivileged account with a fixed uid. It has no wheel, no Nix trust and no
host secrets. A per-user network fence applies to every process it starts:
it cannot reach the LAN or the tailnet, and reaches the local model server
only through its own address on the seat plane.

Its home is composed in Nix, and one set of managed settings applies to every
launcher, so an agent started from a phone has the same rules
as one in a terminal. It can push to this repo; only the captain switches a
host onto a commit. Its own graphical session is a headless sway under its
systemd user manager (`seat/desktop.mod.nix`), whose display and session bus
Libri uses.

### hippo2

`hippo2` is each assistant's verbatim episodic memory (`~/ark/hippo2`), wired
by `modules/ai/seat/hippo2.mod.nix`. Every turn and tool exchange from the
seat's harnesses and each assistant's Libri core event log is filed word for
word into one SQLite database per named memory, indexed with FTS5 and porter
stemming — no model is called on ingest. Assistants query it over stdio MCP
(`recall`, `open`, `around`, `timeline`, `day`, `grep`) using BM25 search with
spelling repair. Bridge runs the seat's instance (`hippo2.service`) and Suki
runs her own isolated instance (`hippo2-suki.service`).

A separate job copies every harness's transcripts to the NAS before the
harnesses prune them.

### Local inference

llama-swap starts one `llama-server` per model on demand and unloads it when
idle, so a host holds no model memory until something asks.

### Libri

The household's assistants are Libri's (`~bridge/ark/libri`),
one per person, each with its own core daemon, gateway, add-ons, and memory:
Bridge for Dylan, on the seat's logins, tools and `hippo2`, and Suki for Gab,
sandboxed under her own user. `modules/ai/libri/` is only the host
side: it runs both on the release links in `/var/lib/libri-build`, so the seat
rebuilds and deploys with no monix switch. Libri's own README covers the
program.

What the host adds: pictures, drawn by a small socket-activated service with
Codex on the household's ChatGPT subscription, which alone holds that login;
`usage`, which reports each subscription's limits and who used them; and
`run_code`'s microVM under cloud-hypervisor (`assistant-computer.mod.nix`), which
runs code with no network, in a folder the host fills, on a host-only bridge
with NAT to public addresses only (`assistant-network.mod.nix`). Nothing of the
household goes in: no tailnet, no store share, no secret.

The two assistants reach each other over A2A, the open agent-to-agent
protocol, as peers: paired once in Libri's Settings (one asks by address,
the other approves), each pair with its own credential kept in each
assistant's state. A message lands in the other's chat as a note. Their
memories stay apart.

## Homelab

Water runs the house's services as one bundle, `lab`. Which services they
are matters less than how they are put together.

**One front door.** nginx terminates TLS for every `<service>.su.is` with a
single wildcard certificate, issued by DNS-01 because the host is not
publicly reachable. Each service module declares its own route (subdomain
and port) beside its config, so adding a service touches one file. The names resolve publicly
but route only inside the tailnet, and an explicit default vhost catches any
name with no route.

**A private Matrix server.** tuwunel at chat.su.is, federation off and
registration token-gated, for people's own Matrix clients. No assistant
listens on it.

**Fenced by default.** Each service gets a network fence and only the paths
its job needs, even where a shared group would allow more. Software that
ships no isolation of its own takes the `vendor` preset.

### NAS and backups

Water's NAS is an encrypted Btrfs filesystem on a 4 TB SSD, backed up to an
encrypted Restic repository on an 8 TB HDD (`modules/homelab/nas.mod.nix`).
Bind mounts keep every service's original paths, so moving data onto the NAS
changed no service configuration.

Each night at 03:30 the backup pauses only the Immich server, dumps its
PostgreSQL database, takes a read-only Btrfs snapshot of the SSD and one of
the OS subvolume, and resumes Immich. Restic copies the SSD snapshot and the
OS-disk state no rebuild recreates (Home Assistant, Minecraft, Prowlarr,
Libri, money) to the HDD, then proves the copy: it restores that night's
fresh probe file and the full database dump from the repository, compares
bytes, and parses the dump. Only then does it record a success. It never
creates a repository, so a blank disk fails instead of passing for a good
one. On Sundays it prunes old snapshots and reads back 5% of the stored
data. `nas-backup` runs one by hand; `restic snapshots` and `restic restore`
work from a root shell with the repository at `/srv/backup/restic` and its
password in `/var/lib/nas/restic-password`.
