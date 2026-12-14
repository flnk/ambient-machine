# Ambient

Native generative ambient music machine written in Rust: drone + notes, FDN reverb,
ping-pong delay, 8-band EQ with live spectrum, sleep timer, WAV recording.

Runs on Windows, macOS (Intel and Apple Silicon) and Linux.

## Download

Ready-made builds are on the [Releases](../../releases) page:

| System | File |
|---|---|
| Windows 10/11 | `ambient-windows.zip` (unzip, run `ambient.exe`) |
| macOS Intel | `ambient-macos-intel.zip` |
| macOS Apple Silicon | `ambient-macos-arm64.zip` |
| Linux | `ambient-linux-x86_64.tar.gz` |

The builds are not signed with a paid certificate, so the first launch shows a warning:

- **Windows:** SmartScreen -> "More info" -> "Run anyway".
- **macOS:** right-click `Ambient.app` -> "Open" -> "Open". If it says the app is damaged,
  run `xattr -cr /path/to/Ambient.app` in Terminal.

## Build from source

Install Rust from <https://rustup.rs>, then:

    cargo build --release

The binary appears in `target/release/`.

- **Windows:** the Visual Studio Build Tools (C++ workload) are required.
- **Linux (Fedora):** `sudo dnf install cargo gcc pkgconf-pkg-config alsa-lib-devel`, then
  `bash install.sh` (`bash install.sh uninstall` to remove).
- **Linux (Debian/Ubuntu):** `sudo apt install build-essential pkg-config libasound2-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev`.

## Keys

Space play/pause - 1/2/3 worlds - M mix panel - Up/Down volume - R record
T next timbre - X surprise me - L lite/full graphics
Right-click the orb: play a note (pitch follows the mouse X position)

## Mix panel

- sound: EQ (drag points, double-click resets), reverb, delay, tempo
- music: timbre (soft/bell/pad), density, melody wander, register,
  key shift, evolve (slow swells), key drift, "surprise me"

## Offline render (no window, ~30x faster than real time)

    ambient render --secs 3600 --world night --seed 42 --out night.wav

Same seed gives the same piece. Uses saved settings unless `--defaults`.

## Performance diagnostics

    AMBIENT_FPS=1 ambient      # prints renderer name and average frame time
    AMBIENT_LITE=1 ambient     # force lite graphics (AMBIENT_LITE=0 forces full)

Lite mode is also switched on automatically on software GL or when frames are slow.

## Files

Recordings are 24-bit WAV files:

| System | Recordings | Settings |
|---|---|---|
| Windows | `Music\Ambient` | `%APPDATA%\ambient` |
| macOS | `~/Music/Ambient` | `~/Library/Application Support/ambient` |
| Linux | `~/Music/Ambient` | `~/.config/ambient/state.json` |
