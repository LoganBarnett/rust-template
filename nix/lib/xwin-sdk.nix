# xwin-sdk — the Microsoft Visual C++ CRT and Windows SDK, repacked by xwin into
# a cross-compilation sysroot and vendored as a fixed-output derivation so the
# sandboxed windows-msvc build can link offline, with no Docker.
#
# This backs the *opt-in* MSVC path (mkWindowsMsvcCrossPackages).  The default
# Windows path is gnullvm (mkWindowsCrossPackages), which links no Microsoft
# code and needs none of this; MSVC is only for a dependency that requires the
# MSVC ABI.  xwin downloads Microsoft's CRT/SDK, which Microsoft's licence
# governs — and `--accept-license` (env XWIN_ACCEPT_LICENSE) is consumed only
# here, at the fetch step, never at compile time.  So a project that opts into
# MSVC accepts that licence visibly in its own flake by evaluating this
# derivation, exactly as the darwin cross build surfaces the Apple SDK's
# `allowUnfree` in the consumer's flake — the consent is never hidden in the
# foundation library.
#
# `--disable-symlinks` is deliberate and load-bearing.  By default xwin adds
# case-fixing symlinks (Windows.h ⇽ windows.h, kernel32.Lib ⇽ kernel32.lib) for
# case-sensitive filesystems.  Those symlinks (a) fail to even create on a
# case-insensitive macOS filesystem — the source and target differ only by case
# and cannot coexist (xwin issue #31) — and (b) would make the splat tree's
# content, and therefore this derivation's output hash, differ between build
# hosts.  Dropping them makes the tree byte-identical on every host, so one
# `outputHash` serves Linux and macOS alike.
#
# The casing the symlinks would have fixed is handled two ways instead.  For
# libraries: the SDK ships mixed-case names (kernel32.Lib, WinMM.Lib) but rustc
# and lld-link resolve import libraries by the lowercase name (kernel32.lib), so
# every library filename is lowercased below — that resolves identically on
# case-sensitive Linux and case-insensitive macOS, and the rename is
# host-independent (same result everywhere, so the hash stays stable).  For
# headers: they keep their original casing, and clang-cl's MS-compatibility mode
# resolves the case at compile time for the rare C dependency that includes an
# SDK header.
#
# The fetch is pinned at three points: the channel manifest, the SDK version,
# and the CRT version.  A deliberate SDK update bumps the manifest URL and
# hash, the two versions, and `outputHash` together.  Both target
# architectures are splatted from one fetch with `--arch x86_64,aarch64`.  One
# llvm-mingw tree serves both gnullvm arches the same way.
#
# Returns a derivation whose tree is the splat sysroot, with a `crt/` subtree
# (`include`, `lib/<arch>`) and a `sdk/` subtree (`include/{ucrt,um,shared}`,
# `lib/{um,ucrt}/<arch>`).
{pkgs}:
pkgs.stdenvNoCC.mkDerivation {
  pname = "xwin-msvc-sdk";
  # The pinned channel manifest describes this Visual Studio release.
  version = "17.14.47";
  # This is the Visual Studio 17 release channel manifest for 17.14.47.  It is
  # fetched by the download URL the aka.ms alias resolved to rather than by the
  # alias.  xwin reads the package manifest URL out of it.  Later channel
  # updates therefore never reach this derivation.
  channelManifest = pkgs.fetchurl {
    url = "https://download.visualstudio.microsoft.com/download/pr/818333a1-5ddd-4c7f-90ab-8c5c9d9fe944/ed3b9b0dbf7910ab676d62db93031fe6709954463e9da2d13c1bd62f36328991/VisualStudio.17.Release.chman";
    hash = "sha256-FMzdSSmqCLKjgfNcsZsv1lJC2y+ip904fFlbgXp+2Zs=";
  };
  # xwin downloads, unpacks, and splats Microsoft's CRT/SDK — the whole point of
  # this derivation; the buildCommand below invokes it.
  nativeBuildInputs = [pkgs.xwin];
  # A fixed-output derivation: xwin fetches Microsoft packages over the network,
  # which only a FOD is permitted to do in the sandbox.  Because
  # `--disable-symlinks` leaves the tree symlink-free, its content is identical
  # on every build host, so this single recursive hash is host-independent.
  outputHashMode = "recursive";
  outputHashAlgo = "sha256";
  outputHash = "sha256-CyDPE2wWaPI6TyO+C0TV1VNv+H+RrKyLhrGUcVzz2SI=";
  # xwin fetches over HTTPS, so it needs the CA bundle.
  SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
  buildCommand = ''
    export HOME="$TMPDIR"
    mkdir --parents "$out"
    # xwin defaults to zero HTTP retries (--http-retry / XWIN_HTTP_RETRY), so a
    # single transient I/O failure fetching a CAB from Microsoft's CDN fails the
    # whole derivation — and, since this is the only network step, an uncached
    # release build re-fetches on every run.  Retry a few times to ride out a
    # blip; retries do not change the fetched content, so outputHash is stable.
    # The SDK is pinned to 10.0.22621 rather than the newer 10.0.26100.  The
    # 26100.18 revision spells its payload paths with forward slashes.  xwin
    # 0.6.7 matches the backslash spelling only and fails with "unable to find
    # x86_64 headers".  xwin 0.10.0 accepts both spellings.  Move to 26100 once
    # nixpkgs ships that or newer.  The CRT pin stops the CRT floating to the
    # newest toolset in the manifest.  A float would change outputHash.
    xwin \
      --accept-license \
      --http-retry 5 \
      --manifest "$channelManifest" \
      --sdk-version 10.0.22621 \
      --crt-version 14.44.17.14 \
      --arch x86_64,aarch64 \
      --variant desktop \
      --cache-dir "$TMPDIR/xwin-cache" \
      splat \
      --disable-symlinks \
      --output "$out"
    # Lowercase every import-library filename (see the header comment): the SDK
    # ships kernel32.Lib but rustc/lld-link ask for kernel32.lib, and without
    # the case-fixing symlinks the exact-case lookup fails on a case-sensitive
    # host.
    # Only `.lib` files are touched — the CRT `.obj` startup files already ship
    # lowercase, and the stray `.dll`s are not linked by name.  The rename goes
    # through a temporary name because a direct case-only `mv` is rejected on a
    # case-insensitive build host (macOS), where the two names are one file.
    find "$out/crt/lib" "$out/sdk/lib" -type f -iname '*.lib' | while read -r libfile; do
      lower="$(dirname "$libfile")/$(basename "$libfile" | tr '[:upper:]' '[:lower:]')"
      if [ "$libfile" != "$lower" ]; then
        mv "$libfile" "$libfile.lc-tmp"
        mv "$libfile.lc-tmp" "$lower"
      fi
    done
  '';
}
