#!/bin/bash
# Packs Atalaya for the system it runs on, into dist/release:
#   macOS    one .dmg for Apple Silicon and Intel
#   Linux    a .deb and a .tar.gz
#   Windows  an installer and a .zip (from Git Bash)
# On macOS, SIGN_IDENTITY signs and NOTARY_KEY, NOTARY_KEY_ID and NOTARY_ISSUER notarize.
set -euo pipefail
cd "$(dirname "$0")/.."
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
out="dist/release"
rm -rf "$out"
mkdir -p "$out"
# The licenses of what the binary carries, which have to travel with it.
cargo about generate --locked --fail packaging/licenses.hbs |
  sed -e '/^LUCIDE/r crates/app/LICENSE-LUCIDE' -e '/^LUCIDE/d' > dist/THIRD-PARTY.html
grep -q 'Lucide Icons and Contributors' dist/THIRD-PARTY.html || { echo "no Lucide license" >&2; exit 1; }

target="$(cargo metadata --no-deps --format-version 1 | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"

case "$(uname -s)" in
  Darwin)
    UNIVERSAL=1 scripts/bundle.sh
    codesign --verify --strict dist/Atalaya.app
    disk="$(mktemp -d)"
    trap 'rm -rf "$disk"' EXIT
    cp -R dist/Atalaya.app "$disk/"
    ln -s /Applications "$disk/Applications"
    dmg="$out/Atalaya-$version-macos.dmg"
    hdiutil create -quiet -volname Atalaya -srcfolder "$disk" -format UDZO "$dmg"
    if [ -n "${SIGN_IDENTITY:-}" ]; then
      codesign --timestamp --sign "$SIGN_IDENTITY" "$dmg"
      xcrun notarytool submit "$dmg" --wait --key "$NOTARY_KEY" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER"
      xcrun stapler staple "$dmg"
    fi
    ;;
  Linux)
    cargo build --locked --release --package atalaya
    id="io.github.johnny4young.atalaya"
    root="dist/linux"
    rm -rf "$root"
    install -Dm755 "$target/release/atalaya" "$root/usr/bin/atalaya"
    install -Dm644 packaging/$id.desktop "$root/usr/share/applications/$id.desktop"
    install -Dm644 assets/icon.svg "$root/usr/share/icons/hicolor/scalable/apps/$id.svg"
    install -Dm644 assets/icon-256.png "$root/usr/share/icons/hicolor/256x256/apps/$id.png"
    install -Dm644 LICENSE "$root/usr/share/doc/atalaya/copyright"
    install -Dm644 dist/THIRD-PARTY.html "$root/usr/share/doc/atalaya/THIRD-PARTY.html"
    tar -C "$root/usr" --owner=0 --group=0 --transform "s,^\.,atalaya-$version," \
      -czf "$out/atalaya-$version-linux-$(uname -m).tar.gz" .

    # The libraries it links; the ones it opens while running are named by hand.
    mkdir -p dist/debian
    printf 'Source: atalaya\n\nPackage: atalaya\nArchitecture: any\n' > dist/debian/control
    linked="$(cd dist && dpkg-shlibdeps -O linux/usr/bin/atalaya | sed -n 's/^shlibs:Depends=//p')"
    [ -n "$linked" ] || { echo "no libraries found for the .deb" >&2; exit 1; }
    arch="$(dpkg --print-architecture)"
    # With a hyphen, Debian takes 0.1.0-rc.1 for newer than 0.1.0.
    debian="$(echo "$version" | tr - '~')"
    mkdir -p "$root/DEBIAN"
    cat > "$root/DEBIAN/control" <<C
Package: atalaya
Version: $debian
Architecture: $arch
Maintainer: johnny4young <johnny4young@users.noreply.github.com>
Section: devel
Priority: optional
Homepage: https://github.com/johnny4young/atalaya
Depends: $linked, libvulkan1, fonts-dejavu-core | fonts-noto-core | fonts-ubuntu | fonts-cantarell
Recommends: gh, mesa-vulkan-drivers
Description: Every GitHub repository of yours on one native board
 Open PRs with their CI, issues, bugs, commits and unreleased work of all your
 repositories at once. It reads GitHub through gh and changes nothing there.
C
    dpkg-deb --root-owner-group --build "$root" "$out/atalaya_${version}_$arch.deb"
    ;;
  MINGW* | MSYS* | CYGWIN*)
    cargo build --locked --release --package atalaya
    folder="dist/Atalaya"
    rm -rf "$folder"
    mkdir -p "$folder"
    cp "$(cygpath "${target//\\\\/\\}")/release/atalaya.exe" "$folder/Atalaya.exe"
    cp dist/THIRD-PARTY.html "$folder/"
    cp LICENSE "$folder/LICENSE.txt"
    (cd dist && 7z a -bso0 "release/Atalaya-$version-windows-x86_64.zip" Atalaya)
    MSYS2_ARG_CONV_EXCL='*' "${ISCC:-/c/Program Files (x86)/Inno Setup 6/ISCC.exe}" /Qp "/DVersion=$version" packaging/windows.iss
    ;;
  *) echo "no package for $(uname -s)" >&2; exit 1 ;;
esac
/bin/ls -l "$out"
