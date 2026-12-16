# Đóng gói từ chính thư mục mã nguồn này: chạy `makepkg -si` ở đây.
pkgname=ukey
pkgver=0.1.0
pkgrel=19
pkgdesc="Bộ gõ tiếng Việt (Telex/VNI) cho KDE Plasma Wayland"
arch=('x86_64' 'aarch64')
license=('GPL-3.0-or-later' 'MIT')
depends=('libxkbcommon' 'kwin')
optdepends=('fcitx5-gtk: gõ trong app GTK chạy X11, ví dụ OnlyOffice'
            'fcitx5-qt: gõ trong app Qt đặt QT_IM_MODULE=fcitx')
makedepends=('cargo')

_target_dir() {
  export CARGO_TARGET_DIR="$srcdir/target"
}

prepare() {
  cd "$startdir"
  cargo fetch --locked --target "$(rustc -vV | sed -n 's/host: //p')"
}

build() {
  cd "$startdir"
  _target_dir
  cargo build --frozen --release
}

check() {
  cd "$startdir"
  _target_dir
  cargo test --frozen --release
}

package() {
  cd "$startdir"
  install -Dm755 "$srcdir/target/release/ukey" "$pkgdir/usr/bin/ukey"
  install -Dm644 data/ukey.desktop "$pkgdir/usr/share/applications/ukey.desktop"
  install -Dm644 data/config.example.toml "$pkgdir/usr/share/doc/ukey/config.example.toml"
  install -Dm644 README.md "$pkgdir/usr/share/doc/ukey/README.md"
  install -Dm644 crates/ukey-engine/LICENSE-BAMBOO "$pkgdir/usr/share/licenses/ukey/LICENSE-BAMBOO"
}
