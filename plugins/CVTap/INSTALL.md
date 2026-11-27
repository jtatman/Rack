# Installing plugins into the Rack user folder

How this fork and flagship VCV Rack share plugins, and how to install ours or
third-party ones. Verified on this machine (Linux/WSL2, `lin-x64`) 2026-11-22.

## Two plugin load paths (this trips people up)

Rack chooses the plugin location from **devMode** (`src/asset.cpp` →
`initUserDir`: `if (settings::devMode) userDir = systemDir`):

| Launch | Mode | Plugins loaded from |
|--------|------|---------------------|
| `./Rack -d`  (= `make run`)  | **dev**  | `<repo>/plugins/<slug>/` — build in place, **no install step** |
| `./Rack`     (= `make runr`) | **user** | `~/.local/share/Rack2/plugins-lin-x64/` — the real user folder, shared with flagship VCV |

So during development just `make run`; to test the *user-folder* path (what
real users and flagship VCV use), build a package and `make runr`.

- User folder (Linux): `$XDG_DATA_HOME/Rack2` or `~/.local/share/Rack2`
  (override with `RACK_USER_DIR`). Plugin subdir: `plugins-<os>-<cpu>` =
  `plugins-lin-x64` here. (macOS: `~/Library/Application Support/Rack2`;
  Windows: `%LOCALAPPDATA%/Rack2`.)
- Rack `extractPackages()` unpacks any `*.vcvplugin` dropped there (then removes
  the archive), and `loadPlugins()` loads every subdirectory.

## Install THIS plugin (FrankensteinTest: CVTap + CVMIDIBus)

```bash
cd plugins/CVTap
make install RACK_DIR=../..
```

`plugin.mk`'s `dist` target tars + zstd-compresses the built plugin into
`dist/FrankensteinTest-2.0.0-lin-x64.vcvplugin`; `install` copies it to
`$RACK_USER_DIR/plugins-lin-x64/`. It is extracted and loaded on the next
non-dev launch:

```bash
cd ../.. && ./Rack          # or: make runr   (add -h for headless)
```

Expected in `~/.local/share/Rack2/log.txt`:

```
Extracting package .../plugins-lin-x64/FrankensteinTest-2.0.0-lin-x64.vcvplugin
Loaded plugin FrankensteinTest 2.0.0
```

## Install a THIRD-PARTY plugin

**A. Prebuilt** — drop its `lin-x64` `.vcvplugin` (from the VCV Library or a
release) into `~/.local/share/Rack2/plugins-lin-x64/` and launch. Because our
fork keeps the Rack 2 ABI (the `"2."` version gate in `Plugin::fromJson`), a
plugin built for flagship VCV loads here, and ours loads in flagship — keep
that ABI parity and installs are interchangeable.

**B. From source** — clone it anywhere *outside* this repo and build against
our checkout:

```bash
git clone <repo-url> ~/rack-ext/<name>
cd ~/rack-ext/<name>
make install RACK_DIR=/home/james/Rack     # builds + copies .vcvplugin to the user folder
```

(Some plugins pull submodules — `git submodule update --init --recursive` — and
have extra build deps.)

## Notes

- Headless verification: `./Rack -h` (no window). Under WSL the
  `ALSA ... /dev/snd/seq` MIDI errors are harmless (no hardware MIDI).
- This file lives in `plugins/` which is `.gitignore`d, like the plugin itself.
