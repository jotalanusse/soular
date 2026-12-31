#!/usr/bin/env bash
set -euo pipefail

[[ $SOULAR_VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ $(uname -s) == Linux && $(uname -m) == x86_64 && $SOULAR_TARGET == x86_64-unknown-linux-gnu ]]
[[ $SOULAR_PACKAGE == "soular-linux-x64-$SOULAR_VERSION.appimage" ]]
digest=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
mkdir -p dist
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app="$work/Soular.AppDir"
image="$SOULAR_PACKAGE"
curl --fail --silent --show-error --location --retry 3 --proto '=https' \
    "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64" -o "$work/runtime"
printf '%s  %s\n' "$digest" "$work/runtime" | sha256sum --check

install -Dm755 target/release/soular-app "$app/usr/bin/soular-app"
install -d "$app/usr/share/doc/soular"
install -m644 LICENSE NOTICE crates/app/assets/fonts/OFL.txt crates/app/assets/LICENSE-LUCIDE "$app/usr/share/doc/soular/"
ln -s usr/bin/soular-app "$app/AppRun"
install -m644 packaging/soular.desktop "$app/soular.desktop"
install -m644 crates/app/assets/replay-icons/souls.svg "$app/soular.svg"
ln -s soular.svg "$app/.DirIcon"
desktop-file-validate "$app/soular.desktop"

bundle_library() {
    local package=$1 library=$2
    install -Dm644 "/usr/lib/x86_64-linux-gnu/$library" "$app/usr/lib/$library"
    install -Dm644 "/usr/share/doc/$package/copyright" "$app/usr/share/doc/$package/copyright"
}
bundle_library libxkbcommon0 libxkbcommon.so.0
bundle_library libxkbcommon-x11-0 libxkbcommon-x11.so.0
bundle_library libxcb-xkb1 libxcb-xkb.so.1
patchelf --set-rpath "\$ORIGIN" "$app/usr/lib/libxkbcommon-x11.so.0"
patchelf --set-rpath "\$ORIGIN/../lib" "$app/usr/bin/soular-app"

mksquashfs "$app" "$work/data" -noappend -all-root -comp zstd -b 1M -no-progress -quiet
cat "$work/runtime" "$work/data" > "$work/$image"
chmod 755 "$work/$image"
output=$("$work/$image" --appimage-extract-and-run --version)
if [[ $output != "Soular $SOULAR_VERSION" ]]; then
    echo "Expected Soular $SOULAR_VERSION from the packaged executable" >&2
    exit 1
fi
mv "$work/$image" "dist/$image"
