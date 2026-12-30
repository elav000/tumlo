# Tumlo

Tumlo is a fork of [Spotifast](https://github.com/crmne/spotifast) that adds
Jellyfin as a provider alongside Spotify. For the original project's overview,
features, and setup instructions, see the
[Spotifast README](https://github.com/crmne/spotifast#readme).

See the [roadmap](ROADMAP.md) for the current status.

While Tumlo plays Jellyfin music, other clients on the same server can send it
Play/Pause, Previous, and Next through Jellyfin’s remote controls. This includes
dashboards such as PeekBead.

Download Jellyfin tracks, albums, or playlists from their menus, then switch
to **Offline** to play them without a connection to your Jellyfin server.

See the [upstream sync reports](docs/upstream-sync/) for new Spotifast features,
bug fixes and how each update affects Tumlo and Jellyfin.

## Build and install

Tumlo does not publish binary releases. Update checks and automatic updates are
disabled. Run the commands below from the root of a Tumlo checkout. For Cargo
builds, install Rust with `rustup` to use the toolchain pinned by the repository.

### macOS

Install the Xcode Command Line Tools, CMake, and Python 3. Quit Tumlo if it is
running, then build and install it in `/Applications`.

```sh
packaging/macos/install-local.sh
```

### Linux

Install a C++ compiler, `pkg-config`, CMake, libclang, and the development
packages for ALSA, PipeWire, Wayland, libxkbcommon, and OpenGL. See the
[Linux dependency lists](docs/_guide/getting-started.md#build-from-source).

```sh
cargo install --path . --locked
spotifast
```

With Nix's `nix-command` and `flakes` features enabled,
`nix profile add .#default` installs the app with its desktop entry and icon.

### Windows

Use a Visual Studio Developer PowerShell with the MSVC C++ tools for your
architecture. Install CMake, Ninja, LLVM with libclang, and vcpkg. Set
`VCPKG_INSTALLATION_ROOT` to your vcpkg directory and make `vcpkg` available on
`PATH`.

```powershell
vcpkg install glew:x64-windows-static
$env:CMAKE_GENERATOR = 'Ninja'
cargo install --path . --locked
spotifast.exe
```

On Windows ARM64, use the ARM64 Rust MSVC toolchain and install
`glew:arm64-windows-static` instead. For an `.msi` and Start menu integration,
see the [Windows Installer instructions](PACKAGING.md#windows-installer-package).
