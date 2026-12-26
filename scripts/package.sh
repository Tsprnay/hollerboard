#!/usr/bin/env bash
# Usage: scripts/package.sh <rust target> <os> <arch>
# WINDOWS_SETUP=1 also builds the Windows installer, which needs Inno Setup.
set -euo pipefail
cd "$(dirname "$0")/.."

target=$1 os=$2 arch=$3
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name="hollerboard-$version-$os-$arch"
stage="target/package/$name"
bin="target/$target/release"
dist=dist

rm -rf "$stage" && mkdir -p "$stage" "$dist"
docs=(README.md LICENSE-MIT LICENSE-APACHE NOTICE)
[ -f THIRD_PARTY_LICENSES.html ] && docs+=(THIRD_PARTY_LICENSES.html)

case $os in
  windows)
    cp "$bin/hollerboard.exe" "$bin/hollerboard_mic.dll" "${docs[@]}" "$stage/"
    if [ "${WINDOWS_SETUP:-0}" = 1 ]; then
      iscc=$(command -v iscc || echo "/c/Program Files (x86)/Inno Setup 6/ISCC.exe")
      MSYS2_ARG_CONV_EXCL='*' "$iscc" /Qp "/DAppVersion=$version" "/DArch=$arch" \
        "/DSource=$(cygpath -aw "$stage")" "/DOutput=$(cygpath -aw "$dist")" packaging/windows/setup.iss
    fi
    (cd target/package && 7z a -tzip -bso0 "../../$dist/$name.zip" "$name")
    touch "$stage/portable"
    (cd target/package && 7z a -tzip -bso0 "../../$dist/$name-portable.zip" "$name")
    ;;
  linux)
    cp "$bin/hollerboard" "${docs[@]}" "$stage/"
    touch "$stage/portable"
    tar -C target/package -czf "$dist/$name-portable.tar.gz" "$name"
    cargo deb --no-build --target "$target" --output "$dist/$name.deb"
    ;;
  macos)
    app="$stage/Hollerboard.app/Contents"
    mkdir -p "$app/MacOS" "$app/Resources" target/icon.iconset
    cp "$bin/hollerboard" "$app/MacOS/"
    cp "${docs[@]}" "$app/Resources/"
    sed "s/@VERSION@/$version/" packaging/macos/Info.plist > "$app/Info.plist"
    for size in 16 32 128 256; do
      sips -z $size $size assets/icon-512.png --out "target/icon.iconset/icon_${size}x$size.png" > /dev/null
      sips -z $((size * 2)) $((size * 2)) assets/icon-512.png --out "target/icon.iconset/icon_${size}x$size@2x.png" > /dev/null
    done
    iconutil -c icns target/icon.iconset -o "$app/Resources/icon.icns"
    codesign --force --sign - "$stage/Hollerboard.app"
    ln -s /Applications "$stage/Applications"
    hdiutil create -quiet -volname Hollerboard -srcfolder "$stage" -ov -format UDZO "$dist/$name.dmg"
    ;;
esac
ls -l "$dist"
