{
  description = "tauri-explorer: a keyboard-first file manager";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
      rust-overlay,
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        };
        lib = pkgs.lib;

        cargoToml = lib.importTOML ./src-tauri/Cargo.toml;
        version = cargoToml.package.version;

        # The version the app's crate pins: nixpkgs' own is often older than
        # gpui needs (#2126).
        rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./src-tauri/crates/explorer-gpui/rust-toolchain.toml;
        rustPlatform = pkgs.makeRustPlatform {
          cargo = rustToolchain;
          rustc = rustToolchain;
        };

        isLinux = pkgs.stdenv.hostPlatform.isLinux;

        # The released app is the GPUI shell (ADR 0032). It links these;
        # Vulkan, Wayland and xkbcommon are opened at run time.
        gpuiLinuxDeps = with pkgs; [
          alsa-lib
          dbus
          fontconfig
          freetype
          glib
          libxcb
          libxkbcommon
          vulkan-loader
          wayland
          zlib
        ];

        # The WebView shell (dev shell only): Tauri v2 on Linux embeds
        # WebKitGTK; these are the runtime/link-time deps it needs. Names verified
        # against nixpkgs-unstable (2026-07): `webkitgtk_4_1` and `libsoup_3`
        # are the WebKitGTK 4.1 / libsoup3 attrs Tauri v2 requires (the older
        # `webkitgtk`/`libsoup` 2.x attrs are for Tauri v1 and don't work).
        tauriLinuxDeps = with pkgs; [
          glib
          gtk3
          cairo
          pango
          gdk-pixbuf
          librsvg
          dbus
          openssl
          libsoup_3
          libxkbcommon
          webkitgtk_4_1
          libayatana-appindicator # tray-icon support, harmless if unused
        ];

        # Native build tools beyond pkg-config/cc that our Rust deps need:
        # - cmake + nasm: git2's `vendored-libgit2` feature and the
        #   `turbojpeg` crate both compile bundled C sources (libgit2,
        #   libjpeg-turbo) that need cmake and, for turbojpeg's SIMD asm,
        #   nasm — mirrors the `nasm` apt package in .github/workflows/release.yml.
        # - patchelf: used by tauri-bundler when producing Linux bundles.
        nativeBuildTools = [
          pkgs.cmake
          pkgs.nasm
          pkgs.perl # libaom (vendored, for AVIF) configures with Perl
          pkgs.python3 # stylo (HTML previews) generates its properties with Python
          pkgs.patchelf
          pkgs.pkg-config
        ];
      in
      {
        packages.default = rustPlatform.buildRustPackage (finalAttrs: {
          pname = "tauri-explorer";
          inherit version;

          src = ./.;

          # The shell is its own Cargo workspace.
          cargoRoot = "src-tauri/crates/explorer-gpui";
          buildAndTestSubdir = finalAttrs.cargoRoot;
          cargoLock.lockFile = ./src-tauri/crates/explorer-gpui/Cargo.lock;
          cargoBuildFlags = [ "--bin" "explorer-gpui" ];

          # bindgen (Wayland, ALSA and codec bindings) needs libclang.
          nativeBuildInputs = nativeBuildTools ++ [ rustPlatform.bindgenHook ];
          buildInputs = lib.optionals isLinux gpuiLinuxDeps;

          # Newer nixpkgs cargo hooks force system C libraries; build the
          # vendored copies these crates ship instead.
          preBuild = ''
            unset AWS_LC_SYS_USE_SYSTEM LIBGIT2_NO_VENDOR LIBSQLITE3_SYS_USE_PKG_CONFIG \
              LIBSSH2_SYS_USE_PKG_CONFIG ZSTD_SYS_USE_PKG_CONFIG
            export HOME="$TMPDIR"
          '';

          doCheck = false;

          postInstall = ''
            mv "$out/bin/explorer-gpui" "$out/bin/tauri-explorer"
            install -Dm644 packaging/tauri-explorer.desktop "$out/share/applications/tauri-explorer.desktop"
            install -Dm644 src-tauri/icons/32x32.png "$out/share/icons/hicolor/32x32/apps/tauri-explorer.png"
            install -Dm644 src-tauri/icons/128x128.png "$out/share/icons/hicolor/128x128/apps/tauri-explorer.png"
            install -Dm644 "src-tauri/icons/128x128@2x.png" "$out/share/icons/hicolor/256x256/apps/tauri-explorer.png"
          '';

          postFixup = lib.optionalString isLinux ''
            patchelf --add-rpath ${lib.makeLibraryPath gpuiLinuxDeps} "$out/bin/tauri-explorer"
          '';

          meta = {
            description = "A keyboard-first file manager: fuzzy quick-open, ripgrep content search, a command palette for every action";
            homepage = "https://github.com/xnmp/tauri-explorer";
            license = lib.licenses.mit;
            mainProgram = "tauri-explorer";
            platforms = lib.platforms.linux;
          };
        });

        apps.default = flake-utils.lib.mkApp {
          drv = self.packages.${system}.default;
          name = "tauri-explorer";
        };

        devShells.default = pkgs.mkShell {
          packages = [
            pkgs.bun
            pkgs.nodejs # a couple of scripts/*.mjs shell out to `node` directly
            rustToolchain
          ]
          ++ nativeBuildTools
          ++ lib.optionals isLinux (gpuiLinuxDeps ++ tauriLinuxDeps ++ [ pkgs.wrapGAppsHook4 ]);

          # No manual PKG_CONFIG_PATH/LD_LIBRARY_PATH wiring: pkg-config's
          # nixpkgs setup hook already adds every buildInput's `.pc` dir to
          # PKG_CONFIG_PATH, and wrapGAppsHook4's setup hook exports the
          # GSettings schema / GI typelib / XDG_DATA_DIRS variables WebKitGTK
          # and GTK need — the same mechanism nixpkgs uses to wrap installed
          # Tauri binaries, just applied to the shell environment instead.
          shellHook = ''
            export RUST_SRC_PATH="${pkgs.rustPlatform.rustLibSrc}"
            export LD_LIBRARY_PATH="${lib.makeLibraryPath gpuiLinuxDeps}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
          '';
        };
      }
    );
}
