#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -sm) == 'Linux x86_64' ]] || { echo 'Requires Linux x86_64' >&2; exit 1; }
case "$*" in
    --fetch) cargo fetch --locked --target x86_64-unknown-linux-gnu ;;
    '') ;;
    *) echo "Usage: $0 [--fetch]" >&2; exit 2 ;;
esac
export CARGO_TARGET_DIR="$PWD/target"
bash packaging/check.sh
tools=$PWD/target/appimage-tools
mkdir -p "$tools" dist
work=$(mktemp -d "$PWD/target/package.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
while read -r hash file url; do
    if [[ ! -f $tools/$file && ${1-} == --fetch ]]; then
        curl --fail --location --proto '=https' --retry 2 -o "$work/$file" "$url"
        echo "$hash  $work/$file" | sha256sum --check
        mv "$work/$file" "$tools/"
    fi
    echo "$hash  $tools/$file" | sha256sum --check
done < packaging/inputs.txt
chmod +x "$tools/appimagetool-x86_64.AppImage"

# Use Debian 12 only for the final link. Never bundle the host's libc.
sys=$work/sysroot
lib=lib/x86_64-linux-gnu
mkdir "$sys"
for deb in libc6 libc6-dev; do
    ar p "$tools/$deb.deb" data.tar.xz | tar -C "$sys" -xJf -
done
ln -sfn "../$lib/ld-linux-x86-64.so.2" "$sys/lib64/ld-linux-x86-64.so.2"
# Keep local paths out of panic locations, also in dependencies.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$PWD=/build/cheat-star"$'\x1f'"--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"$'\x1f'"--remap-path-prefix=$HOME=/home/builder"
cargo rustc --release --offline --locked --bin cheat-star -- \
    -C strip=symbols -C link-arg=--sysroot="$sys" -C link-arg=-B"$sys/usr/$lib/" \
    -C link-arg=-L"$sys/usr/$lib" -C link-arg=-L"$sys/$lib"
bin=target/release/cheat-star
required=$(objdump -T "$bin" | grep -oE 'GLIBC_[0-9.]+' | sort -Vu | tail -1)
echo "Highest glibc symbol version: $required"
printf '%s\n' "$required" GLIBC_2.36 | sort -Vc
"$sys/$lib/ld-linux-x86-64.so.2" --library-path "$sys/$lib" "$bin" --check-table examples/tour.CT
version=$("$bin" --version | cut -d' ' -f3)
app=$work/Cheat_Star.AppDir
share=$app/usr/share
docs=$share/doc/cheat-star
icons=$share/icons/hicolor
install -Dm755 "$bin" "$app/usr/bin/cheat-star"
install -m755 packaging/desktop-integration "$app/usr/bin/"
install -Dm755 packaging/AppRun "$app/AppRun"
install -Dm644 packaging/cheat-star.desktop "$share/applications/cheat-star.desktop"
desktop-file-validate "$share/applications/cheat-star.desktop"
install -Dm644 packaging/cheat-star.png "$icons/256x256/apps/cheat-star.png"
install -Dm644 packaging/cheat-star.svg "$icons/scalable/apps/cheat-star.svg"
ln -s usr/share/applications/cheat-star.desktop "$app/"
ln -s usr/share/icons/hicolor/256x256/apps/cheat-star.png "$app/"
ln -s cheat-star.png "$app/.DirIcon"
mkdir -p "$docs"
cp LICENSE README.md CHANGELOG.md GUIDE.md GUIDA.md REFERENCE.md RIFERIMENTO.md COMPATIBILITY.md COMPATIBILITY-IT.md RELEASE.md "$docs/"
cargo metadata --offline --locked --filter-platform x86_64-unknown-linux-gnu --format-version 1 |
    python3 packaging/notices.py > "$docs/THIRD-PARTY.txt"
echo 'AppImage type2-runtime (fedfad51acc2860b2916a1eef32ba4a500ff31ef)' >> "$docs/THIRD-PARTY.txt"
cat "$tools/runtime-LICENSE" >> "$docs/THIRD-PARTY.txt"

image=Cheat_Star-$version-x86_64.AppImage
archive=cheat-star-$version-source.tar.gz
ARCH=x86_64 VERSION="$version" "$tools/appimagetool-x86_64.AppImage" \
    --appimage-extract-and-run -n --runtime-file "$tools/runtime-x86_64" "$app" "$work/$image"
# Only project sources, synthetic test data, packaging inputs, documentation and the fictional demo.
{
    printf '%s\0' Cargo.toml Cargo.lock crates/cheat-star-ptrace/Cargo.toml README.md CHANGELOG.md GUIDE.md GUIDA.md REFERENCE.md RIFERIMENTO.md COMPATIBILITY.md COMPATIBILITY-IT.md RELEASE.md LICENSE .gitignore docs/images/cheat-star.png examples/tour.CT examples/tour.json src/lua/api.lua src/lua/lifecycle.lua src/lua/library.lua src/lua/custom.lua src/lua/streams.lua src/lua/virtual.lua src/lua/timers.lua src/lua/hotkeys.lua src/lua/addresses.lua src/lua/types.lua src/lua/list.lua src/lua/dropdowns.lua src/lua/search.lua src/lua/mono.lua tests/fixtures/mono.cs \
        packaging/{AppRun,desktop-integration,build.sh,verify.sh,check.sh,desktop-check.sh,x11-check.sh,x11-keys.py,portal-check.sh,chooser.py,windows-check.sh,matrix.py,inputs.txt,notices.py,roadmap.py,cheat-star.{desktop,svg,png}}
    printf '%s\0' tests/fixtures/lifecycle.xml tests/fixtures/local-data.xml tests/fixtures/bytes.xml tests/fixtures/bytes.json tests/fixtures/group.xml tests/fixtures/{score.c,cooperative.xml,layout.xml,records.xml}
    find src tests examples -type f -name '*.rs' -print0
    find crates -type f -name '*.rs' -print0
} | sort -z | tar --no-recursion --null -T - --owner=0 --group=0 --mtime=@0 \
    --transform="s,^,cheat-star-$version/," -czf "$work/$archive"
(cd "$work" && sha256sum "$image" "$archive" > SHA256SUMS)
# Compare both successful reports and full error messages before publishing locally.
env -u CARGO_ENCODED_RUSTFLAGS CHEAT_STAR_TEST_APPIMAGE="$work/$image" \
    cargo test --offline --locked --test lua_matrix
packaging/verify.sh "$work" "$version"
mv "$work/$image" "$work/$archive" "$work/SHA256SUMS" dist/
